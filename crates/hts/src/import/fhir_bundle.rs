//! SQLite FHIR Bundle write layer.
//!
//! Consumes the backend-agnostic [`ParsedBundle`] produced by
//! [`bundle_parser::parse_bundle`] and writes every resource into the
//! SQLite normalized terminology tables.
//!
//! Import order is always: CodeSystems → ValueSets → ConceptMaps, matching
//! the order guaranteed by [`bundle_parser::parse_bundle`].

#[cfg(feature = "sqlite")]
use crate::backends::sqlite::schema;
use crate::error::HtsError;
use crate::import::ImportStats;
use crate::import::bundle_parser::{
    self, ParsedBundle, ParsedCodeSystem, ParsedConceptMap, ParsedValueSet,
};
use crate::version_order::version_sort_key;
#[cfg(feature = "sqlite")]
use r2d2::Pool;
#[cfg(feature = "sqlite")]
use r2d2_sqlite::SqliteConnectionManager;
#[cfg(feature = "sqlite")]
use rusqlite::{Connection, OptionalExtension};
use std::collections::HashSet;

// ── Public entry point ────────────────────────────────────────────────────────

/// Parse a FHIR Bundle from raw bytes and insert its resources into SQLite.
///
/// Called by `SqliteTerminologyBackend::import_bundle` and the `POST /import`
/// HTTP handler.
#[cfg(feature = "sqlite")]
pub(crate) fn import_bundle_sync(
    pool: &Pool<SqliteConnectionManager>,
    data: &[u8],
) -> Result<ImportStats, HtsError> {
    let parsed = bundle_parser::parse_bundle(data)?;
    import_parsed_sync(pool, &parsed)
}

/// Insert an already-parsed bundle into SQLite. Shared by
/// [`import_bundle_sync`] and the direct
/// [`BundleImportBackend::import_parsed`](crate::import::BundleImportBackend::import_parsed)
/// path used by the chunked filesystem importers.
#[cfg(feature = "sqlite")]
pub(crate) fn import_parsed_sync(
    pool: &Pool<SqliteConnectionManager>,
    parsed: &ParsedBundle,
) -> Result<ImportStats, HtsError> {
    let mut conn = pool
        .get()
        .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
    let mut stats = ImportStats::default();

    // Before the transaction: record which code systems currently have zero
    // concepts in the DB. After the transaction commits, only these systems
    // get an immediate closure rebuild — they are either brand-new systems or
    // empty stubs, so the build is fast (at most a few thousand pairs).
    //
    // Systems that already have concepts are being updated in a batch (e.g.
    // SNOMED RF2 chunks). Building the closure after every batch is O(n²) for
    // SNOMED CT (~640K concepts, ~1 280 batches = hours). Skipping per-batch
    // rebuilds is safe: write_code_system deletes the stale closure, and
    // migrate_concept_closure at server startup rebuilds it exactly once.
    // Probed with EXISTS rather than COUNT(*): the answer only distinguishes
    // empty from non-empty, and a COUNT over an ever-growing concept set would
    // make each batch of a chunked bulk load (SNOMED RF2, LOINC) scan all
    // previously imported rows.
    //
    // A plain (non-deferred) import rebuilds every (url, version) row it
    // writes, so a re-import never leaves `$subsumes` / is-a answering from a
    // wiped closure (upstream #2128). `chunked` (fork: native importers'
    // batches) and `defer_closure` (upstream: `/import?defer_closure=true`,
    // package loads) mark one batch of a bulk load: only previously empty
    // systems are rebuilt, the rest once at the end of the load.
    let deferred = parsed.chunked || parsed.defer_closure;
    let systems_needing_closure: Vec<(String, Option<String>)> = parsed
        .code_systems
        .iter()
        .filter_map(|cs| {
            if !deferred {
                return Some((cs.url.clone(), cs.version.clone()));
            }
            let has_concepts: bool = conn
                .query_row(
                    "SELECT EXISTS(
                         SELECT 1 FROM concepts c
                         JOIN code_systems s ON c.system_id = s.id
                         WHERE s.url = ?1
                     )",
                    rusqlite::params![cs.url],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if has_concepts {
                None
            } else {
                Some((cs.url.clone(), cs.version.clone()))
            }
        })
        .collect();

    // Wrap the whole bundle in a single transaction so that the thousands of
    // per-concept / per-property / per-designation inserts that a bulk
    // terminology load produces commit once, not once per row. Combined with
    // `prepare_cached` inside the `write_*` helpers, this is the dominant
    // speed-up for `hts import`.
    let tx = conn
        .transaction()
        .map_err(|e| HtsError::StorageError(format!("Begin transaction: {e}")))?;
    write_parsed_bundle(&tx, parsed, &mut stats)?;
    tx.commit()
        .map_err(|e| HtsError::StorageError(format!("Commit transaction: {e}")))?;

    // Rebuild concept closure for newly imported (previously empty) code systems.
    // Skipped for batch imports of existing systems (see comment above).
    //
    // A URL may map to several `code_systems` rows when a bundle carries more
    // than one version of the same CodeSystem; every row that has hierarchy
    // edges needs its own closure (mirrors the PostgreSQL importer).
    //
    // Re-imports of a system that already had concepts (not in
    // `systems_needing_closure`) have had their closure wiped by
    // `write_code_system`; rebuild it right away too unless the system is a
    // bulk load in progress (hierarchy above `CLOSURE_REBUILD_INLINE_MAX_EDGES`
    // edges), where the one-shot rebuild at the end of the CLI import /
    // next start is the cheaper option.
    let mut rebuilt: HashSet<String> = HashSet::new();
    for cs in &parsed.code_systems {
        let system_ids: Vec<(String, Option<String>)> = conn
            .prepare("SELECT id, version FROM code_systems WHERE url = ?1")
            .and_then(|mut s| {
                s.query_map(rusqlite::params![cs.url], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .map(|rows| rows.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default();
        for (sid, row_version) in system_ids {
            if !rebuilt.insert(sid.clone()) {
                continue;
            }
            // Exactly the (url, version) rows this bundle wrote: a small stub
            // sharing a canonical with a large loaded system (e.g.
            // `http://snomed.info/sct`) must not rebuild the large one.
            if systems_needing_closure
                .iter()
                .any(|(url, version)| url == &cs.url && version == &row_version)
            {
                build_closure_if_hierarchical(&conn, &sid);
                continue;
            }
            let closure_missing: bool = conn
                .query_row(
                    // INDEXED BY: see `schema::migrate_concept_closure`.
                    "SELECT NOT EXISTS(SELECT 1 FROM concept_closure \
                     INDEXED BY idx_closure_descendant WHERE system_id = ?1)",
                    rusqlite::params![sid],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if !closure_missing || deferred {
                continue;
            }
            let edges: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM concept_hierarchy WHERE system_id = ?1",
                    rusqlite::params![sid],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if edges > 0 && edges <= CLOSURE_REBUILD_INLINE_MAX_EDGES {
                build_closure_if_hierarchical(&conn, &sid);
            }
        }
    }

    Ok(stats)
}

/// Largest hierarchy (in parent→child edges) whose closure is rebuilt inline
/// after a bundle import of an already-populated system. Above this the
/// system is assumed to be a chunked bulk load (SNOMED CT, LOINC) and the
/// closure is built once at the end instead.
#[cfg(feature = "sqlite")]
const CLOSURE_REBUILD_INLINE_MAX_EDGES: i64 = 250_000;

/// Rebuild `concept_closure` for the CodeSystem row that `cs_json` was just
/// written to (resolved by `(url, version)`, the same key `write_code_system`
/// upserts on). Used by the REST create/update path, which writes one resource
/// at a time outside `import_parsed_sync`.
#[cfg(feature = "sqlite")]
pub(crate) fn rebuild_closure_for_code_system(conn: &Connection, cs_json: &serde_json::Value) {
    let Some(url) = cs_json.get("url").and_then(|u| u.as_str()) else {
        return;
    };
    let version = cs_json.get("version").and_then(|v| v.as_str());
    let system_id: Option<String> = conn
        .query_row(
            "SELECT id FROM code_systems \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![url, version],
            |r| r.get(0),
        )
        .ok();
    if let Some(sid) = system_id {
        build_closure_if_hierarchical(conn, &sid);
    }
}

/// Build `concept_closure` for `system_id` when it has hierarchy edges; a
/// failure is logged rather than propagated because the concepts themselves
/// are already committed and `migrate_concept_closure` repairs the closure on
/// the next start.
#[cfg(feature = "sqlite")]
pub(crate) fn build_closure_if_hierarchical(conn: &Connection, system_id: &str) {
    let has_hierarchy: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM concept_hierarchy WHERE system_id = ?1 LIMIT 1)",
            rusqlite::params![system_id],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if has_hierarchy && let Err(e) = schema::build_concept_closure(conn, system_id) {
        tracing::warn!(system_id = %system_id, error = %e, "Failed to build concept closure after import");
    }
}

/// Write a [`ParsedBundle`] into the SQLite normalized tables.
///
/// All three resource types are processed in dependency order:
/// CodeSystems first, then ValueSets, then ConceptMaps.
#[cfg(feature = "sqlite")]
pub(crate) fn write_parsed_bundle(
    conn: &Connection,
    parsed: &ParsedBundle,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    stats.errors.extend(parsed.parse_errors.iter().cloned());
    for cs in &parsed.code_systems {
        let url = cs.url.as_str();
        if !parsed.chunked && !parsed.fresh_load {
            if let Some(w) = truncated_copy_check(conn, cs)? {
                tracing::warn!("{w}");
                stats.warnings.push(w);
                continue;
            }
        }
        if let Err(e) = write_code_system(conn, cs, stats, parsed.fresh_load, !parsed.chunked) {
            stats
                .errors
                .push(format!("CodeSystem '{url}' import failed: {e}"));
        }
    }
    for vs in &parsed.value_sets {
        let url = vs.url.as_str();
        if let Err(e) = write_value_set(conn, vs, stats) {
            stats
                .errors
                .push(format!("ValueSet '{url}' import failed: {e}"));
        }
    }
    for cm in &parsed.concept_maps {
        let url = cm.url.as_str();
        if let Err(e) = write_concept_map(conn, cm, stats) {
            stats
                .errors
                .push(format!("ConceptMap '{url}' import failed: {e}"));
        }
    }
    Ok(())
}

/// [`bundle_parser::truncated_copy_warning`] against the stored row with the
/// same `url|version`, if any.
#[cfg(feature = "sqlite")]
fn truncated_copy_check(
    conn: &Connection,
    cs: &ParsedCodeSystem,
) -> Result<Option<String>, HtsError> {
    let stored: Option<(String, String)> = conn
        .query_row(
            "SELECT id, COALESCE(content, 'complete') FROM code_systems \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![cs.url, cs.version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    let Some((system_id, content)) = stored else {
        return Ok(None);
    };
    if content != "complete" {
        return Ok(None);
    }
    let stored_concepts: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM concepts WHERE system_id = ?1",
            rusqlite::params![system_id],
            |r| r.get(0),
        )
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    if cs.concepts.len() as i64 >= stored_concepts {
        return Ok(None);
    }
    let codes = serde_json::to_string(
        &cs.concepts
            .iter()
            .map(|c| c.code.as_str())
            .collect::<Vec<_>>(),
    )
    .map_err(|e| HtsError::Internal(e.to_string()))?;
    let missing: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM json_each(?1) je \
             WHERE NOT EXISTS (SELECT 1 FROM concepts c WHERE c.system_id = ?2 AND c.code = je.value)",
            rusqlite::params![codes, system_id],
            |r| r.get(0),
        )
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(bundle_parser::truncated_copy_warning(
        cs,
        &content,
        stored_concepts,
        missing,
    ))
}

// ── CodeSystem write ──────────────────────────────────────────────────────────

#[cfg(feature = "sqlite")]
pub(crate) fn import_code_system(
    conn: &Connection,
    cs_json: &serde_json::Value,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    if let Some(parsed) = bundle_parser::parse_code_system_value(cs_json) {
        // CRUD single-resource path: the target may already hold concepts, so
        // always replace (never skip the child delete).
        write_code_system(conn, &parsed, stats, false, true)
    } else {
        Err(HtsError::InvalidRequest(
            "CodeSystem.url is required".into(),
        ))
    }
}

#[cfg(feature = "sqlite")]
fn write_code_system(
    conn: &Connection,
    cs: &ParsedCodeSystem,
    stats: &mut ImportStats,
    // When `true` the caller guarantees this code system had no concepts before
    // the import session, so each concept's properties/designations cannot have
    // pre-existing rows and the delete-before-reinsert is skipped (fast path for
    // first-time bulk loads). See [`ParsedBundle::fresh_load`].
    skip_child_delete: bool,
    // When `true` (plain, non-chunked writes) each written concept's old
    // parent edges are replaced rather than added to, so a re-import that
    // moves a concept does not leave the old edge behind, which can form a
    // cycle (upstream #2129). Chunked bulk loads keep adding.
    replace_edges: bool,
) -> Result<(), HtsError> {
    let resource_json = serde_json::to_string(&cs.resource_json).ok();
    let now = utc_now();

    // Synthetic storage id: `<fhir-id>|<version>` (or `<fhir-id>` when version
    // is absent). This guarantees distinct rows per (url, version) even when
    // the upstream resource ships the same FHIR `id` for multiple versions
    // (e.g. tx-ecosystem `version/codesystem-version-1.json` + `-2.json` both
    // declare `"id":"version"`). The pipe character is reserved in canonical
    // URLs so it cannot collide with a legitimate FHIR id.
    //
    // When two distinct CodeSystems share both fhir-id AND version (e.g. two
    // unrelated CSes ship `id`="status" with no version), reuse the existing
    // row for the matching (url, version) or mint a fresh UUID rather than
    // letting the second import collide on the primary key and silently get
    // dropped by INSERT OR IGNORE.
    let preferred_id = storage_id_for(&cs.id, cs.version.as_deref());
    let existing_for_url_version: Option<(String, Option<i32>)> = conn
        .query_row(
            "SELECT id, authority_rank FROM code_systems \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![cs.url, cs.version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    if let Some((_, Some(existing_rank))) = &existing_for_url_version {
        bundle_parser::check_authority(
            "CodeSystem",
            &cs.url,
            cs.version.as_deref(),
            *existing_rank,
            cs.authority_rank,
        )?;
    }
    // The declared id the row had before this write: a re-import under a
    // different id moves the row to another declared-id group.
    let previous_declared = existing_for_url_version
        .as_ref()
        .and_then(|(sid, _)| crate::backends::sqlite::fhir_ids::declared_of(conn, "code_systems", sid));
    let storage_id = if let Some((id, _)) = existing_for_url_version {
        id
    } else {
        let preferred_taken: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM code_systems WHERE id = ?1",
                rusqlite::params![preferred_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?
            > 0;
        if preferred_taken {
            uuid::Uuid::new_v4().to_string()
        } else {
            preferred_id
        }
    };

    // Upsert keyed on (url, version): a re-import of the same version updates
    // the existing row rather than creating a new one or wiping sibling
    // versions. The composite UNIQUE index on (url, COALESCE(version,''))
    // guarantees each (url, version) maps to at most one storage row.
    conn.execute(
        "INSERT OR IGNORE INTO code_systems
         (id, url, version, name, title, status, content, resource_json, created_at, updated_at,
          authority_rank, version_sort)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11)",
        rusqlite::params![
            storage_id,
            cs.url,
            cs.version,
            cs.name,
            cs.title,
            cs.status,
            cs.content,
            resource_json,
            now,
            cs.authority_rank,
            version_sort_key(cs.version.as_deref()),
        ],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;

    // INSERT OR IGNORE skips the update path on conflict; force-update the
    // metadata for this (url, version) row so re-imports refresh title/status
    // /resource_json without disturbing sibling versions.
    //
    // `authority_rank` keeps the strongest claim ever asserted for this row: if a
    // source that owns this canonical URL supplies it, the row stays authoritative
    // even when a package that merely re-publishes it is imported afterwards. That
    // makes the RANK independent of import order — which matters, because bootstrap
    // walks the directory alphabetically and `hl7.fhir.r4.core-*.tgz` happens to
    // sort before `hl7.terminology-*.tgz`. (Only the rank: the other columns are
    // overwritten unconditionally, so whichever source writes a given (url,
    // version) row last supplies its content. No two vendored packages ship the
    // same (url, version) — verified across all 8 — so that is moot today.)
    //
    // The COALESCE sentinel (9 — above any real rank) is what makes an existing
    // database converge: a row that predates the column is NULL, meaning "never
    // claimed", so the first source to claim it wins outright. A plain
    // MIN(authority_rank, ?) would instead read the legacy row as rank 0 and pin
    // the stale copy at authoritative forever, silently defeating the migration.
    let cs_update = format!(
        "UPDATE code_systems SET
           name           = ?1,
           title          = ?2,
           status         = ?3,
           content        = ?4,
           resource_json  = ?5,
           updated_at     = ?6,
           authority_rank = MIN(COALESCE(authority_rank, {unclaimed}), ?9),
           version_sort   = ?10
         WHERE url = ?7 AND COALESCE(version, '') = COALESCE(?8, '')",
        unclaimed = bundle_parser::AUTHORITY_UNCLAIMED
    );
    conn.execute(
        &cs_update,
        rusqlite::params![
            cs.name,
            cs.title,
            cs.status,
            cs.content,
            resource_json,
            now,
            cs.url,
            cs.version,
            cs.authority_rank,
            version_sort_key(cs.version.as_deref()),
        ],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;

    // Resolve the authoritative storage id for this (url, version) pair.
    // A prior import that used a different synthesised FHIR id still wins,
    // so we always look it up via the composite index rather than trusting
    // `storage_id` directly.
    let system_id: String = conn
        .query_row(
            "SELECT id FROM code_systems \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![cs.url, cs.version],
            |row| row.get(0),
        )
        .map_err(|e| HtsError::StorageError(format!("Failed to resolve CodeSystem id: {e}")))?;

    // Invalidate this system's concept FTS *before* the upserts below: the
    // per-concept delete-before-reinsert of designations changes their ids,
    // and the FTS rows are removed by rowid (see `invalidate_concept_fts`).
    invalidate_concept_fts(conn, &system_id)?;

    // Upsert each concept with `RETURNING id` to avoid a second round-trip per
    // row.  ON CONFLICT preserves child rows (no cascade-delete) so reimports
    // refresh display/definition without losing properties or designations.
    const UPSERT_CONCEPT_SQL: &str = "INSERT INTO concepts (system_id, code, display, definition)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(system_id, code) DO UPDATE SET
             display    = excluded.display,
             definition = excluded.definition
         RETURNING id";
    const INSERT_PROPERTY_SQL: &str =
        "INSERT INTO concept_properties (concept_id, property, value_type, value)
         VALUES (?1, ?2, ?3, ?4)";
    const INSERT_DESIGNATION_SQL: &str = "INSERT INTO concept_designations
         (concept_id, language, use_system, use_code, value)
         VALUES (?1, ?2, ?3, ?4, ?5)";

    // Codes whose old parent edges this write has already cleared: a bundle
    // can list a code twice, and the second occurrence must not wipe the edges
    // the first one inserted.
    let mut edges_cleared: HashSet<&str> = HashSet::new();

    for concept in &cs.concepts {
        let concept_id: i64 = conn
            .prepare_cached(UPSERT_CONCEPT_SQL)
            .and_then(|mut s| {
                s.query_row(
                    rusqlite::params![system_id, concept.code, concept.display, concept.definition],
                    |row| row.get(0),
                )
            })
            .map_err(|e| HtsError::StorageError(e.to_string()))?;

        if replace_edges && !skip_child_delete && edges_cleared.insert(concept.code.as_str()) {
            conn.prepare_cached(
                "DELETE FROM concept_hierarchy WHERE system_id = ?1 AND child_code = ?2",
            )
            .and_then(|mut s| s.execute(rusqlite::params![system_id, concept.code]))
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        }

        // Hierarchy from nesting or "parent" property.
        if let Some(ref parent) = concept.parent_code {
            insert_hierarchy(conn, &system_id, parent, &concept.code)?;
        }

        // Properties.
        // Delete existing rows first so re-imports fully replace the prior set
        // rather than accumulating or leaving filtered-out rows behind. This is
        // unconditional — even when the incoming concept carries zero non-empty
        // properties — because each importer assembles a concept's complete
        // property/designation set into a single struct before writing, and a
        // concept code appears in exactly one import batch. Stub
        // "content=not-present" seed imports carry an *empty concepts array*, so
        // this loop never runs for them and their separately-loaded data is
        // safe. Skipped entirely on a fresh load, where there is nothing to
        // delete (see `skip_child_delete`).
        if !skip_child_delete {
            conn.execute(
                "DELETE FROM concept_properties WHERE concept_id = ?1",
                rusqlite::params![concept_id],
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        }
        for prop in &concept.properties {
            if prop.value.is_empty() {
                continue;
            }
            conn.prepare_cached(INSERT_PROPERTY_SQL)
                .and_then(|mut s| {
                    s.execute(rusqlite::params![
                        concept_id,
                        prop.code,
                        prop.value_type,
                        prop.value
                    ])
                })
                .map_err(|e| HtsError::StorageError(e.to_string()))?;

            // Extra hierarchy edge from a "parent" property.
            if prop.is_parent_edge {
                if let Some(ref pv) = prop.parent_code_value {
                    insert_hierarchy(conn, &system_id, pv, &concept.code)?;
                }
            }
        }

        // Designations — replace for the same reason. This is what makes a
        // narrower HTS_IMPORT_LANGUAGES re-import actually drop the
        // previously-imported translations: a concept that now yields zero
        // designations after filtering must still have its stale rows removed.
        // Skipped on a fresh load (nothing to delete).
        if !skip_child_delete {
            conn.execute(
                "DELETE FROM concept_designations WHERE concept_id = ?1",
                rusqlite::params![concept_id],
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        }
        for desig in &concept.designations {
            conn.prepare_cached(INSERT_DESIGNATION_SQL)
                .and_then(|mut s| {
                    s.execute(rusqlite::params![
                        concept_id,
                        desig.language,
                        desig.use_system,
                        desig.use_code,
                        desig.value
                    ])
                })
                .map_err(|e| HtsError::StorageError(e.to_string()))?;
        }

        stats.concepts += 1;
    }

    // Invalidate stale closure rows so that migrate_concept_closure at server
    // startup knows to (re)build the full closure once all batches are loaded.
    // Without this, a previous partial closure (from a re-import or an earlier
    // batch in the same session) would be mistakenly treated as complete.
    // INDEXED BY: once ANALYZE has seen one huge closure (SNOMED CT) the
    // statistics say `system_id = ?` matches every row and SQLite would scan
    // the whole table for every CodeSystem in an import batch.
    let _ = conn.execute(
        "DELETE FROM concept_closure INDEXED BY idx_closure_descendant WHERE system_id = ?1",
        rusqlite::params![system_id],
    );

    // Invalidate any cached implicit-ValueSet expansions for this code system.
    // The implicit_expansion_cache is otherwise persistent across restarts; stale
    // entries from a previous version of this system must be evicted on re-import.
    invalidate_implicit_expansions(conn, &cs.url)?;
    // Cached ValueSet expansions over this system are stale too (the CRUD
    // path already did this; a bundle re-import did not).
    invalidate_expansion_cache_for_system(conn, &cs.url)?;

    // The process-wide URL→system_id cache may have memoised a now-stale row
    // (e.g. an empty stub that this import is about to replace, or a
    // re-imported system whose preferred row changed). Drop everything; the
    // cache will repopulate lazily on the next request. The parallel
    // URL→language cache is invalidated alongside.
    crate::backends::sqlite::invalidate_cs_id_cache();
    crate::backends::sqlite::invalidate_cs_language_cache();

    // Unique reported ids across the versions sharing this id.
    let mut groups = vec![cs.id.clone()];
    groups.extend(previous_declared);
    crate::backends::sqlite::fhir_ids::reassign(conn, "code_systems", &groups)?;

    stats.code_systems += 1;
    Ok(())
}

#[cfg(feature = "sqlite")]
fn insert_hierarchy(
    conn: &Connection,
    system_id: &str,
    parent_code: &str,
    child_code: &str,
) -> Result<(), HtsError> {
    conn.prepare_cached(
        "INSERT OR IGNORE INTO concept_hierarchy (system_id, parent_code, child_code)
         VALUES (?1, ?2, ?3)",
    )
    .and_then(|mut s| s.execute(rusqlite::params![system_id, parent_code, child_code]))
    .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(())
}

// ── ValueSet write ────────────────────────────────────────────────────────────

#[cfg(feature = "sqlite")]
pub(crate) fn import_value_set(
    conn: &Connection,
    vs_json: &serde_json::Value,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    if let Some(parsed) = bundle_parser::parse_value_set_value(vs_json) {
        write_value_set(conn, &parsed, stats)
    } else {
        Err(HtsError::InvalidRequest("ValueSet.url is required".into()))
    }
}

#[cfg(feature = "sqlite")]
fn write_value_set(
    conn: &Connection,
    vs: &ParsedValueSet,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    let resource_json = serde_json::to_string(&vs.resource_json).ok();
    let now = utc_now();

    // Synthetic storage id: `<fhir-id>|<version>` (or `<fhir-id>` when version
    // is absent). Mirrors the code_systems strategy so multiple ValueSets that
    // share a canonical URL but differ in version don't collide on either the
    // primary key or the composite UNIQUE index. When two distinct VSes share
    // both a fhir-id AND a version (e.g. tx-ecosystem ships several VSes
    // whose `id` is "version-all" but whose canonical URLs differ), reuse the
    // existing row for the matching (url, version) or mint a fresh UUID so
    // the second import doesn't silently get dropped by INSERT OR IGNORE.
    let preferred_id = storage_id_for(&vs.id, vs.version.as_deref());
    let existing_for_url_version: Option<(String, Option<i32>)> = conn
        .query_row(
            "SELECT id, authority_rank FROM value_sets \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![vs.url, vs.version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    if let Some((_, Some(existing_rank))) = &existing_for_url_version {
        bundle_parser::check_authority(
            "ValueSet",
            &vs.url,
            vs.version.as_deref(),
            *existing_rank,
            vs.authority_rank,
        )?;
    }
    let previous_declared = existing_for_url_version
        .as_ref()
        .and_then(|(sid, _)| crate::backends::sqlite::fhir_ids::declared_of(conn, "value_sets", sid));
    let storage_id = if let Some((id, _)) = existing_for_url_version {
        id
    } else {
        let preferred_taken: bool = conn
            .query_row(
                "SELECT COUNT(*) FROM value_sets WHERE id = ?1",
                rusqlite::params![preferred_id],
                |row| row.get::<_, i64>(0),
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?
            > 0;
        if preferred_taken {
            uuid::Uuid::new_v4().to_string()
        } else {
            preferred_id
        }
    };

    // Drop any materialized expansion derived from the previous content of this
    // ValueSet. `value_set_expansions` cascades on *row delete*, and the upsert
    // below deliberately keeps the row, so without this an expansion computed
    // from the old compose survives a re-import and is served forever. Mirrors
    // what the PostgreSQL `write_value_set` already does. A no-op on first
    // import; one indexed delete on re-import, negligible beside the insert work
    // that follows.
    conn.execute(
        "DELETE FROM value_set_expansions WHERE value_set_id = ?1",
        rusqlite::params![storage_id],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;
    // Value sets built from this one (`include.valueSet`) are stale too.
    conn.execute(
        "DELETE FROM value_set_expansions WHERE value_set_id IN \
         (SELECT value_set_id FROM value_set_dependencies WHERE dep_url = ?1)",
        rusqlite::params![vs.url],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;

    // Upsert keyed on (url, version): a re-import refreshes the existing row
    // for the same version without disturbing sibling versions. The composite
    // UNIQUE index on (url, COALESCE(version,'')) guarantees one storage row
    // per (url, version).
    conn.execute(
        "INSERT OR IGNORE INTO value_sets
         (id, url, version, name, title, status, compose_json, resource_json, created_at, updated_at,
          authority_rank, version_sort)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11)",
        rusqlite::params![
            storage_id,
            vs.url,
            vs.version,
            vs.name,
            vs.title,
            vs.status,
            vs.compose_json,
            resource_json,
            now,
            vs.authority_rank,
            version_sort_key(vs.version.as_deref()),
        ],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;

    // INSERT OR IGNORE skipped the metadata refresh on conflict — apply it
    // explicitly so re-imports of the same (url, version) get the latest
    // name/title/status/compose without disturbing siblings.
    // See `write_code_system` for why authority_rank uses MIN over a COALESCE
    // sentinel rather than a plain assignment or a bare MIN.
    let vs_update = format!(
        "UPDATE value_sets SET
           name           = ?1,
           title          = ?2,
           status         = ?3,
           compose_json   = ?4,
           resource_json  = ?5,
           updated_at     = ?6,
           authority_rank = MIN(COALESCE(authority_rank, {unclaimed}), ?9),
           version_sort   = ?10
         WHERE url = ?7 AND COALESCE(version, '') = COALESCE(?8, '')",
        unclaimed = bundle_parser::AUTHORITY_UNCLAIMED
    );
    conn.execute(
        &vs_update,
        rusqlite::params![
            vs.name,
            vs.title,
            vs.status,
            vs.compose_json,
            resource_json,
            now,
            vs.url,
            vs.version,
            vs.authority_rank,
            version_sort_key(vs.version.as_deref()),
        ],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;

    // Unique reported ids across the versions sharing this id.
    let mut groups = vec![vs.id.clone()];
    groups.extend(previous_declared);
    crate::backends::sqlite::fhir_ids::reassign(conn, "value_sets", &groups)?;

    stats.value_sets += 1;
    Ok(())
}

// ── ConceptMap write ──────────────────────────────────────────────────────────

#[cfg(feature = "sqlite")]
pub(crate) fn import_concept_map(
    conn: &Connection,
    cm_json: &serde_json::Value,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    if let Some(parsed) = bundle_parser::parse_concept_map_value(cm_json) {
        write_concept_map(conn, &parsed, stats)
    } else {
        Err(HtsError::InvalidRequest(
            "ConceptMap.url is required".into(),
        ))
    }
}

#[cfg(feature = "sqlite")]
fn write_concept_map(
    conn: &Connection,
    cm: &ParsedConceptMap,
    stats: &mut ImportStats,
) -> Result<(), HtsError> {
    let resource_json = serde_json::to_string(&cm.resource_json).ok();
    let now = utc_now();

    // One row per (url, version), like CodeSystems and ValueSets: a new
    // version is stored next to the old ones (before, `INSERT OR REPLACE`
    // keyed on the unique url replaced whatever version was there, so the
    // last import won); a re-import of the same version replaces its row.
    // Storage id: the FHIR id when free, else `<id>|<version>`, else a UUID.
    let existing: Option<(String, Option<i32>)> = conn
        .query_row(
            "SELECT id, authority_rank FROM concept_maps \
             WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![cm.url, cm.version],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    // A weaker source cannot replace a map an owning package wrote (#2905).
    if let Some((_, Some(existing_rank))) = &existing {
        bundle_parser::check_authority(
            "ConceptMap",
            &cm.url,
            cm.version.as_deref(),
            *existing_rank,
            cm.authority_rank,
        )?;
    }
    let existing = existing.map(|(id, _)| id);
    let previous_declared = existing
        .as_deref()
        .and_then(|sid| crate::backends::sqlite::fhir_ids::declared_of(conn, "concept_maps", sid));
    // The same (url, version) re-imported under another id moves to that id:
    // the old row (and its elements) goes, so the old id stops resolving.
    let existing = match existing {
        Some(sid) if previous_declared.as_deref() != Some(cm.id.as_str()) => {
            conn.execute("DELETE FROM concept_maps WHERE id = ?1", [&sid])
                .map_err(|e| HtsError::StorageError(e.to_string()))?;
            None
        }
        other => other,
    };
    let taken = |id: &str| -> Result<bool, HtsError> {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM concept_maps WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(|e| HtsError::StorageError(e.to_string()))
    };
    let storage_id = match existing {
        Some(id) => {
            conn.execute("DELETE FROM concept_map_elements WHERE map_id = ?1", [&id])
                .map_err(|e| HtsError::StorageError(e.to_string()))?;
            conn.execute(
                "UPDATE concept_maps SET name = ?2, title = ?3, source_uri = ?4, \
                 target_uri = ?5, status = ?6, resource_json = ?7, version_sort = ?8, \
                 authority_rank = MIN(COALESCE(authority_rank, ?10), ?9) \
                 WHERE id = ?1",
                rusqlite::params![
                    id,
                    cm.name,
                    cm.title,
                    cm.source_uri,
                    cm.target_uri,
                    cm.status,
                    resource_json,
                    version_sort_key(cm.version.as_deref()),
                    cm.authority_rank,
                    bundle_parser::AUTHORITY_UNCLAIMED,
                ],
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
            id
        }
        None => {
            let versioned = storage_id_for(&cm.id, cm.version.as_deref());
            let id = if !taken(&cm.id)? {
                cm.id.clone()
            } else if !taken(&versioned)? {
                versioned
            } else {
                uuid::Uuid::new_v4().to_string()
            };
            conn.execute(
                "INSERT INTO concept_maps
                 (id, url, version, name, title, source_uri, target_uri, status, resource_json,
                  created_at, version_sort, authority_rank)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![
                    id,
                    cm.url,
                    cm.version,
                    cm.name,
                    cm.title,
                    cm.source_uri,
                    cm.target_uri,
                    cm.status,
                    resource_json,
                    now,
                    version_sort_key(cm.version.as_deref()),
                    cm.authority_rank,
                ],
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
            id
        }
    };

    const INSERT_ELEMENT_SQL: &str = "INSERT OR IGNORE INTO concept_map_elements
         (map_id, source_system, source_code, target_system, target_code, equivalence)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
    for el in &cm.elements {
        conn.prepare_cached(INSERT_ELEMENT_SQL)
            .and_then(|mut s| {
                s.execute(rusqlite::params![
                    storage_id,
                    el.source_system,
                    el.source_code,
                    el.target_system,
                    el.target_code,
                    el.equivalence
                ])
            })
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
    }

    let mut groups = vec![cm.id.clone()];
    groups.extend(previous_declared);
    crate::backends::sqlite::fhir_ids::reassign(conn, "concept_maps", &groups)?;

    stats.concept_maps += 1;
    Ok(())
}

// ── Normalized-table delete helpers (used by CRUD handlers) ───────────────────

/// Look up a CodeSystem's canonical URL by its FHIR resource `id`.
///
/// Falls back to matching the original FHIR id stored inside `resource_json`
/// when the synthetic storage id (`<id>|<version>`) doesn't directly match —
/// this is what CRUD callers see in URL paths like `/CodeSystem/version`.
/// When several versions share the same FHIR id we return the latest version
/// (sorted descending as text) so the caller has a defined target.
///
/// Returns `Ok(None)` when no code system with that `id` exists.
#[cfg(feature = "sqlite")]
pub(crate) fn get_code_system_url(conn: &Connection, id: &str) -> Result<Option<String>, HtsError> {
    use rusqlite::OptionalExtension;
    if let Some(url) = conn
        .query_row(
            "SELECT url FROM code_systems WHERE fhir_id = ?1 OR id = ?1 \
             ORDER BY (fhir_id = ?1) DESC LIMIT 1",
            rusqlite::params![id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?
    {
        return Ok(Some(url));
    }
    let sql = format!(
        "SELECT url FROM code_systems \
         WHERE json_extract(resource_json, '$.id') = ?1 \
         ORDER BY {} LIMIT 1",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    conn.query_row(&sql, rusqlite::params![id], |row| row.get::<_, String>(0))
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))
}

/// Delete all cached value set expansion rows that were derived from the given
/// code system URL.
///
/// Called before a CodeSystem is updated or deleted to prevent stale cached
/// expansions from being returned by subsequent `$expand` calls.
#[cfg(feature = "sqlite")]
pub(crate) fn invalidate_expansion_cache_for_system(
    conn: &Connection,
    system_url: &str,
) -> Result<(), HtsError> {
    conn.execute(
        "DELETE FROM value_set_expansions WHERE system_url = ?1
            OR value_set_id IN (SELECT value_set_id FROM value_set_dependencies
                                 WHERE dep_url = ?1)",
        rusqlite::params![system_url],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(())
}

/// Delete a CodeSystem and all its normalized data by its FHIR resource `id`.
///
/// Multi-version: matches both the synthetic storage id (`<id>|<version>`)
/// and the original FHIR id captured in `resource_json.id`, so a CRUD DELETE
/// `/CodeSystem/version` removes every stored version of that resource.
#[cfg(feature = "sqlite")]
pub(crate) fn delete_code_system(conn: &Connection, id: &str) -> Result<(), HtsError> {
    // Collect the storage ids being removed (a multi-version CodeSystem can own
    // several rows sharing one FHIR id) so we can clear their concept FTS rows.
    // The concepts_fts* tables have no foreign key to cascade from, so — now that
    // startup no longer wipes and rebuilds the whole index (issue #295) —
    // deleting a CodeSystem would otherwise orphan its FTS rows and its
    // concepts_fts_built marker. Mirrors the per-system invalidation in
    // write_code_system.
    //
    // An id some row reports (`fhir_id`, unique per stored version — see
    // `crate::resource_ids`) names exactly that row; anything else keeps the
    // legacy matching on storage id or declared id.
    let exact = reported_row(conn, "code_systems", id)?;
    let system_ids: Vec<String> = match &exact {
        Some((sid, _)) => vec![sid.clone()],
        None => conn
            .prepare(
                "SELECT id FROM code_systems \
                 WHERE id = ?1 OR json_extract(resource_json, '$.id') = ?1",
            )
            .and_then(|mut s| {
                s.query_map(rusqlite::params![id], |r| r.get::<_, String>(0))
                    .map(|rows| rows.filter_map(|r| r.ok()).collect())
            })
            .unwrap_or_default(),
    };

    // FTS rows first, while the concepts (whose ids are the rowids) still
    // exist — see `invalidate_concept_fts`.
    for sid in &system_ids {
        invalidate_concept_fts(conn, sid)?;
    }

    if let Some((sid, declared)) = exact {
        conn.execute("DELETE FROM code_systems WHERE id = ?1", [&sid])
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        // Hand the plain id to the next default version.
        if let Some(declared) = declared {
            crate::backends::sqlite::fhir_ids::reassign(conn, "code_systems", &[declared])?;
        }
    } else {
        conn.execute(
            "DELETE FROM code_systems \
             WHERE id = ?1 OR json_extract(resource_json, '$.id') = ?1",
            rusqlite::params![id],
        )
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    }

    crate::backends::sqlite::invalidate_cs_id_cache();
    crate::backends::sqlite::invalidate_cs_language_cache();
    Ok(())
}

/// Delete a ValueSet and its materialized expansion cache by FHIR resource `id`.
#[cfg(feature = "sqlite")]
pub(crate) fn delete_value_set(conn: &Connection, id: &str) -> Result<(), HtsError> {
    // Multi-version: match the plain FHIR id *and* every synthetic storage id
    // derived from it. `write_value_set` mints `<fhir-id>|<version>` via
    // `storage_id_for`, so matching only `id = ?1` — as this did — silently
    // no-ops for any ValueSet that carries a `version`. Two consequences, both
    // reachable from the REST API: `DELETE /ValueSet/{id}` returned 204 while
    // leaving the ValueSet fully expandable, and `PUT /ValueSet/{id}` skipped
    // the delete-then-reimport, so the FK cascade never fired and
    // `value_set_expansions` kept serving the pre-update codes. The existing
    // round-trip tests missed both because their ValueSet fixtures carry no
    // `version`.
    //
    // The second predicate compares the segment before the first `|` for exact
    // equality rather than using `LIKE '<id>|%'`, so an id containing a LIKE
    // wildcard cannot over-match, and no escaping is required. FHIR ids cannot
    // contain `|`, so the split is unambiguous.
    //
    // Deliberately NOT matched: `json_extract(resource_json, '$.id')`, which is
    // what `delete_code_system` uses. ValueSets legitimately share a FHIR id
    // across *different* canonical URLs (the tx-ecosystem fixtures do this, and
    // `write_value_set` mints a UUID storage id for the collision), so matching
    // on the embedded id would delete unrelated ValueSets. The remaining gap —
    // a ValueSet stored under such a minted UUID is still not reachable by id —
    // needs URL-based resolution and is out of scope here.
    //
    // An id some row reports (`fhir_id`) names exactly that row, as for
    // CodeSystems.
    if let Some((sid, declared)) = reported_row(conn, "value_sets", id)? {
        conn.execute("DELETE FROM value_sets WHERE id = ?1", [&sid])
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        if let Some(declared) = declared {
            crate::backends::sqlite::fhir_ids::reassign(conn, "value_sets", &[declared])?;
        }
        return Ok(());
    }
    conn.execute(
        "DELETE FROM value_sets \
         WHERE id = ?1 \
            OR (instr(id, '|') > 0 AND substr(id, 1, instr(id, '|') - 1) = ?1)",
        rusqlite::params![id],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(())
}

/// `(storage id, declared id)` of the row reporting `id`.
#[cfg(feature = "sqlite")]
fn reported_row(
    conn: &Connection,
    table: &str,
    id: &str,
) -> Result<Option<(String, Option<String>)>, HtsError> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        &format!("SELECT id, declared_id FROM {table} WHERE fhir_id = ?1 LIMIT 1"),
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(|e| HtsError::StorageError(e.to_string()))
}

/// Delete a ConceptMap and all its element rows by FHIR resource `id`.
#[cfg(feature = "sqlite")]
pub(crate) fn delete_concept_map(conn: &Connection, id: &str) -> Result<(), HtsError> {
    // The row reporting `id` (one version), as for CodeSystems.
    if let Some((sid, declared)) = reported_row(conn, "concept_maps", id)? {
        conn.execute("DELETE FROM concept_maps WHERE id = ?1", [&sid])
            .map_err(|e| HtsError::StorageError(e.to_string()))?;
        if let Some(declared) = declared {
            crate::backends::sqlite::fhir_ids::reassign(conn, "concept_maps", &[declared])?;
        }
        return Ok(());
    }
    conn.execute(
        "DELETE FROM concept_maps WHERE id = ?1",
        rusqlite::params![id],
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(())
}

// ── Timestamp helper ───────────────────────────────────────────────────────────

fn utc_now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Remove one CodeSystem's rows from the three concept FTS indexes and clear
/// its `concepts_fts_built` marker.
///
/// The FTS tables carry `system_id` as an `UNINDEXED` column, so the obvious
/// `DELETE FROM concepts_fts WHERE system_id = ?` is a full scan of the whole
/// index — on a database holding SNOMED CT and LOINC that is millions of rows,
/// three tables, *per CodeSystem written*. A 200-CodeSystem `/import` batch
/// (an HFS package install of hl7.terminology) spent over 15 minutes of CPU in
/// those scans while holding the write lock. Instead:
///
/// * a system whose FTS was never built (no marker) has no FTS rows — every
///   writer inserts rows and the marker together — so there is nothing to do;
/// * otherwise delete by rowid, which every FTS writer sets to the concept id
///   (and to `-designation id` for synonym rows in `concepts_search_fts`).
///   Must run before designations are deleted and re-inserted.
#[cfg(feature = "sqlite")]
pub(crate) fn invalidate_concept_fts(conn: &Connection, system_id: &str) -> Result<(), HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let built: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM concepts_fts_built WHERE system_id = ?1)",
            [system_id],
            |r| r.get(0),
        )
        .map_err(err)?;
    if !built {
        return Ok(());
    }
    delete_concept_fts_rows(conn, system_id)?;
    conn.execute(
        "DELETE FROM concepts_fts_built WHERE system_id = ?1",
        [system_id],
    )
    .map_err(err)?;
    Ok(())
}

/// Delete every FTS row of `system_id`'s current concepts and designations
/// from `concepts_fts`, `concepts_word_fts` and `concepts_search_fts`, by
/// rowid (indexed) rather than by the `UNINDEXED` `system_id` column (a full
/// scan). Rowids are the concept id, or `-designation id` for synonym rows.
#[cfg(feature = "sqlite")]
pub(crate) fn delete_concept_fts_rows(conn: &Connection, system_id: &str) -> Result<(), HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let ids: Vec<i64> = conn
        .prepare_cached("SELECT id FROM concepts WHERE system_id = ?1")
        .map_err(err)?
        .query_map([system_id], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    let designation_ids: Vec<i64> = conn
        .prepare_cached(
            "SELECT cd.id FROM concept_designations cd \
             JOIN concepts c ON c.id = cd.concept_id WHERE c.system_id = ?1",
        )
        .map_err(err)?
        .query_map([system_id], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    let mut fts = conn
        .prepare_cached("DELETE FROM concepts_fts WHERE rowid = ?1")
        .map_err(err)?;
    let mut word = conn
        .prepare_cached("DELETE FROM concepts_word_fts WHERE rowid = ?1")
        .map_err(err)?;
    let mut search = conn
        .prepare_cached("DELETE FROM concepts_search_fts WHERE rowid = ?1")
        .map_err(err)?;
    for id in &ids {
        fts.execute([id]).map_err(err)?;
        word.execute([id]).map_err(err)?;
        search.execute([id]).map_err(err)?;
    }
    for id in &designation_ids {
        search.execute([-id]).map_err(err)?;
    }
    Ok(())
}

/// Drop persisted implicit-ValueSet expansions derived from `system_url`, and
/// return how many cache rows went.
///
/// A cached expansion (`?fhir_vs` url or `inline-compose:` key) that holds
/// any code of the system is dropped whole — keeping its rows from other
/// systems would leave a partial expansion behind. Its rows in the implicit
/// FTS tables are deleted by rowid block ([`drop_implicit_fts`]); their `url`
/// and `system_url` columns are `UNINDEXED`, so deleting by either scans
/// every expansion's rows. A fresh import finds nothing in the indexed probe.
///
/// [`drop_implicit_fts`]: crate::backends::sqlite::drop_implicit_fts
#[cfg(feature = "sqlite")]
pub(crate) fn invalidate_implicit_expansions(
    conn: &Connection,
    system_url: &str,
) -> Result<u64, HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let urls: Vec<String> = conn
        .prepare_cached(
            "SELECT DISTINCT url FROM implicit_expansion_cache \
             INDEXED BY idx_implicit_expansion_cache_system WHERE system_url = ?1",
        )
        .map_err(err)?
        .query_map([system_url], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    let mut removed = 0u64;
    for url in &urls {
        crate::backends::sqlite::drop_implicit_fts(conn, url)?;
        removed += conn
            .execute("DELETE FROM implicit_expansion_cache WHERE url = ?1", [url])
            .map_err(err)? as u64;
    }
    Ok(removed)
}

/// Build a multi-version-safe storage id for a CodeSystem.
///
/// The HTS schema permits multiple `code_systems` rows that share a canonical
/// `url` provided each row has a distinct `version`. Tx-ecosystem fixtures
/// frequently ship the same FHIR `id` (e.g. `"version"`) for every version of
/// a CodeSystem, so a 1:1 use of `id` would collide on the PK. Suffixing the
/// version makes the storage id deterministic per (url, version) without
/// forcing callers to thread the URL through.
pub(crate) fn storage_id_for(fhir_id: &str, version: Option<&str>) -> String {
    match version {
        Some(v) if !v.is_empty() => format!("{fhir_id}|{v}"),
        _ => fhir_id.to_owned(),
    }
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use crate::backends::sqlite::SqliteTerminologyBackend;
    use crate::import::BundleImportBackend;
    use crate::traits::CodeSystemOperations;
    use crate::types::LookupRequest;
    use helios_persistence::tenant::TenantContext;

    fn backend() -> SqliteTerminologyBackend {
        SqliteTerminologyBackend::in_memory().expect("in-memory backend should initialise")
    }

    fn ctx() -> TenantContext {
        TenantContext::system()
    }

    fn minimal_bundle_json() -> &'static str {
        r#"{
          "resourceType": "Bundle",
          "type": "collection",
          "entry": [
            {
              "resource": {
                "resourceType": "CodeSystem",
                "id": "cs-test",
                "url": "http://example.org/cs",
                "version": "1.0",
                "name": "TestCS",
                "status": "active",
                "content": "complete",
                "concept": [
                  {
                    "code": "A",
                    "display": "Concept A",
                    "definition": "First concept",
                    "concept": [
                      {
                        "code": "B",
                        "display": "Concept B",
                        "concept": [
                          { "code": "C", "display": "Concept C" }
                        ]
                      }
                    ]
                  }
                ]
              }
            },
            {
              "resource": {
                "resourceType": "ValueSet",
                "id": "vs-test",
                "url": "http://example.org/vs",
                "status": "active",
                "compose": {
                  "include": [{ "system": "http://example.org/cs" }]
                }
              }
            },
            {
              "resource": {
                "resourceType": "ConceptMap",
                "id": "cm-test",
                "url": "http://example.org/cm",
                "status": "active",
                "group": [{
                  "source": "http://example.org/cs",
                  "target": "http://example.org/other",
                  "element": [{
                    "code": "A",
                    "target": [{ "code": "Z", "equivalence": "equivalent" }]
                  }]
                }]
              }
            }
          ]
        }"#
    }

    #[tokio::test]
    async fn import_bundle_inserts_all_resource_types() {
        let b = backend();
        let ctx = ctx();
        let stats = b
            .import_bundle(&ctx, minimal_bundle_json().as_bytes())
            .await
            .unwrap();

        assert_eq!(stats.code_systems, 1);
        assert_eq!(stats.value_sets, 1);
        assert_eq!(stats.concept_maps, 1);
        assert_eq!(stats.concepts, 3); // A + B + C
        assert!(stats.errors.is_empty());
    }

    #[tokio::test]
    async fn import_then_lookup_end_to_end() {
        let b = backend();
        let ctx = ctx();
        b.import_bundle(&ctx, minimal_bundle_json().as_bytes())
            .await
            .unwrap();

        let resp = b
            .lookup(
                &ctx,
                LookupRequest {
                    system: "http://example.org/cs".into(),
                    code: "A".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        assert_eq!(resp.display.as_deref(), Some("Concept A"));
    }

    /// #295 (Leg A): re-importing a CodeSystem must invalidate that system's
    /// concept FTS — both the content rows and the `concepts_fts_built` tracker
    /// — so a subsequent build reflects the new data instead of serving stale
    /// display/synonym rows. Proven directly: after a re-import the tracker row
    /// is gone (which forces a rebuild) and the stale display is no longer
    /// indexed; a rebuild then indexes the new display.
    #[tokio::test]
    async fn reimport_invalidates_concept_fts() {
        let b = backend();
        let ctx = ctx();

        // Same id/url/version each time → a stable storage system_id, so the
        // concept is updated in place (the case per-system invalidation covers).
        let cs_bundle = |display: &str| {
            format!(
                r#"{{"resourceType":"Bundle","type":"collection","entry":[
                    {{"resource":{{"resourceType":"CodeSystem","id":"cs-x",
                        "url":"http://example.org/csx","version":"1.0",
                        "status":"active","content":"complete",
                        "concept":[{{"code":"A","display":"{display}"}}]}}}}]}}"#
            )
        };

        let tracker_rows = |b: &SqliteTerminologyBackend| -> i64 {
            let conn = b.pool().get().unwrap();
            conn.query_row(
                "SELECT COUNT(*) FROM concepts_fts_built cfb \
                 JOIN code_systems cs ON cfb.system_id = cs.id \
                 WHERE cs.url = 'http://example.org/csx'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        let fts_display_count = |b: &SqliteTerminologyBackend, display: &str| -> i64 {
            let conn = b.pool().get().unwrap();
            conn.query_row(
                "SELECT COUNT(*) FROM concepts_fts WHERE display = ?1",
                [display],
                |r| r.get(0),
            )
            .unwrap()
        };

        // Import + build FTS.
        b.import_bundle(&ctx, cs_bundle("Original A").as_bytes())
            .await
            .unwrap();
        b.finalize_after_bootstrap().unwrap();
        assert_eq!(tracker_rows(&b), 1, "system tracked after first build");
        assert_eq!(
            fts_display_count(&b, "Original A"),
            1,
            "original display indexed"
        );

        // Re-import the same system with a changed display.
        b.import_bundle(&ctx, cs_bundle("Changed A").as_bytes())
            .await
            .unwrap();

        // Leg A must have cleared this system's tracker row AND its FTS content.
        assert_eq!(
            tracker_rows(&b),
            0,
            "re-import must clear the concepts_fts_built tracker row"
        );
        assert_eq!(
            fts_display_count(&b, "Original A"),
            0,
            "stale FTS content must be removed on re-import"
        );

        // A rebuild reflects the new display.
        b.finalize_after_bootstrap().unwrap();
        assert_eq!(tracker_rows(&b), 1, "system re-tracked after rebuild");
        assert_eq!(
            fts_display_count(&b, "Changed A"),
            1,
            "new display indexed after rebuild"
        );
    }

    #[tokio::test]
    async fn import_invalid_json_returns_error() {
        let b = backend();
        let ctx = ctx();
        let result = b.import_bundle(&ctx, b"not json").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn import_non_bundle_returns_error() {
        let b = backend();
        let ctx = ctx();
        let data = br#"{"resourceType":"Patient","id":"p1"}"#;
        let result = b.import_bundle(&ctx, data).await;
        assert!(result.is_err());
    }

    /// Two CodeSystems sharing a canonical URL but declaring distinct
    /// `version` values (and the same FHIR `id`) must coexist.
    ///
    /// Mirrors `tx-ecosystem/tests/version/codesystem-version-{1,2}.json`,
    /// which both ship `"id":"version"` + the same `url`. The legacy
    /// `UNIQUE(url)` constraint dropped one of them; the new composite
    /// `(url, version)` index lets both survive.
    #[tokio::test]
    async fn import_two_versions_same_url_keeps_both() {
        let b = backend();
        let ctx = ctx();

        let bundle = r#"{
          "resourceType": "Bundle",
          "type": "collection",
          "entry": [
            {
              "resource": {
                "resourceType": "CodeSystem",
                "id": "version",
                "url": "http://example.org/cs/multi",
                "version": "1.0.0",
                "status": "active",
                "content": "complete",
                "concept": [{ "code": "code1", "display": "Display 1 (1.0)" }]
              }
            },
            {
              "resource": {
                "resourceType": "CodeSystem",
                "id": "version",
                "url": "http://example.org/cs/multi",
                "version": "1.2.0",
                "status": "active",
                "content": "complete",
                "concept": [
                  { "code": "code1", "display": "Display 1 (1.2)" },
                  { "code": "code3", "display": "Display 3 (1.2)" }
                ]
              }
            }
          ]
        }"#;

        let stats = b.import_bundle(&ctx, bundle.as_bytes()).await.unwrap();
        assert_eq!(stats.code_systems, 2);
        assert!(
            stats.errors.is_empty(),
            "no errors expected, got: {:?}",
            stats.errors
        );

        let conn = b.pool().get().unwrap();
        let row_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM code_systems WHERE url = 'http://example.org/cs/multi'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(row_count, 2, "both versions must coexist");

        // Each version owns its own concept set.
        let v1_concepts: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM concepts c JOIN code_systems s ON c.system_id = s.id \
                 WHERE s.url = 'http://example.org/cs/multi' AND s.version = '1.0.0'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let v2_concepts: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM concepts c JOIN code_systems s ON c.system_id = s.id \
                 WHERE s.url = 'http://example.org/cs/multi' AND s.version = '1.2.0'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v1_concepts, 1);
        assert_eq!(v2_concepts, 2);
    }

    #[tokio::test]
    async fn hierarchy_materialized_from_nesting() {
        let b = backend();
        let ctx = ctx();
        b.import_bundle(&ctx, minimal_bundle_json().as_bytes())
            .await
            .unwrap();

        // Multi-version storage_id is opaque, so resolve it via URL first.
        let conn = b.pool().get().unwrap();
        let system_id: String = conn
            .query_row(
                "SELECT id FROM code_systems WHERE url = 'http://example.org/cs'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM concept_hierarchy WHERE system_id = ?1",
                [&system_id],
                |r| r.get(0),
            )
            .unwrap();
        // A→B and B→C
        assert_eq!(count, 2, "Two hierarchy edges should be materialized");
    }

    /// A bundle with one CodeSystem whose single concept carries the given
    /// designations and properties. Used to verify re-import replacement.
    fn cs_with_concept_extras(designations: &str, properties: &str) -> String {
        format!(
            r#"{{
              "resourceType": "Bundle",
              "type": "collection",
              "entry": [{{
                "resource": {{
                  "resourceType": "CodeSystem",
                  "url": "http://example.org/cs",
                  "version": "1.0",
                  "status": "active",
                  "content": "complete",
                  "concept": [{{
                    "code": "A",
                    "display": "Alpha",
                    "designation": [{designations}],
                    "property": [{properties}]
                  }}]
                }}
              }}]
            }}"#
        )
    }

    fn count_rows(b: &SqliteTerminologyBackend, table: &str) -> i64 {
        let conn = b.pool().get().unwrap();
        let sql = format!(
            "SELECT COUNT(*) FROM {table} d \
             JOIN concepts c ON c.id = d.concept_id \
             JOIN code_systems s ON s.id = c.system_id \
             WHERE s.url = 'http://example.org/cs'"
        );
        conn.query_row(&sql, [], |r| r.get(0)).unwrap()
    }

    /// Re-importing a concept must *replace* its designations and properties,
    /// not accumulate or leave stale rows — even when the new set is smaller or
    /// empty (the filtered-language re-import case). Regression for the
    /// `has_props`/`has_desigs` guards that previously skipped the delete when
    /// the incoming slice was empty.
    #[tokio::test]
    async fn reimport_replaces_designations_and_properties() {
        let b = backend();
        let ctx = ctx();

        // First import: two designations (en + de) and one property.
        let first = cs_with_concept_extras(
            r#"{ "language": "en", "value": "Alpha" },
               { "language": "de", "value": "Alpha-DE" }"#,
            r#"{ "code": "p1", "valueString": "v1" }"#,
        );
        b.import_bundle(&ctx, first.as_bytes()).await.unwrap();
        assert_eq!(count_rows(&b, "concept_designations"), 2);
        assert_eq!(count_rows(&b, "concept_properties"), 1);

        // Re-import with a narrower set: only the English designation, no
        // properties. The German designation and the property must be gone.
        let second = cs_with_concept_extras(r#"{ "language": "en", "value": "Alpha" }"#, "");
        b.import_bundle(&ctx, second.as_bytes()).await.unwrap();
        assert_eq!(
            count_rows(&b, "concept_designations"),
            1,
            "stale German designation must be removed on re-import"
        );
        assert_eq!(
            count_rows(&b, "concept_properties"),
            0,
            "stale property must be removed on re-import"
        );
    }

    /// Re-importing a CodeSystem drops every cached implicit expansion that
    /// holds one of its codes — whole, including that expansion's rows from
    /// other systems and its FTS rowid block — and leaves the others alone.
    #[test]
    fn invalidating_a_system_drops_whole_cached_expansions_that_use_it() {
        let b = backend();
        let conn = b.pool().get().unwrap();
        conn.execute_batch(
            "INSERT INTO implicit_expansion_cache (url, system_url, code, display) VALUES
                 ('mixed', 'http://x', 'x1', 'Alpha x'),
                 ('mixed', 'http://y', 'y1', 'Alpha y'),
                 ('only-y', 'http://y', 'y1', 'Alpha y');
             INSERT INTO implicit_expansion_fts_built (block, url) VALUES (1, 'mixed'), (2, 'only-y');
             INSERT INTO implicit_expansion_fts (rowid, url, system_url, code, display) VALUES
                 (4294967297, 'mixed', 'http://x', 'x1', 'Alpha x'),
                 (4294967298, 'mixed', 'http://y', 'y1', 'Alpha y'),
                 (8589934593, 'only-y', 'http://y', 'y1', 'Alpha y');",
        )
        .unwrap();
        let removed = super::invalidate_implicit_expansions(&conn, "http://x").unwrap();
        assert_eq!(removed, 2, "both rows of the mixed expansion");
        let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            count("SELECT COUNT(*) FROM implicit_expansion_cache WHERE url = 'only-y'"),
            1
        );
        assert_eq!(count("SELECT COUNT(*) FROM implicit_expansion_cache"), 1);
        assert_eq!(count("SELECT COUNT(*) FROM implicit_expansion_fts"), 1);
        assert_eq!(
            count("SELECT COUNT(*) FROM implicit_expansion_fts_built WHERE url = 'only-y'"),
            1
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM implicit_expansion_fts_built"),
            1
        );
    }

    fn cs_with_synonym(url: &str, display: &str, synonym: &str) -> String {
        format!(
            r#"{{"resourceType":"Bundle","type":"collection","entry":[
                {{"resource":{{"resourceType":"CodeSystem","id":"cs","url":"{url}",
                    "version":"1","status":"active","content":"complete",
                    "concept":[{{"code":"A","display":"{display}",
                        "designation":[{{"language":"de","value":"{synonym}"}}]}}]}}}}]}}"#
        )
    }

    /// The FTS invalidation on re-import deletes by rowid: the concept rows
    /// *and* the synonym rows (`-designation id`, whose ids change on the
    /// delete-before-reinsert) of that system must go, and no other system's
    /// rows may be touched.
    #[tokio::test]
    async fn reimport_removes_synonym_fts_rows_by_rowid_and_spares_other_systems() {
        let b = backend();
        let ctx = ctx();
        b.import_bundle(
            &ctx,
            cs_with_synonym("http://ex.org/one", "Alpha one", "Erste Synonym").as_bytes(),
        )
        .await
        .unwrap();
        b.import_bundle(
            &ctx,
            cs_with_synonym("http://ex.org/two", "Alpha two", "Zweite Synonym").as_bytes(),
        )
        .await
        .unwrap();
        b.finalize_after_bootstrap().unwrap();
        let count = |term: &str| -> i64 {
            b.pool()
                .get()
                .unwrap()
                .query_row(
                    "SELECT COUNT(*) FROM concepts_search_fts WHERE term = ?1",
                    [term],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!((count("Erste Synonym"), count("Zweite Synonym")), (1, 1));

        b.import_bundle(
            &ctx,
            cs_with_synonym("http://ex.org/one", "Alpha one", "Neues Synonym").as_bytes(),
        )
        .await
        .unwrap();
        assert_eq!(count("Erste Synonym"), 0, "stale synonym row removed");
        assert_eq!(count("Alpha one"), 0, "stale preferred-term row removed");
        assert_eq!(count("Zweite Synonym"), 1, "other system untouched");
        assert_eq!(count("Alpha two"), 1, "other system untouched");
    }

    /// Writing a new CodeSystem must not cost time proportional to the FTS
    /// index of *other* systems. With a 30 000-concept system indexed, the old
    /// `DELETE … WHERE system_id = ?` on the UNINDEXED FTS column scanned all
    /// of it three times per CodeSystem; a 20-CodeSystem batch now costs about
    /// the same as against an empty index.
    #[tokio::test]
    async fn import_batch_cost_does_not_scale_with_other_systems_fts() {
        let batch = || {
            let entries: Vec<String> = (0..20)
                .map(|i| {
                    format!(
                        r#"{{"resource":{{"resourceType":"CodeSystem","id":"s{i}",
                        "url":"http://ex.org/s{i}","status":"active","content":"complete",
                        "concept":[{{"code":"a","display":"x"}}]}}}}"#
                    )
                })
                .collect();
            format!(
                r#"{{"resourceType":"Bundle","type":"collection","entry":[{}]}}"#,
                entries.join(",")
            )
        };
        let timed = |b: &SqliteTerminologyBackend| {
            let pool = b.pool().clone();
            let data = batch();
            let t = std::time::Instant::now();
            super::import_bundle_sync(&pool, data.as_bytes()).unwrap();
            t.elapsed()
        };
        let small = backend();
        let base = timed(&small);

        let big = backend();
        {
            let conn = big.pool().get().unwrap();
            conn.execute_batch(
                "INSERT INTO code_systems (id, url, status, content, created_at, updated_at)
                     VALUES ('big', 'http://ex.org/big', 'active', 'complete', 'x', 'x');
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30000)
                 INSERT INTO concepts (system_id, code, display)
                     SELECT 'big', 'c' || i, 'display number ' || i FROM n;",
            )
            .unwrap();
        }
        big.finalize_after_bootstrap().unwrap();
        let with_big = timed(&big);
        assert!(
            with_big < base * 10 + std::time::Duration::from_millis(500),
            "20 CodeSystems took {with_big:?} next to a 30k-concept FTS index vs {base:?} alone"
        );
    }

    // ── upstream #2128 / #2129 regressions (v0.2.8 merge) ──

    /// A CodeSystem with an `is-a` hierarchy `A > A.0`, as posted to `/import`.
    fn hierarchical_cs_bundle() -> String {
        serde_json::json!({
            "resourceType": "Bundle",
            "type": "collection",
            "entry": [{ "resource": hierarchical_cs() }]
        })
        .to_string()
    }

    fn hierarchical_cs() -> serde_json::Value {
        serde_json::json!({
            "resourceType": "CodeSystem",
            "id": "s3",
            "url": "http://ex.org/s3",
            "status": "active",
            "content": "complete",
            "hierarchyMeaning": "is-a",
            "concept": [{
                "code": "A",
                "concept": [{ "code": "A.0" }]
            }]
        })
    }

    async fn subsumes_a_a0(b: &SqliteTerminologyBackend) -> crate::types::SubsumptionOutcome {
        b.subsumes(
            &ctx(),
            crate::types::SubsumesRequest {
                system: "http://ex.org/s3".into(),
                version: None,
                code_a: "A".into(),
                code_b: "A.0".into(),
            },
        )
        .await
        .unwrap()
        .outcome
    }

    /// Re-posting an existing CodeSystem to `/import` must leave its closure
    /// usable. It used to delete the closure and defer the rebuild to the next
    /// startup, so `$subsumes` answered `not-subsumed` in between (#2128).
    #[tokio::test]
    async fn reimport_keeps_closure_current() {
        use crate::types::SubsumptionOutcome;
        let b = backend();
        let bundle = hierarchical_cs_bundle();

        b.import_bundle(&ctx(), bundle.as_bytes()).await.unwrap();
        assert_eq!(subsumes_a_a0(&b).await, SubsumptionOutcome::Subsumes);

        b.import_bundle(&ctx(), bundle.as_bytes()).await.unwrap();
        assert_eq!(
            subsumes_a_a0(&b).await,
            SubsumptionOutcome::Subsumes,
            "re-import must rebuild the closure it deletes"
        );
    }

    /// A deferred batch of an existing system leaves the rebuild to
    /// `finalize_after_bootstrap`, which the chunked CLI / bootstrap loads run
    /// once at the end.
    #[tokio::test]
    async fn deferred_reimport_rebuilds_on_finalize() {
        use crate::types::SubsumptionOutcome;
        let b = backend();
        let bundle = hierarchical_cs_bundle();

        b.import_bundle(&ctx(), bundle.as_bytes()).await.unwrap();
        b.import_bundle_deferred(&ctx(), bundle.as_bytes())
            .await
            .unwrap();
        let closure_rows: i64 = b
            .pool()
            .get()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM concept_closure", [], |r| r.get(0))
            .unwrap();
        assert_eq!(closure_rows, 0, "a deferred batch must not rebuild");

        b.finalize_after_bootstrap().unwrap();
        assert_eq!(subsumes_a_a0(&b).await, SubsumptionOutcome::Subsumes);
    }

    /// A bundle for `http://example.org/cs/moves` whose concepts are given as
    /// `(code, parents)` pairs, with parents expressed as `parent` properties.
    fn cs_with_parents(concepts: &[(&str, &[&str])]) -> String {
        let concepts: Vec<serde_json::Value> = concepts
            .iter()
            .map(|(code, parents)| {
                let props: Vec<serde_json::Value> = parents
                    .iter()
                    .map(|p| serde_json::json!({"code": "parent", "valueCode": p}))
                    .collect();
                serde_json::json!({"code": code, "display": code, "property": props})
            })
            .collect();
        serde_json::json!({
            "resourceType": "Bundle",
            "type": "collection",
            "entry": [{"resource": {
                "resourceType": "CodeSystem",
                "url": "http://example.org/cs/moves",
                "version": "1.0",
                "status": "active",
                "content": "complete",
                "property": [{"code": "parent", "type": "code"}],
                "concept": concepts
            }}]
        })
        .to_string()
    }

    fn hierarchy_edges(b: &SqliteTerminologyBackend) -> Vec<(String, String)> {
        let conn = b.pool().get().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT h.parent_code, h.child_code FROM concept_hierarchy h \
                 JOIN code_systems s ON s.id = h.system_id \
                 WHERE s.url = 'http://example.org/cs/moves' \
                 ORDER BY h.parent_code, h.child_code",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn edges(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(p, c)| (p.to_string(), c.to_string()))
            .collect()
    }

    /// Re-importing a CodeSystem with a reversed edge must replace the old
    /// edge, not add the new one beside it and form a cycle (#2129).
    #[tokio::test]
    async fn reimport_replaces_reversed_hierarchy_edge() {
        let b = backend();
        let ctx = ctx();

        b.import_bundle(
            &ctx,
            cs_with_parents(&[("P", &[]), ("C", &["P"])]).as_bytes(),
        )
        .await
        .unwrap();
        assert_eq!(hierarchy_edges(&b), edges(&[("P", "C")]));

        b.import_bundle(
            &ctx,
            cs_with_parents(&[("P", &["C"]), ("C", &[])]).as_bytes(),
        )
        .await
        .unwrap();
        assert_eq!(
            hierarchy_edges(&b),
            edges(&[("C", "P")]),
            "the stale P>C edge must be gone, or P and C are each other's parent"
        );
    }

    /// A concept that moves to a different parent loses the old edge, and a
    /// concept with several parents keeps all of them.
    #[tokio::test]
    async fn reimport_replaces_moved_parent_and_keeps_polyhierarchy() {
        let b = backend();
        let ctx = ctx();

        let first = cs_with_parents(&[("A", &[]), ("B", &[]), ("X", &["A"]), ("Y", &["A", "B"])]);
        b.import_bundle(&ctx, first.as_bytes()).await.unwrap();
        assert_eq!(
            hierarchy_edges(&b),
            edges(&[("A", "X"), ("A", "Y"), ("B", "Y")])
        );

        let second = cs_with_parents(&[("A", &[]), ("B", &[]), ("X", &["B"]), ("Y", &["A", "B"])]);
        b.import_bundle(&ctx, second.as_bytes()).await.unwrap();
        assert_eq!(
            hierarchy_edges(&b),
            edges(&[("A", "Y"), ("B", "X"), ("B", "Y")])
        );
    }

    /// Chunked loads send each concept in exactly one batch, so a later batch
    /// must not remove edges written by an earlier one.
    #[tokio::test]
    async fn later_batch_keeps_earlier_batch_edges() {
        let b = backend();
        let ctx = ctx();

        b.import_bundle(
            &ctx,
            cs_with_parents(&[("A", &[]), ("B", &["A"])]).as_bytes(),
        )
        .await
        .unwrap();
        b.import_bundle(&ctx, cs_with_parents(&[("C", &["B"])]).as_bytes())
            .await
            .unwrap();
        assert_eq!(hierarchy_edges(&b), edges(&[("A", "B"), ("B", "C")]));
    }
}
