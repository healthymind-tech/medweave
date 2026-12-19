//! SQLite implementation of [`TerminologyBackend`].
//!
//! The backend owns an r2d2 connection pool and applies the schema from
//! [`schema::SCHEMA`] on construction.  Trait methods are split across private
//! sub-modules (`code_system`, `value_set`, `concept_map`) plus the
//! [`TerminologyMetadata`] impl in this file, so each source file stays
//! focused on one FHIR resource type.
//!
//! Synchronous `rusqlite` calls are dispatched through
//! [`tokio::task::spawn_blocking`] to avoid stalling the async runtime.
//! Work done for a request goes through [`request_blocking`], which stops it
//! when the request is dropped; startup and import work is not interrupted.
//!
//! [`TerminologyBackend`]: crate::traits::TerminologyBackend

pub mod admin;
pub mod schema;

mod code_system;
mod concept_map;
mod explore;
pub(crate) mod fhir_ids;
/// Stops SQLite work for a request that was dropped (upstream #3310).
mod request_scope;
mod value_set;

/// Compiled statements kept per connection. rusqlite's default of 16 is fewer
/// than one `$validate-code` uses.
const PREPARED_STATEMENTS_PER_CONNECTION: usize = 256;

/// [`rusqlite::Connection::query_row`] over a statement that stays compiled.
/// Compiling the precedence-ordered queries costs more than running them.
pub(crate) trait QueryRowCached {
    fn query_row_cached<T, P, F>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>
    where
        P: rusqlite::Params,
        F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>;
}

impl QueryRowCached for rusqlite::Connection {
    fn query_row_cached<T, P, F>(&self, sql: &str, params: P, f: F) -> rusqlite::Result<T>
    where
        P: rusqlite::Params,
        F: FnOnce(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
    {
        self.prepare_cached(sql)?.query_row(params, f)
    }
}

/// Run a database read that blocks.
///
/// On the server's runtime it runs on the current thread, which tokio first
/// relieves of its other tasks: one operation makes several short reads, and
/// handing each to the blocking pool and back cost more than the read. On a
/// single-threaded runtime (tests) it goes to the blocking pool. A panic is
/// returned as an error in both cases.
pub(crate) async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    use tokio::runtime::{Handle, RuntimeFlavor};
    if Handle::current().runtime_flavor() == RuntimeFlavor::MultiThread {
        tokio::task::block_in_place(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                .map_err(|_| "a database read panicked".to_owned())
        })
    } else {
        tokio::task::spawn_blocking(f)
            .await
            .map_err(|e| e.to_string())
    }
}

/// See `value_set::record_dependencies` (used by the schema migrations).
pub(crate) fn record_value_set_dependencies(
    conn: &rusqlite::Connection,
    vs_id: &str,
) -> Result<(), HtsError> {
    value_set::record_dependencies(conn, vs_id)
}

pub(crate) use code_system::invalidate_cs_language_cache;
pub(crate) use request_scope::{cancelled as request_cancelled, request_blocking};
pub(crate) use value_set::drop_implicit_fts;
pub(crate) use value_set::invalidate_cs_id_cache;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

use async_trait::async_trait;
use r2d2::Pool;
use r2d2_sqlite::SqliteConnectionManager;
use tracing::info;

use crate::backends::ExactFilter;
use crate::error::HtsError;
use crate::import::{BundleImportBackend, ImportStats};
use crate::string_search::{ResourceSearchRow, ResourceStringSearch, filter_rows};
use crate::traits::{TerminologyCaches, TerminologyMetadata};
use crate::types::{LookupResponse, ResourceSearchQuery, ValidateCodeResponse};
use helios_persistence::tenant::TenantContext;

// ─── Per-instance cache type aliases (see field docs on SqliteTerminologyBackend) ──
pub(crate) type PropCodesMap = HashMap<String, Arc<Vec<String>>>;
pub(crate) type ConceptFlagMap = HashMap<(String, String), bool>;
pub(crate) type ResolvedMeta = (String, String, Option<String>);
pub(crate) type ResolvedMetaMap = HashMap<(String, Option<String>), ResolvedMeta>;
pub(crate) type StringOptionMap = HashMap<String, Option<String>>;
pub(crate) type BoolMap = HashMap<String, bool>;
pub(crate) type LookupResponseMap = HashMap<String, Arc<LookupResponse>>;
pub(crate) type ValidateCodeResponseMap = HashMap<String, Arc<ValidateCodeResponse>>;

/// `_hm-current`: one row per canonical URL (or its older versions), grouped,
/// ranked and paged in SQL ([`crate::backends::grouped`]).
fn search_grouped(
    conn: &rusqlite::Connection,
    table: &str,
    resource_type: &str,
    query: &ResourceSearchQuery,
) -> Result<Vec<serde_json::Value>, HtsError> {
    let g =
        crate::backends::grouped::build(table, crate::backends::grouped::Dialect::Sqlite, query);
    let limit = i64::from(query.count.unwrap_or(20));
    let offset = i64::from(query.offset.unwrap_or(0));
    let [a, b, c, d, e] = &g.params;
    let mut statement = conn
        .prepare_cached(&g.select)
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let rows = statement
        .query_map(rusqlite::params![a, b, c, d, e, limit, offset], |row| {
            Ok(crate::backends::grouped::resource(
                resource_type,
                &row.get::<_, String>(0)?,
                &row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?.as_deref(),
                row.get::<_, Option<String>>(3)?.as_deref(),
                row.get::<_, Option<String>>(4)?.as_deref(),
                &row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?.as_deref(),
                row.get::<_, i64>(7)?,
                row.get::<_, Option<String>>(8)?.as_deref(),
                [
                    row.get::<_, Option<String>>(9)?.as_deref(),
                    row.get::<_, Option<String>>(10)?.as_deref(),
                ],
            ))
        })
        .map_err(|error| HtsError::StorageError(error.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    Ok(rows)
}

impl SqliteTerminologyBackend {
    /// Async wrapper around [`search_grouped`] for the per-type search traits.
    pub(super) async fn search_grouped(
        &self,
        table: &'static str,
        resource_type: &'static str,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError> {
        let pool = self.pool().clone();
        tokio::task::spawn_blocking(move || {
            let conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            search_grouped(&conn, table, resource_type, &query)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))?
    }
}

/// The columns [`exact_search`] reads for a metadata-only listing.
pub(super) const SEARCH_META_COLUMNS: &str = "id, url, version, name, title, status";
/// The columns [`exact_search`] reads for stored resources.
pub(super) const SEARCH_FULL_COLUMNS: &str =
    "id, url, version, name, title, status, resource_json, fhir_id";

/// The statement of an exact-match resource search and its parameters: the
/// conditions `query` names (see [`ExactFilter`]), in the order
/// [`crate::backends::search_order_by`] gives, one page.
pub(super) fn exact_search(
    table: &str,
    columns: &str,
    query: &ResourceSearchQuery,
) -> (String, Vec<rusqlite::types::Value>) {
    let filter = ExactFilter::all_columns('?', query);
    let sql = format!(
        "SELECT {columns}
         FROM {table}
         WHERE {filter}
         ORDER BY {order_by}
         LIMIT {limit} OFFSET {offset}",
        filter = filter.sql,
        order_by = crate::backends::search_order_by(table, query),
        limit = filter.placeholder_after(1),
        offset = filter.placeholder_after(2),
    );
    let mut params: Vec<rusqlite::types::Value> = filter
        .values
        .into_iter()
        .map(rusqlite::types::Value::Text)
        .collect();
    params.push(i64::from(query.count.unwrap_or(20)).into());
    params.push(i64::from(query.offset.unwrap_or(0)).into());
    (sql, params)
}

/// Search metadata using backend-neutral FHIR string matching, then hydrate
/// only the selected page. Exact URL/version/status predicates stay in SQL.
fn search_resources(
    conn: &mut rusqlite::Connection,
    table: &str,
    resource_type: &str,
    query: ResourceSearchQuery,
    search: ResourceStringSearch,
    synthetic_summary: bool,
) -> Result<Vec<serde_json::Value>, HtsError> {
    // A deferred transaction acquires no write lock. It pins the read snapshot
    // so metadata selection and subsequent JSON hydration cannot observe
    // different resource revisions.
    let transaction = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let result = search_resources_in_transaction(
        &transaction,
        table,
        resource_type,
        query,
        search,
        synthetic_summary,
    );
    match result {
        Ok(resources) => {
            transaction
                .commit()
                .map_err(|error| HtsError::StorageError(error.to_string()))?;
            Ok(resources)
        }
        Err(search_error) => match transaction.rollback() {
            Ok(()) => Err(search_error),
            Err(rollback_error) => Err(HtsError::StorageError(format!(
                "{search_error}; failed to roll back search snapshot: {rollback_error}"
            ))),
        },
    }
}

fn search_resources_in_transaction(
    conn: &rusqlite::Connection,
    table: &str,
    resource_type: &str,
    query: ResourceSearchQuery,
    search: ResourceStringSearch,
    synthetic_summary: bool,
) -> Result<Vec<serde_json::Value>, HtsError> {
    let filter = ExactFilter::url_version_status('?', &query);
    let metadata_sql = format!(
        "SELECT {columns}
         FROM {table}
         WHERE {filter}
         ORDER BY {order_by}",
        columns = crate::string_search::metadata_select_list(table, &search, false),
        filter = filter.sql,
        order_by = crate::backends::search_order_by(table, &query)
    );
    let mut statement = conn
        .prepare(&metadata_sql)
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(filter.values.iter()), search_row)
        .map_err(|error| HtsError::StorageError(error.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let rows = with_fhir_ids(conn, table, rows, &search)?;
    let selected = filter_rows(rows, &query, &search);
    let has_fhir_id = fhir_ids::TABLES.contains(&table);
    let reported = if has_fhir_id {
        let ids: Vec<&str> = selected.iter().map(|row| row.id.as_str()).collect();
        fhir_ids::reported_ids(conn, table, &ids)?
    } else {
        HashMap::new()
    };

    let use_synthetic = synthetic_summary && query.summary.as_deref() == Some("true");
    let mut stored_resources = HashMap::<String, Option<String>>::new();
    if !use_synthetic {
        // Stay below SQLite's common 999-variable ceiling regardless of an
        // arbitrary u32 `_count`. Chunking also avoids loading unselected JSON.
        for chunk in selected.chunks(900) {
            let placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let resource_sql =
                format!("SELECT id, resource_json FROM {table} WHERE id IN ({placeholders})");
            let mut resource_statement = conn
                .prepare(&resource_sql)
                .map_err(|error| HtsError::StorageError(error.to_string()))?;
            let resource_rows = resource_statement
                .query_map(
                    rusqlite::params_from_iter(chunk.iter().map(|row| row.id.as_str())),
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .map_err(|error| HtsError::StorageError(error.to_string()))?;
            for resource in resource_rows {
                let (id, json) =
                    resource.map_err(|error| HtsError::StorageError(error.to_string()))?;
                stored_resources.insert(id, json);
            }
        }
    }

    let mut results = Vec::with_capacity(selected.len());
    for row in selected {
        let mut resource = stored_resources
            .remove(&row.id)
            .flatten()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_else(|| {
                code_system::build_synthetic_resource(
                    resource_type,
                    &row.id,
                    &row.url,
                    row.version.as_deref(),
                    row.name.as_deref(),
                    row.title.as_deref(),
                    &row.status,
                )
            });
        if let Some(id) = reported.get(&row.id) {
            crate::resource_ids::apply_id(&mut resource, id);
        }
        results.push(resource);
    }
    Ok(results)
}

/// Fill [`ResourceSearchRow::fhir_id`] when the search filters on `_id`.
fn with_fhir_ids(
    conn: &rusqlite::Connection,
    table: &str,
    mut rows: Vec<ResourceSearchRow>,
    search: &ResourceStringSearch,
) -> Result<Vec<ResourceSearchRow>, HtsError> {
    if search.needs_fhir_id() && fhir_ids::TABLES.contains(&table) {
        let mut all = fhir_ids::all_fhir_ids(conn, table)?;
        for row in &mut rows {
            row.fhir_id = all.remove(&row.id).flatten();
        }
    }
    Ok(rows)
}

/// Count the resources in `table` matching `query`, ignoring `_count` and
/// `_offset`, so a searchset Bundle can report the full match count.
///
/// Uses the same predicates as the search paths: exact `url`/`version`/
/// `status` in SQL and, when present, the Rust-side filters
/// ([`ResourceStringSearch`]) over the metadata rows.
fn count_resources(
    conn: &rusqlite::Connection,
    table: &str,
    query: &ResourceSearchQuery,
) -> Result<u64, HtsError> {
    if query.group.is_some() {
        let g = crate::backends::grouped::build(
            table,
            crate::backends::grouped::Dialect::Sqlite,
            query,
        );
        let [a, b, c, d, e] = &g.params;
        let count: i64 = conn
            .prepare_cached(&g.count)
            .and_then(|mut statement| {
                statement.query_row(rusqlite::params![a, b, c, d, e], |row| row.get(0))
            })
            .map_err(|error| HtsError::StorageError(error.to_string()))?;
        return Ok(count.max(0) as u64);
    }
    let search = ResourceStringSearch::new(query);
    let filter = ExactFilter::url_version_status('?', query);
    let params = || rusqlite::params_from_iter(filter.values.iter());

    if search.is_empty() {
        let count: i64 = conn
            .prepare_cached(&format!(
                "SELECT COUNT(*) FROM {table} WHERE {filter}",
                filter = filter.sql
            ))
            .and_then(|mut statement| statement.query_row(params(), |row| row.get(0)))
            .map_err(|error| HtsError::StorageError(error.to_string()))?;
        return Ok(count.max(0) as u64);
    }

    let mut statement = conn
        .prepare_cached(&format!(
            "SELECT {columns} FROM {table} WHERE {filter}",
            columns = crate::string_search::metadata_select_list(table, &search, false),
            filter = filter.sql
        ))
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let rows = statement
        .query_map(params(), search_row)
        .map_err(|error| HtsError::StorageError(error.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| HtsError::StorageError(error.to_string()))?;
    let rows = with_fhir_ids(conn, table, rows, &search)?;
    Ok(rows.iter().filter(|row| search.matches_row(row)).count() as u64)
}

/// Map a row of [`crate::string_search::metadata_select_list`].
fn search_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ResourceSearchRow> {
    Ok(ResourceSearchRow {
        id: row.get(0)?,
        url: row.get(1)?,
        version: row.get(2)?,
        name: row.get(3)?,
        title: row.get(4)?,
        status: row.get(5)?,
        content: row.get(6)?,
        supplements: row.get(7)?,
        publisher: row.get(8)?,
        updated_at: row.get(9)?,
        fhir_id: row.get(10)?,
    })
}

/// Newly full-text-indexed rows at startup below which planner statistics
/// are left as they are (see `finalize_after_bootstrap`).
const STARTUP_ANALYZE_MIN_ROWS: usize = 200_000;

impl SqliteTerminologyBackend {
    /// Async wrapper around [`count_resources`] for the per-type search traits.
    pub(super) async fn count_search_matches(
        &self,
        table: &'static str,
        query: ResourceSearchQuery,
    ) -> Result<u64, HtsError> {
        let pool = self.pool().clone();
        request_blocking(move || {
            let conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            count_resources(&conn, table, &query)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))?
    }
}

pub(crate) use crate::backends::bounded_cache_insert;

/// Shared in-memory index for text-filtered implicit ValueSet expansions.
///
/// Keyed by the implicit ValueSet URL.  Values are the combined entry list
/// plus a trigram inverted index that enables O(k) filtered queries.
pub(crate) type ImplicitIndex = Arc<RwLock<HashMap<String, Arc<value_set::ImplicitConceptIndex>>>>;

/// Shared in-memory index for inline-compose ValueSet expansions.
///
/// Keyed by the DB-level cache key (`"inline-compose:{fnv64-hex}"`).  After
/// the first expansion for a given compose body the full result set is loaded
/// into this map so that subsequent requests bypass `spawn_blocking` entirely,
/// eliminating r2d2 pool contention under high concurrency (EX06 optimisation).
pub(crate) type InlineComposeIndex =
    Arc<RwLock<HashMap<String, Arc<value_set::ImplicitConceptIndex>>>>;

/// Shared in-memory index for property-filtered inline ValueSet expansions.
///
/// Keyed by `"prop-result:{fnv64-hex}"` of the compose body.  Populated on
/// the first expansion of a compose that uses property= + hierarchy filters
/// (EX08 pattern).  Stores the FULL property-matched concept set (no text
/// filter); subsequent requests apply the text filter in Rust, eliminating
/// `spawn_blocking` and r2d2 pool contention under high concurrency.
pub(crate) type PropertyResultCache =
    Arc<RwLock<HashMap<String, Arc<value_set::ImplicitConceptIndex>>>>;

/// Shared in-memory corpus index for plain multi-system text-filter expansions.
///
/// Keyed by `"plain-fts:{fnv64-hex}"` of the compose body.  Populated on the
/// first filtered expansion where every include is a plain full-system include
/// (no compose filters, no explicit concept list, no nested valueSets) — the
/// EX07 pattern.  Stores ALL concepts from the included systems (no text
/// filter); subsequent requests for the same compose (any filter term) apply
/// the text filter in Rust via the trigram index, eliminating `spawn_blocking`
/// and r2d2 pool contention under high concurrency.
pub(crate) type PlainFtsCache = Arc<RwLock<HashMap<String, Arc<value_set::ImplicitConceptIndex>>>>;

/// SQLite-backed terminology service backend.
///
/// Wraps an r2d2 connection pool. Schema migrations are applied automatically
/// at construction time via [`schema::apply`].
///
/// All [`TerminologyBackend`] operations are implemented on this type, enabling
/// it to be placed directly in [`AppState`].
///
/// [`TerminologyBackend`]: crate::traits::TerminologyBackend
/// [`AppState`]: crate::state::AppState
#[derive(Clone)]
pub struct SqliteTerminologyBackend {
    pool: Pool<SqliteConnectionManager>,
    /// In-process concept index for text-filtered implicit ValueSet expansions.
    ///
    /// Keyed by the implicit ValueSet URL; values are pre-sorted slices of
    /// all concepts for that URL loaded from `implicit_expansion_cache`.
    /// Filtering is done with pure-Rust `contains()` instead of SQLite FTS5,
    /// eliminating pool contention at high concurrency (EX03 optimisation).
    pub(crate) implicit_index: ImplicitIndex,

    /// Deduplication guard for background index-population threads.
    ///
    /// When the BFS fast path serves an EX03 request it spawns exactly one
    /// `std::thread` per URL to populate `implicit_expansion_cache` and then
    /// build the in-memory `implicit_index`.  This set prevents multiple
    /// concurrent VUs from each spawning their own thread for the same URL.
    pub(crate) bg_index_pending: Arc<Mutex<HashSet<String>>>,

    /// In-process concept index for inline-compose ValueSet expansions.
    ///
    /// Keyed by `"inline-compose:{fnv64-hex}"` — the same key used by the
    /// DB-level `implicit_expansion_cache` table.  Populated during the first
    /// expansion for each unique compose body and pre-warmed at startup from any
    /// existing cache rows, so that repeated requests (e.g. k6 benchmark VUs)
    /// bypass `spawn_blocking` entirely once the index is warm.
    pub(crate) inline_compose_index: InlineComposeIndex,

    /// In-process concept index for property-filtered inline ValueSet expansions.
    ///
    /// Keyed by `"prop-result:{fnv64-hex}"` of the compose body.  Populated on
    /// the first expansion that has property= + hierarchy compose filters (e.g.
    /// EX08: SNOMED finding-site + is-a + text).  The cached set contains ALL
    /// property-matched concepts (no text filter); subsequent requests with the
    /// same compose but a different text filter apply the filter in Rust,
    /// bypassing `spawn_blocking` and r2d2 pool contention entirely.
    pub(crate) property_result_cache: PropertyResultCache,

    /// In-process corpus index for plain multi-system text-filter expansions.
    ///
    /// Keyed by `"plain-fts:{fnv64-hex}"` of the compose body.  Populated on
    /// the first filtered expansion where every include is a plain full-system
    /// include (EX07 pattern: multi-system text filter, no compose filters).
    /// The cached set contains ALL concepts from the included systems; any
    /// subsequent request for the same compose body (regardless of text filter)
    /// is served entirely from process memory via the trigram index, bypassing
    /// `spawn_blocking` and r2d2 pool contention.
    pub(crate) plain_fts_cache: PlainFtsCache,

    // ── Per-instance perf caches (iter3) ─────────────────────────────────────
    //
    // These were originally global `OnceLock<RwLock<HashMap<...>>>` statics,
    // but cargo runs tests in parallel across threads in the same binary;
    // distinct in-memory backends sharing the globals leaked entries across
    // tests (e.g. `is_concept_abstract` for `(http://example.org/cs, A)`
    // returning a stale `true` from another test). Per-instance caches make
    // every backend self-contained.
    /// CodeSystem URL → local property codes mapping for `notSelectable`.
    pub(crate) cs_abstract_prop_cache: Arc<RwLock<PropCodesMap>>,
    /// CodeSystem URL → local property codes mapping for `inactive`.
    pub(crate) cs_inactive_prop_cache: Arc<RwLock<PropCodesMap>>,
    /// `(system_url, code) → bool` result of `is_concept_abstract`.
    pub(crate) cs_concept_abstract_cache: Arc<RwLock<ConceptFlagMap>>,
    /// `(system_url, code) → bool` result of `is_concept_inactive`.
    pub(crate) cs_concept_inactive_cache: Arc<RwLock<ConceptFlagMap>>,
    /// CodeSystem URL → highest stored version (used in error messages).
    pub(crate) cs_version_for_msg_cache: Arc<RwLock<StringOptionMap>>,
    /// CodeSystem URL → `content` column value (e.g. `Some("fragment")`).
    pub(crate) cs_content_cache: Arc<RwLock<StringOptionMap>>,
    /// ValueSet URL → highest stored version (used in error messages).
    pub(crate) vs_version_for_msg_cache: Arc<RwLock<StringOptionMap>>,
    /// `(url, version) → resolved meta` for `resolve_code_system`.
    pub(crate) cs_resolved_meta_cache: Arc<RwLock<ResolvedMetaMap>>,
    /// Cache key → assembled `LookupResponse` for `$lookup`.
    pub(crate) lookup_response_cache: Arc<RwLock<LookupResponseMap>>,
    /// Cache key → assembled `ValidateCodeResponse` for `ValueSet/$validate-code`.
    ///
    /// Same shape and motivation as `lookup_response_cache`: VC01-03 hammer the
    /// same `(url, system, code)` tuples across 50 VUs and the entire validate
    /// pipeline (resolve VS, expand, search expansion, version-mismatch checks,
    /// finish_validate_code_response) is pure-functional in the request → so a
    /// per-instance memo skips spawn_blocking, pool acquisition, and the
    /// resolve+expand SQL roundtrips. Invalidated by
    /// [`TerminologyCaches::invalidate_caches`] on bundle import and on every
    /// CRUD write.
    ///
    /// It previously carried the justification "no explicit invalidation
    /// required because hot-path bench loops reuse one backend, and tests
    /// instantiate fresh ones per case". That reasoning holds for the benchmark
    /// and for tests, and fails for a server: a `PUT` that adds or retires a
    /// code left this memo answering `$validate-code` from the superseded
    /// content indefinitely (issue #304).
    pub(crate) validate_code_response_cache: Arc<RwLock<ValidateCodeResponseMap>>,
    /// CodeSystem URL → highest stored version, used by `$validate-code` for
    /// `x-unknown-system` detection (`build_validate_response_async`). Same
    /// shape as `cs_language_cache` but per-instance to keep tests isolated.
    /// Invalidated alongside the in-memory implicit/inline indexes when
    /// `import_bundle` succeeds.
    pub(crate) cs_version_for_url_cache: Arc<RwLock<StringOptionMap>>,
    /// CodeSystem URL → existence flag, used by the per-coding existence checks
    /// in `process_vs_validate_code_inner` (VC03 hot path).  Replaces a
    /// `search(url=Some(sys), count=Some(1))` round-trip that loaded
    /// `resource_json` only to discard everything except `is_empty()`.
    /// Invalidated alongside the other per-instance caches on `import_bundle`.
    pub(crate) cs_exists_cache: Arc<RwLock<BoolMap>>,
    /// `supplements_for_system` memo, keyed by the base CodeSystem URL. The
    /// query reads `supplements` out of each supplement's `resource_json`,
    /// i.e. parses every supplement's full JSON (megabytes for a translation
    /// supplement of ICD-10) on every uncached `$lookup` / `$expand`.
    pub(crate) supplements_cache: Arc<RwLock<HashMap<String, Vec<crate::traits::SupplementInfo>>>>,
    /// Stored resources the operations work on.
    pub(crate) resource_memo: Arc<crate::backends::resource_memo::ResourceMemo>,
    /// Expansions of stored value sets, as `value_set_expansions` holds them.
    pub(crate) stored_expansions: Arc<RwLock<crate::backends::expansion_cache::StoredExpansions>>,
    pub(crate) expansion_loads: Arc<crate::backends::expansion_cache::LoadLocks>,
}

impl SqliteTerminologyBackend {
    /// Open (or create) the SQLite database at `db_path` and apply the schema.
    ///
    /// - Enables WAL journal mode for improved write concurrency.
    /// - Enables foreign key enforcement.
    /// - Creates all HTS tables if they do not yet exist.
    ///
    /// # Errors
    ///
    /// Returns [`HtsError::StorageError`] if the pool cannot be created or the
    /// schema migration fails.
    pub fn new(db_path: &str) -> Result<Self, HtsError> {
        Self::new_inner(db_path, true)
    }

    /// Like [`Self::new`] but defers the expensive `concepts_fts` prebuild and
    /// in-memory index pre-warm.
    ///
    /// The server startup path uses this so that bootstrap re-imports run
    /// *before* the FTS index is materialized: building FTS in `new` would
    /// (a) pay the 10–25 s prebuild on data that bootstrap is about to change,
    /// and (b) leave the index stale for any re-imported system. Callers MUST
    /// invoke [`Self::finalize_after_bootstrap`] before serving requests.
    pub fn new_without_fts_prebuild(db_path: &str) -> Result<Self, HtsError> {
        Self::new_inner(db_path, false)
    }

    fn new_inner(db_path: &str, prebuild_fts: bool) -> Result<Self, HtsError> {
        // Apply per-connection pragmas on every new connection from the pool.
        // journal_mode is file-level (WAL persists); the rest are per-connection.
        // `synchronous=NORMAL` is crash-safe under WAL (the journal mode set
        // at bootstrap below) and avoids an fsync on every commit — a
        // meaningful speed-up for bulk imports that commit one transaction
        // per batch of ~500 concepts.
        // PRAGMAs tuned for the benchmark sequence (EX01-03 populate large
        // implicit-cache rows that thrash the page cache; EX04/EX07/EX08 then
        // suffer from cold reads and WAL traversal).
        //   cache_size=-48000         — 48 MB per connection; 200 MB took 12 GB with 64
        //   mmap_size=2 GiB           — read paths bypass syscalls (was 256 MB)
        //   wal_autocheckpoint=5000   — let WAL grow before checkpoint, reducing
        //                               reader/writer contention during bg writes
        let manager = SqliteConnectionManager::file(db_path).with_init(|conn| {
            // The bundled SQLite is built with STAT4, under which a statement
            // is compiled again each time a parameter it filters on is bound.
            // On a database with statistics that was most of the CPU time of a
            // point lookup, and it serialized the readers on SQLite's memory
            // mutex. With this setting a plan does not depend on the values.
            conn.set_db_config(
                rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG,
                true,
            )?;
            conn.execute_batch(
                "PRAGMA foreign_keys=ON;
                 PRAGMA cache_size=-48000;
                 PRAGMA temp_store=MEMORY;
                 PRAGMA busy_timeout=30000;
                 PRAGMA synchronous=NORMAL;
                 PRAGMA mmap_size=2147483648;
                 PRAGMA wal_autocheckpoint=5000;",
            )?;
            conn.set_prepared_statement_cache_capacity(PREPARED_STATEMENTS_PER_CONNECTION);
            request_scope::install(conn)
        });

        // Create and WAL-initialize the database file with a single connection
        // before building the pool. `Pool::build()` eagerly opens `max_size`
        // connections at once; against a not-yet-existent file that is a
        // concurrent-create race which logs spurious SQLITE_IOERR ("disk I/O
        // error") from r2d2's connection-retry path. Once the file exists in
        // WAL mode, the concurrent opens below are safe.
        rusqlite::Connection::open(db_path)
            .and_then(|c| c.execute_batch("PRAGMA journal_mode=WAL;"))
            .map_err(|e| {
                HtsError::StorageError(format!("Failed to initialize SQLite database: {e}"))
            })?;

        // Pool size sized for the benchmark's 50-VU sustained load plus
        // background implicit-cache populate threads (uncapped fan-out across
        // ~100 distinct `?fhir_vs=isa/<X>` URLs in EX01). At max_size=20,
        // tokio request tasks block on `pool.get()` once the bg writers are
        // active, which dominates EX04/EX07/EX08 latency in sequential
        // benchmarks. WAL handles concurrent readers fine; only one writer
        // at a time is enforced by SQLite, so adding read slack is safe.
        let pool = Pool::builder()
            .max_size(64)
            .build(manager)
            .map_err(|e| HtsError::StorageError(format!("Failed to create SQLite pool: {e}")))?;

        // Declare early so the init block can pre-warm the in-memory indexes.
        let implicit_index: ImplicitIndex = Arc::new(RwLock::new(HashMap::new()));
        let inline_compose_index: InlineComposeIndex = Arc::new(RwLock::new(HashMap::new()));
        let property_result_cache: PropertyResultCache = Arc::new(RwLock::new(HashMap::new()));
        let plain_fts_cache: PlainFtsCache = Arc::new(RwLock::new(HashMap::new()));
        // Bootstrap: apply WAL + schema on a single connection.
        {
            let mut conn = pool.get().map_err(|e| {
                HtsError::StorageError(format!("Failed to acquire connection for init: {e}"))
            })?;

            conn.execute_batch("PRAGMA journal_mode=WAL;")
                .map_err(|e| {
                    HtsError::StorageError(format!("Failed to configure SQLite pragmas: {e}"))
                })?;

            schema::apply(&conn)
                .map_err(|e| HtsError::StorageError(format!("Failed to apply HTS schema: {e}")))?;
            schema::migrate_search_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply search column migration: {e}"))
            })?;
            schema::migrate_concept_closure(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply concept closure migration: {e}"))
            })?;
            // Drop legacy column-level UNIQUE on code_systems.url so multi-version
            // CodeSystems can share a canonical URL. Idempotent — no-op when the
            // table was already created without that constraint.
            schema::migrate_code_systems_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to drop legacy code_systems.url UNIQUE: {e}"
                ))
            })?;
            schema::migrate_value_sets_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to drop legacy value_sets.url UNIQUE: {e}"))
            })?;
            schema::migrate_concept_maps_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to drop legacy concept_maps.url UNIQUE: {e}"
                ))
            })?;
            schema::migrate_bootstrap_imports_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply bootstrap_imports column migration: {e}"
                ))
            })?;
            // MUST run after the drop_url_unique rebuilds above: those recreate
            // code_systems / value_sets from a fixed column list and would drop
            // `authority_rank` if it had been added first.
            schema::migrate_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply authority_rank migration: {e}"))
            })?;
            // Also after the rebuilds (same reason as authority_rank).
            schema::migrate_version_sort(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply version_sort migration: {e}"))
            })?;
            schema::migrate_current_pin(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply current_pin migration: {e}"))
            })?;
            schema::migrate_search_param_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply search column migration: {e}"))
            })?;
            // Unique reported ids across versions (see `crate::resource_ids`):
            // add the columns, then repair rows written without them —
            // including databases where versions still share one id.
            fhir_ids::migrate_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply fhir_id migration: {e}"))
            })?;
            fhir_ids::repair(&conn)?;
            // See crates/hts/src/backends/sqlite/schema.rs::migrate_icd9cm_reimport
            // (issue #802): clears the ICD-9-CM ledger row exactly once so an
            // already-bootstrapped database re-imports it with the fixed parser.
            schema::migrate_icd9cm_reimport(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply icd9cm reimport migration: {e}"))
            })?;
            // Must run before `migrate_concept_closure` would be useful again:
            // it drops the closure of the systems it repairs, so run the
            // closure migration once more afterwards.
            schema::migrate_property_hierarchy(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply property-hierarchy migration: {e}"))
            })?;
            schema::migrate_p25_data(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply the CDCREC/UCUM repair migration: {e}"
                ))
            })?;
            schema::migrate_p25_data2(&conn)?;
            schema::migrate_expansion_rules(&conn)?;
            schema::migrate_concept_closure(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply concept closure migration: {e}"))
            })?;
            schema::migrate_native_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply native authority_rank backfill: {e}"
                ))
            })?;
            schema::migrate_native_concept_map_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply native ConceptMap authority_rank backfill: {e}"
                ))
            })?;

            // FTS prebuild + index pre-warm. Skipped when `prebuild_fts` is
            // false (server startup path): bootstrap re-imports run first and
            // [`Self::finalize_after_bootstrap`] performs these steps once on
            // the final data. The implicit_expansion_cache is intentionally kept
            // across restarts: populate_implicit_cache runs inside a BEGIN
            // EXCLUSIVE transaction, so SQLite rolls back any partial write on
            // crash — the entries are always fully committed or fully absent.
            // Persisting the cache means repeated server restarts (e.g. benchmark
            // reruns) start warm rather than cold. Cache entries are invalidated
            // per-code-system when new data is imported (see
            // fhir_bundle::write_code_system).
            if prebuild_fts {
                // Incrementally build the concepts_fts trigram index for any
                // system not already tracked in concepts_fts_built (issue #295).
                // No blanket wipe: per-system invalidation on (re)import keeps
                // the tracker authoritative, so this only builds what is
                // genuinely missing and is a no-op on a warm reopen. For a first
                // load of large systems (SNOMED 638K, LOINC 181K) it still
                // tokenises the full corpus once. Runs synchronously before the
                // server accepts requests.
                let built = value_set::prebuild_concepts_fts(&conn);
                if built > 0 {
                    // Update query-planner statistics only when a build ran;
                    // stats persist on disk across reopens.
                    let _ = conn.execute_batch(
                        "ANALYZE concept_hierarchy; ANALYZE concepts; ANALYZE concept_closure; \
                         ANALYZE concept_properties; ANALYZE concept_designations; \
                         ANALYZE code_systems; ANALYZE value_sets; ANALYZE concept_maps;",
                    );
                }

                // Pre-warm the in-memory concept index from any implicit-expansion
                // entries that are already persisted in implicit_expansion_cache.
                // On a warm restart (e.g. repeated benchmark runs) this lets the
                // async hot path in expand() fire immediately without waiting for
                // a background build thread.  No-op on first run (empty cache).
                value_set::prebuild_implicit_index(&conn, &implicit_index);

                // Pre-warm the inline-compose in-memory index from any persisted
                // "inline-compose:*" entries.  Eliminates spawn_blocking contention
                // for repeated inline ValueSet $expand calls (e.g. EX06 benchmark).
                value_set::prebuild_inline_compose_index(&conn, &inline_compose_index);
            }
        }

        info!(db_path, "SQLite terminology backend initialized");

        Ok(Self {
            pool,
            implicit_index,
            bg_index_pending: Arc::new(Mutex::new(HashSet::new())),
            inline_compose_index,
            property_result_cache,
            plain_fts_cache,
            cs_abstract_prop_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_inactive_prop_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_concept_abstract_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_concept_inactive_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_version_for_msg_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_content_cache: Arc::new(RwLock::new(HashMap::new())),
            vs_version_for_msg_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_resolved_meta_cache: Arc::new(RwLock::new(HashMap::new())),
            lookup_response_cache: Arc::new(RwLock::new(HashMap::new())),
            validate_code_response_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_version_for_url_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_exists_cache: Arc::new(RwLock::new(HashMap::new())),
            supplements_cache: Arc::new(RwLock::new(HashMap::new())),
            stored_expansions: Default::default(),
            expansion_loads: Default::default(),
            resource_memo: Default::default(),
        })
    }

    /// Report the CodeSystem, ValueSet and ConceptMap rows that still have no
    /// `authority_rank` (see [`crate::backends::UnrankedContent`]).
    pub fn unranked_content(&self) -> Result<crate::backends::UnrankedContent, HtsError> {
        let conn = self
            .pool
            .get()
            .map_err(|e| HtsError::StorageError(format!("Failed to acquire connection: {e}")))?;
        schema::unranked_content(&conn)
            .map_err(|e| HtsError::StorageError(format!("Failed to count unranked content: {e}")))
    }

    /// Perform the post-bootstrap preparation that [`Self::new`] would normally
    /// do inline, but on the final post-import data.
    ///
    /// Intended to be called once after [`Self::new_without_fts_prebuild`] and
    /// the bootstrap directory sync, before the server begins accepting
    /// requests. It:
    ///
    /// 1. Rebuilds any concept closures that bootstrap re-imports invalidated.
    ///    `migrate_concept_closure` only touches systems that have hierarchy
    ///    edges but no closure rows, so unchanged systems cost nothing while a
    ///    re-imported SNOMED/LOINC system is rebuilt.
    /// 2. Incrementally builds the `concepts_fts` index for any system not yet
    ///    recorded in `concepts_fts_built` (missing or invalidated by a
    ///    bootstrap re-import), and refreshes the in-memory
    ///    implicit/inline-compose indexes — plus planner statistics only when a
    ///    build actually ran. Unchanged systems cost nothing, so a warm restart
    ///    does no FTS work before the server binds (issue #295).
    ///
    /// # Errors
    ///
    /// Returns [`HtsError::StorageError`] if a pooled connection cannot be
    /// acquired or the closure rebuild fails. FTS/index pre-warm failures are
    /// non-fatal (logged via the underlying helpers) and do not error.
    pub fn finalize_after_bootstrap(&self) -> Result<(), HtsError> {
        let conn = self
            .pool
            .get()
            .map_err(|e| HtsError::StorageError(format!("Failed to acquire connection: {e}")))?;

        // Rebuild closures wiped by bootstrap re-import (idempotent — only
        // systems missing closure rows are recomputed).
        schema::migrate_concept_closure(&conn).map_err(|e| {
            HtsError::StorageError(format!("Failed to rebuild concept closure: {e}"))
        })?;

        // Incrementally (re)build FTS for exactly the systems whose index is
        // missing or was invalidated by a bootstrap re-import — NOT a blanket
        // wipe + full rebuild on every boot (issue #295). When nothing changed
        // (a warm restart, or an `hts import`-prepared DB) this is a near-instant
        // no-op, so the server binds without re-tokenising the whole corpus.
        // Only refresh planner statistics when we actually built something:
        // ANALYZE stats persist on disk across restarts, so a no-op boot needs
        // none.
        // Statistics are refreshed only when the boot indexed a lot. A few
        // new systems (an IG's CodeSystems) barely move them, and a full
        // ANALYZE of a database holding SNOMED CT and LOINC reads every page:
        // on a spinning disk with a cold page cache that kept the server from
        // binding for over 20 minutes, `analysis_limit` or not. Imports still
        // run their own ANALYZE.
        let built = value_set::prebuild_concepts_fts(&conn);
        if built >= STARTUP_ANALYZE_MIN_ROWS {
            let _ = conn.execute_batch(
                "ANALYZE concept_hierarchy; ANALYZE concepts; ANALYZE concept_closure; \
                 ANALYZE concept_properties; ANALYZE concept_designations; \
                 ANALYZE code_systems; ANALYZE value_sets; ANALYZE concept_maps;",
            );
        } else if built > 0 {
            tracing::info!(
                rows = built,
                "skipping startup ANALYZE: too few newly indexed rows to matter"
            );
        }
        value_set::prebuild_implicit_index(&conn, &self.implicit_index);
        value_set::prebuild_inline_compose_index(&conn, &self.inline_compose_index);
        Ok(())
    }

    /// Open an **in-memory** SQLite database (useful for tests).
    ///
    /// Each call creates a fresh, isolated database.
    #[allow(dead_code)]
    pub fn in_memory() -> Result<Self, HtsError> {
        // Use a shared-cache URI so all pool connections share the same in-memory DB.
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let uri = format!("file:hts_mem_{id}?mode=memory&cache=shared");

        // An in-memory database has no path to tell it from the others of
        // this process: every connection carries the id instead (see
        // `value_set::database_key`).
        let manager = SqliteConnectionManager::file(&uri).with_init(move |conn| {
            request_scope::install(conn)?;
            conn.execute_batch(&format!(
                "CREATE TEMP TABLE IF NOT EXISTS {table} AS SELECT {id} AS id",
                table = value_set::MEMORY_DB_IDENTITY_TABLE
            ))
        });
        let pool = Pool::builder()
            .max_size(4)
            .build(manager)
            .map_err(|e| HtsError::StorageError(format!("Failed to create in-memory pool: {e}")))?;

        {
            let mut conn = pool.get().map_err(|e| {
                HtsError::StorageError(format!("Failed to acquire in-memory connection: {e}"))
            })?;
            conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")
                .map_err(|e| {
                    HtsError::StorageError(format!("Failed to configure in-memory pragmas: {e}"))
                })?;
            schema::apply(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply in-memory schema: {e}"))
            })?;
            schema::migrate_search_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply in-memory search column migration: {e}"
                ))
            })?;
            schema::migrate_code_systems_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to drop legacy code_systems.url UNIQUE: {e}"
                ))
            })?;
            schema::migrate_value_sets_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to drop legacy value_sets.url UNIQUE: {e}"))
            })?;
            schema::migrate_concept_maps_drop_url_unique(&mut conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to drop legacy concept_maps.url UNIQUE: {e}"
                ))
            })?;
            // See the on-disk path: must follow the drop_url_unique rebuilds.
            schema::migrate_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply authority_rank migration: {e}"))
            })?;
            // Also after the rebuilds (same reason as authority_rank).
            schema::migrate_version_sort(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply version_sort migration: {e}"))
            })?;
            schema::migrate_current_pin(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply current_pin migration: {e}"))
            })?;
            schema::migrate_search_param_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply search column migration: {e}"))
            })?;
            // Unique reported ids across versions (see `crate::resource_ids`):
            // add the columns, then repair rows written without them —
            // including databases where versions still share one id.
            fhir_ids::migrate_columns(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply fhir_id migration: {e}"))
            })?;
            fhir_ids::repair(&conn)?;
            // See crates/hts/src/backends/sqlite/schema.rs::migrate_icd9cm_reimport
            // (issue #802): clears the ICD-9-CM ledger row exactly once so an
            // already-bootstrapped database re-imports it with the fixed parser.
            schema::migrate_icd9cm_reimport(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply icd9cm reimport migration: {e}"))
            })?;
            // Must run before `migrate_concept_closure` would be useful again:
            // it drops the closure of the systems it repairs, so run the
            // closure migration once more afterwards.
            schema::migrate_property_hierarchy(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply property-hierarchy migration: {e}"))
            })?;
            schema::migrate_p25_data(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply the CDCREC/UCUM repair migration: {e}"
                ))
            })?;
            schema::migrate_p25_data2(&conn)?;
            schema::migrate_expansion_rules(&conn)?;
            schema::migrate_concept_closure(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to apply concept closure migration: {e}"))
            })?;
            schema::migrate_native_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply native authority_rank backfill: {e}"
                ))
            })?;
            schema::migrate_native_concept_map_authority_rank(&conn).map_err(|e| {
                HtsError::StorageError(format!(
                    "Failed to apply native ConceptMap authority_rank backfill: {e}"
                ))
            })?;
        }

        Ok(Self {
            pool,
            implicit_index: Arc::new(RwLock::new(HashMap::new())),
            bg_index_pending: Arc::new(Mutex::new(HashSet::new())),
            inline_compose_index: Arc::new(RwLock::new(HashMap::new())),
            property_result_cache: Arc::new(RwLock::new(HashMap::new())),
            plain_fts_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_abstract_prop_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_inactive_prop_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_concept_abstract_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_concept_inactive_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_version_for_msg_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_content_cache: Arc::new(RwLock::new(HashMap::new())),
            vs_version_for_msg_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_resolved_meta_cache: Arc::new(RwLock::new(HashMap::new())),
            lookup_response_cache: Arc::new(RwLock::new(HashMap::new())),
            validate_code_response_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_version_for_url_cache: Arc::new(RwLock::new(HashMap::new())),
            cs_exists_cache: Arc::new(RwLock::new(HashMap::new())),
            supplements_cache: Arc::new(RwLock::new(HashMap::new())),
            stored_expansions: Default::default(),
            expansion_loads: Default::default(),
            resource_memo: Default::default(),
        })
    }

    /// Borrow the underlying r2d2 connection pool.
    pub fn pool(&self) -> &Pool<SqliteConnectionManager> {
        &self.pool
    }
}

// ── TerminologyMetadata ────────────────────────────────────────────────────────

impl TerminologyMetadata for SqliteTerminologyBackend {
    fn backend_name(&self) -> &'static str {
        "sqlite"
    }

    /// Query the `code_systems` table and return all stored canonical URLs.
    fn supported_systems(&self) -> Vec<String> {
        let conn = match self.pool.get() {
            Ok(c) => c,
            Err(_) => return vec![],
        };

        let mut stmt = match conn.prepare("SELECT url FROM code_systems ORDER BY url") {
            Ok(s) => s,
            Err(_) => return vec![],
        };

        stmt.query_map([], |row| row.get::<_, String>(0))
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    /// The SQLite backend pre-materialises `concept_hierarchy` at import time,
    /// so `$subsumes` lookups are O(1) — subsumption is fully supported.
    fn supports_subsumption(&self) -> bool {
        true
    }

    /// Look up the canonical URL for a ValueSet or ConceptMap by its FHIR `id`.
    ///
    /// CodeSystem rows can share a FHIR id across versions (the synthetic
    /// storage id encodes the version), so for CodeSystem we also try matching
    /// `resource_json.id` and pick the latest version when several rows match.
    ///
    /// Returns `None` when the ID is unknown.
    fn resource_url_by_id(&self, resource_type: &str, id: &str) -> Option<String> {
        let conn = self.pool.get().ok()?;
        // The row reporting `id` (unique per stored version), else the
        // legacy storage-id / declared-id matching below.
        let table = match resource_type {
            "CodeSystem" => Some("code_systems"),
            "ValueSet" => Some("value_sets"),
            "ConceptMap" => Some("concept_maps"),
            _ => None,
        };
        if let Some(table) = table
            && let Some((sid, _)) = fhir_ids::resolve(&conn, table, id)
        {
            return fhir_ids::instance_canonical(&conn, table, &sid);
        }
        match resource_type {
            "CodeSystem" => {
                if let Ok(url) = conn.query_row(
                    "SELECT url FROM code_systems WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get::<_, String>(0),
                ) {
                    return Some(url);
                }
                let sql = format!(
                    "SELECT url FROM code_systems \
                     WHERE json_extract(resource_json, '$.id') = ?1 \
                     ORDER BY {} LIMIT 1",
                    crate::backends::cs_precedence_order_by("code_systems")
                );
                conn.query_row(&sql, rusqlite::params![id], |row| row.get::<_, String>(0))
                    .ok()
            }
            "ValueSet" => {
                if let Ok(url) = conn.query_row(
                    "SELECT url FROM value_sets WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get::<_, String>(0),
                ) {
                    return Some(url);
                }
                // Multi-version path: storage rows are keyed `<fhir-id>|<version>`,
                // so when the URL-path id is the bare FHIR id, fall back to a
                // resource_json scan and pick the latest version (matches how
                // CodeSystem reads handle the same case).
                let sql = format!(
                    "SELECT url FROM value_sets \
                     WHERE json_extract(resource_json, '$.id') = ?1 \
                     ORDER BY {} LIMIT 1",
                    crate::backends::vs_precedence_order_by("value_sets")
                );
                conn.query_row(&sql, rusqlite::params![id], |row| row.get::<_, String>(0))
                    .ok()
            }
            "ConceptMap" => conn
                .query_row(
                    "SELECT url FROM concept_maps WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get::<_, String>(0),
                )
                .ok(),
            _ => None,
        }
    }

    fn resource_json_by_id(&self, resource_type: &str, id: &str) -> Option<serde_json::Value> {
        let conn = self.pool.get().ok()?;
        let table = match resource_type {
            "CodeSystem" => "code_systems",
            "ValueSet" => "value_sets",
            "ConceptMap" => "concept_maps",
            _ => return None,
        };
        // The row reporting `id`, a storage id (best version by precedence),
        // or `<declared>-<version>` — all index lookups. Deliberately no
        // unindexed `json_extract(resource_json, '$.id')` scan: that is a full
        // scan of every stored resource (~2.3 s over 21k ValueSets) on every
        // miss, i.e. on every 404.
        let (sid, reported) = fhir_ids::resolve(&conn, table, id)?;
        let raw: Option<String> = conn
            .query_row(
                &format!("SELECT resource_json FROM {table} WHERE id = ?1"),
                [&sid],
                |row| row.get::<_, Option<String>>(0),
            )
            .ok()
            .flatten();
        let mut resource: serde_json::Value = serde_json::from_str(&raw?).ok()?;
        crate::resource_ids::apply_id(&mut resource, &reported);
        Some(resource)
    }

    fn authority_rank_by_id(&self, resource_type: &str, id: &str) -> Option<i32> {
        let conn = self.pool.get().ok()?;
        let table = match resource_type {
            "CodeSystem" => "code_systems",
            "ValueSet" => "value_sets",
            "ConceptMap" => "concept_maps",
            _ => return None,
        };
        let (sid, _reported) = fhir_ids::resolve(&conn, table, id)?;
        conn.query_row(
            &format!("SELECT authority_rank FROM {table} WHERE id = ?1"),
            [&sid],
            |row| row.get::<_, Option<i32>>(0),
        )
        .ok()
        .flatten()
    }
}

// ── Multi-version helpers (shared by code_system.rs + value_set.rs) ───────────

/// `true` for versions like `"1"` or `"2"` that should match any version
/// starting with that segment.
pub(super) fn code_system_version_is_short(ver: &str) -> bool {
    !ver.contains('.') && ver.chars().all(|c| c.is_ascii_digit())
}

/// Pick the highest-version row that matches `pattern`.
///
/// Each `x` segment in the pattern is a wildcard.  Bare numeric prefixes
/// (e.g. `"1"`) match any version starting with that segment.  Returns
/// `None` when no candidate matches.
pub(super) fn code_system_select_version_match(
    candidates: &[(String, Option<String>)],
    pattern: &str,
) -> Option<(String, Option<String>)> {
    let segments: Vec<&str> = pattern.split('.').collect();
    candidates
        .iter()
        .filter(|(_, v)| match v {
            Some(actual) => code_system_version_matches(actual, &segments),
            None => false,
        })
        .max_by(|a, b| a.1.cmp(&b.1))
        .cloned()
}

fn code_system_version_matches(actual: &str, pattern_segments: &[&str]) -> bool {
    let actual_segments: Vec<&str> = actual.split('.').collect();
    if pattern_segments.len() > actual_segments.len() {
        return false;
    }
    pattern_segments
        .iter()
        .zip(actual_segments.iter())
        .all(|(p, a)| *p == "x" || *p == *a)
}

// ── BundleImportBackend ────────────────────────────────────────────────────────

impl TerminologyCaches for SqliteTerminologyBackend {
    /// Evict every in-memory index and response memo so the next read re-derives
    /// from SQLite.
    ///
    /// Called after a bundle import *and* after every CRUD write (issue #304).
    /// Previously this cleared only the four concept indexes plus two CS
    /// metadata caches, on the argument that the response memos needed no
    /// invalidation because "hot-path bench loops reuse one backend, and tests
    /// instantiate fresh ones per case". That is true of the benchmark and
    /// false of a server: a `PUT /CodeSystem/{id}` that changes a display, or
    /// adds a code, left `lookup_response_cache` and
    /// `validate_code_response_cache` answering from the superseded content
    /// indefinitely.
    ///
    /// # Totality is enforced by the compiler
    ///
    /// The destructuring below names every field with no `..` rest pattern, so
    /// adding a seventeenth cache to [`SqliteTerminologyBackend`] fails to
    /// compile (E0027) until the author names it here and decides whether it
    /// needs clearing. The previous drift — six of sixteen caches cleared, the
    /// gap invisible — is not reachable from this shape.
    fn invalidate_caches(&self) {
        // Exhaustive by construction: no `..`. See the doc comment above.
        let Self {
            // Not a cache: the connection pool itself.
            pool: _,
            // Not a cache: a dedup guard for in-flight background index builds.
            // Clearing it would permit duplicate populate threads, not fresher
            // data — the threads it guards write to caches that this method is
            // about to empty anyway.
            bg_index_pending: _,
            implicit_index,
            inline_compose_index,
            property_result_cache,
            plain_fts_cache,
            cs_abstract_prop_cache,
            cs_inactive_prop_cache,
            cs_concept_abstract_cache,
            cs_concept_inactive_cache,
            cs_version_for_msg_cache,
            cs_content_cache,
            vs_version_for_msg_cache,
            cs_resolved_meta_cache,
            lookup_response_cache,
            validate_code_response_cache,
            cs_version_for_url_cache,
            cs_exists_cache,
            supplements_cache,
            stored_expansions,
            resource_memo,
            // Locks, no content.
            expansion_loads: _,
        } = self;

        // Clear one `RwLock`-guarded map, ignoring a poisoned lock: a poisoned
        // cache is already unusable, and failing a write because some unrelated
        // reader panicked would be worse than leaving it be.
        macro_rules! clear {
            ($($cache:expr),* $(,)?) => {
                $(if let Ok(mut guard) = $cache.write() { guard.clear(); })*
            };
        }

        clear!(
            implicit_index,
            inline_compose_index,
            property_result_cache,
            plain_fts_cache,
            cs_abstract_prop_cache,
            cs_inactive_prop_cache,
            cs_concept_abstract_cache,
            cs_concept_inactive_cache,
            cs_version_for_msg_cache,
            cs_content_cache,
            vs_version_for_msg_cache,
            cs_resolved_meta_cache,
            lookup_response_cache,
            validate_code_response_cache,
            cs_version_for_url_cache,
            cs_exists_cache,
            supplements_cache,
            stored_expansions,
        );
        resource_memo.clear();

        // Process-global caches shared by every backend instance in this
        // process. `import_code_system` / `delete_code_system` already drop
        // these on the paths they cover; doing it here too makes the hook total
        // regardless of which resource type was written, and both are cheap.
        invalidate_cs_id_cache();
        invalidate_cs_language_cache();
        crate::loinc_filters::clear();
    }
}

#[async_trait]
impl BundleImportBackend for SqliteTerminologyBackend {
    /// Parse a FHIR Bundle from raw JSON bytes and insert all contained
    /// terminology resources into SQLite.
    ///
    /// Delegates to `crate::import::fhir_bundle::import_bundle_sync` on a
    /// blocking thread to avoid holding the async executor while performing
    /// synchronous SQLite I/O.
    async fn import_bundle(
        &self,
        _ctx: &TenantContext,
        data: &[u8],
    ) -> Result<ImportStats, HtsError> {
        let pool = self.pool.clone();
        let data_vec = data.to_vec();

        let result = tokio::task::spawn_blocking(move || {
            crate::import::fhir_bundle::import_bundle_sync(&pool, &data_vec)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))?;

        if result.is_ok() {
            self.invalidate_caches();
        }

        result
    }

    /// Insert an already-parsed bundle, skipping the JSON parse step.
    async fn import_parsed(
        &self,
        _ctx: &TenantContext,
        parsed: crate::import::bundle_parser::ParsedBundle,
    ) -> Result<ImportStats, HtsError> {
        let pool = self.pool.clone();

        let result = tokio::task::spawn_blocking(move || {
            crate::import::fhir_bundle::import_parsed_sync(&pool, &parsed)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))?;

        if result.is_ok() {
            self.invalidate_caches();
        }

        result
    }

    /// Rebuild closures for systems left with hierarchy but none, on a blocking
    /// thread — the build is a recursive SQL walk that can take tens of seconds
    /// for a large system.
    async fn rebuild_missing_closures(&self) -> Result<usize, HtsError> {
        let pool = self.pool.clone();
        let rebuilt = tokio::task::spawn_blocking(move || -> Result<usize, HtsError> {
            let conn = pool.get().map_err(|e| {
                HtsError::StorageError(format!("Failed to acquire connection: {e}"))
            })?;
            schema::migrate_concept_closure(&conn).map_err(|e| {
                HtsError::StorageError(format!("Failed to rebuild concept closure: {e}"))
            })
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))??;

        if rebuilt > 0 {
            self.invalidate_caches();
        }
        Ok(rebuilt)
    }

    async fn code_system_has_concepts(
        &self,
        _ctx: &TenantContext,
        url: &str,
    ) -> Result<bool, HtsError> {
        let pool = self.pool.clone();
        let url = url.to_string();
        request_blocking(move || -> Result<bool, HtsError> {
            let conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            conn.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM concepts c
                     JOIN code_systems s ON c.system_id = s.id
                     WHERE s.url = ?1
                 )",
                rusqlite::params![url],
                |r| r.get(0),
            )
            .map_err(|e| HtsError::StorageError(e.to_string()))
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))?
    }
    async fn import_refset_members(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        members: Vec<(String, String)>,
    ) -> Result<u64, HtsError> {
        let pool = self.pool.clone();
        let (url, version) = (url.to_string(), version.map(str::to_string));
        let written = tokio::task::spawn_blocking(move || -> Result<u64, HtsError> {
            let mut conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            write_refset_members(&mut conn, &url, version.as_deref(), &members)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))??;
        // Cached expansions may hold ECL `^` results.
        self.invalidate_caches();
        Ok(written)
    }

    async fn import_snomed_model(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        data: crate::snomed::ModelImport,
    ) -> Result<u64, HtsError> {
        let pool = self.pool.clone();
        let (url, version) = (url.to_string(), version.map(str::to_string));
        let written = tokio::task::spawn_blocking(move || -> Result<u64, HtsError> {
            let mut conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            crate::snomed::store::write_sqlite(&mut conn, &url, version.as_deref(), &data)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))??;
        self.invalidate_caches();
        Ok(written)
    }

    async fn import_ndc_tables(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        data: crate::ndc::NdcTables,
    ) -> Result<u64, HtsError> {
        let pool = self.pool.clone();
        let (url, version) = (url.to_string(), version.map(str::to_string));
        let written = tokio::task::spawn_blocking(move || -> Result<u64, HtsError> {
            let mut conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            crate::ndc::store::sqlite::write(&mut conn, &url, version.as_deref(), &data)
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))??;
        self.invalidate_caches();
        Ok(written)
    }

    async fn write_concept_properties(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        clear: &[String],
        properties: Vec<crate::import::PropertyRow>,
        designations: Vec<(String, String, String)>,
    ) -> Result<(u64, u64), HtsError> {
        let pool = self.pool.clone();
        let (url, version, clear) = (url.to_string(), version.map(str::to_string), clear.to_vec());
        let nothing = clear.is_empty() && properties.is_empty() && designations.is_empty();
        let written = tokio::task::spawn_blocking(move || -> Result<(u64, u64), HtsError> {
            let mut conn = pool
                .get()
                .map_err(|e| HtsError::StorageError(format!("Pool error: {e}")))?;
            write_concept_properties(
                &mut conn,
                &url,
                version.as_deref(),
                &clear,
                &properties,
                &designations,
            )
        })
        .await
        .map_err(|e| HtsError::Internal(format!("Blocking task error: {e}")))??;
        if !nothing {
            self.invalidate_caches();
        }
        Ok(written)
    }
}

/// The `code_systems.id` of `url|version`; with no version, of the only
/// stored version of `url`.
fn resolve_system_id(
    conn: &rusqlite::Connection,
    url: &str,
    version: Option<&str>,
) -> Result<String, HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let ids: Vec<String> = match version {
        Some(v) => conn
            .prepare("SELECT id FROM code_systems WHERE url = ?1 AND version = ?2")
            .map_err(err)?
            .query_map(rusqlite::params![url, v], |r| r.get(0))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?,
        None => conn
            .prepare("SELECT id FROM code_systems WHERE url = ?1")
            .map_err(err)?
            .query_map(rusqlite::params![url], |r| r.get(0))
            .map_err(err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(err)?,
    };
    match ids.as_slice() {
        [id] => Ok(id.clone()),
        [] => Err(HtsError::NotFound(format!(
            "CodeSystem {url}{} is not imported",
            version.map(|v| format!("|{v}")).unwrap_or_default()
        ))),
        _ => Err(HtsError::InvalidRequest(format!(
            "CodeSystem {url} is stored in {} versions; name the version",
            ids.len()
        ))),
    }
}

/// [`BundleImportBackend::write_concept_properties`] in one transaction.
fn write_concept_properties(
    conn: &mut rusqlite::Connection,
    url: &str,
    version: Option<&str>,
    clear: &[String],
    properties: &[crate::import::PropertyRow],
    designations: &[(String, String, String)],
) -> Result<(u64, u64), HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let system_id = resolve_system_id(&tx, url, version)?;
    if !clear.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "DELETE FROM concept_properties
                 WHERE property = ?2
                   AND concept_id IN (SELECT id FROM concepts WHERE system_id = ?1)",
            )
            .map_err(err)?;
        for property in clear {
            stmt.execute(rusqlite::params![system_id, property])
                .map_err(err)?;
        }
    }
    let mut props = 0u64;
    if !properties.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO concept_properties (concept_id, property, value_type, value)
                 SELECT id, ?3, ?4, ?5 FROM concepts WHERE system_id = ?1 AND code = ?2",
            )
            .map_err(err)?;
        for row in properties {
            props += stmt
                .execute(rusqlite::params![
                    system_id,
                    row.code,
                    row.property,
                    row.value_type,
                    row.value
                ])
                .map_err(err)? as u64;
        }
    }
    let mut desigs = 0u64;
    if !designations.is_empty() {
        let mut stmt = tx
            .prepare_cached(
                "INSERT INTO concept_designations (concept_id, language, value)
                 SELECT c.id, ?3, ?4 FROM concepts c
                 WHERE c.system_id = ?1 AND c.code = ?2
                   AND lower(COALESCE(c.display, '')) <> lower(?4)
                   AND NOT EXISTS (SELECT 1 FROM concept_designations d
                                   WHERE d.concept_id = c.id
                                     AND d.language IS ?3
                                     AND lower(d.value) = lower(?4))",
            )
            .map_err(err)?;
        for (code, language, value) in designations {
            desigs += stmt
                .execute(rusqlite::params![system_id, code, language, value])
                .map_err(err)? as u64;
        }
    }
    if !clear.is_empty() || props > 0 || desigs > 0 {
        crate::import::fhir_bundle::invalidate_expansion_cache_for_system(&tx, url)?;
        crate::import::fhir_bundle::invalidate_implicit_expansions(&tx, url)?;
    }
    tx.commit().map_err(err)?;
    Ok((props, desigs))
}

/// Replace the `refset_members` rows of the CodeSystem `url|version` in one
/// transaction (a delete by primary-key prefix, then the inserts).
fn write_refset_members(
    conn: &mut rusqlite::Connection,
    url: &str,
    version: Option<&str>,
    members: &[(String, String)],
) -> Result<u64, HtsError> {
    use rusqlite::OptionalExtension;
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    let system_id: Option<String> = tx
        .query_row(
            "SELECT id FROM code_systems WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
            rusqlite::params![url, version],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    let Some(system_id) = system_id else {
        return Err(HtsError::NotFound(format!(
            "CodeSystem {url}|{} is not imported; cannot store its reference set members",
            version.unwrap_or("")
        )));
    };
    tx.execute(
        "DELETE FROM refset_members WHERE system_id = ?1",
        [&system_id],
    )
    .map_err(err)?;
    let mut written = 0u64;
    {
        let mut stmt = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO refset_members (system_id, refset_id, referenced_code)
                 VALUES (?1, ?2, ?3)",
            )
            .map_err(err)?;
        for (refset, code) in members {
            written += stmt.execute([&system_id, refset, code]).map_err(err)? as u64;
        }
    }
    tx.commit().map_err(err)?;
    Ok(written)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "search_plan_hm_tests.rs"]
mod search_plan_hm_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traits::TerminologyMetadata;

    /// A database written before the p25-data fixes: a flat CDCREC and a
    /// cached expansion over it. The one-time migration adds the hierarchy and
    /// drops the cache, once.
    #[tokio::test]
    async fn p25_data_migration_repairs_flat_cdcrec_and_drops_stale_expansions() {
        use crate::import::BundleImportBackend;
        let b = SqliteTerminologyBackend::in_memory().unwrap();
        let bundle = serde_json::json!({"resourceType": "Bundle", "type": "collection", "entry": [
            {"resource": {"resourceType": "CodeSystem", "id": "CDCREC",
              "url": "urn:oid:2.16.840.1.113883.6.238", "version": "1.2", "content": "complete",
              "concept": [{"code": "1000-9"}, {"code": "2028-9"}, {"code": "2039-6"}]}},
            {"resource": {"resourceType": "ValueSet", "id": "dr", "url": "http://t/vs/dr",
              "compose": {"include": [{"system": "urn:oid:2.16.840.1.113883.6.238",
                "filter": [{"property": "concept", "op": "descendent-of", "value": "1000-9"}]}]}}},
            {"resource": {"resourceType": "ValueSet", "id": "dr7", "url": "http://t/vs/dr7",
              "compose": {"include": [{"valueSet": ["http://t/vs/dr"]}]}}}
        ]});
        b.import_bundle(
            &helios_persistence::tenant::TenantContext::system(),
            &serde_json::to_vec(&bundle).unwrap(),
        )
        .await
        .unwrap();
        let conn = b.pool().get().unwrap();
        let edges = |conn: &rusqlite::Connection| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM concept_hierarchy h JOIN code_systems cs ON cs.id = h.system_id \
                 WHERE cs.url = 'urn:oid:2.16.840.1.113883.6.238'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(edges(&conn), 2, "the importer supplies the hierarchy");
        // Simulate the old state.
        conn.execute_batch(
            "DELETE FROM concept_hierarchy; DELETE FROM concept_closure;
             DELETE FROM bootstrap_imports WHERE path LIKE '#migration:cdcrec%';",
        )
        .unwrap();
        let vs_id: String = conn
            .query_row(
                "SELECT id FROM value_sets WHERE url = 'http://t/vs/dr'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO value_set_expansions (value_set_id, system_url, code) \
             VALUES (?1, 'http://terminology.hl7.org/CodeSystem/v3-NullFlavor', 'UNK')",
            [&vs_id],
        )
        .unwrap();
        // A value set built from other value sets (US Core 7 detailed-race)
        // holds only the null-flavor part of a stale expansion.
        let vs7: String = conn
            .query_row(
                "SELECT id FROM value_sets WHERE url = 'http://t/vs/dr7'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute(
            "INSERT INTO value_set_expansions (value_set_id, system_url, code) \
             VALUES (?1, 'http://terminology.hl7.org/CodeSystem/v3-NullFlavor', 'UNK')",
            [&vs7],
        )
        .unwrap();
        schema::migrate_p25_data(&conn).unwrap();
        assert_eq!(edges(&conn), 2);
        let cached: i64 = conn
            .query_row("SELECT COUNT(*) FROM value_set_expansions", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            cached, 0,
            "stale expansions over CDCREC and of value-set-built sets dropped"
        );
        // Runs once.
        conn.execute_batch("DELETE FROM concept_hierarchy").unwrap();
        schema::migrate_p25_data(&conn).unwrap();
        assert_eq!(edges(&conn), 0);
    }

    fn backend() -> SqliteTerminologyBackend {
        SqliteTerminologyBackend::in_memory().expect("in-memory backend should initialise")
    }

    #[test]
    fn backend_name_is_sqlite() {
        assert_eq!(backend().backend_name(), "sqlite");
    }

    #[test]
    fn string_search_rolls_back_after_query_error() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        let query = ResourceSearchQuery::default();
        let search = ResourceStringSearch::new(&query);

        let error = search_resources(
            &mut conn,
            "missing_search_table",
            "CodeSystem",
            query,
            search,
            false,
        )
        .unwrap_err();

        assert!(matches!(error, HtsError::StorageError(_)));
        assert!(
            conn.is_autocommit(),
            "failed search must close its transaction"
        );
    }

    #[test]
    fn supported_systems_empty_initially() {
        let b = backend();
        assert!(
            b.supported_systems().is_empty(),
            "no systems should exist in a fresh DB"
        );
    }

    #[test]
    fn supported_systems_after_insert() {
        let b = backend();

        let conn = b.pool().get().unwrap();
        conn.execute(
            "INSERT INTO code_systems (id, url, status, content, created_at, updated_at)
             VALUES ('cs1', 'http://example.org/cs', 'active', 'complete', '2024-01-01', '2024-01-01')",
            [],
        )
        .unwrap();
        drop(conn);

        let systems = b.supported_systems();
        assert_eq!(systems, vec!["http://example.org/cs".to_string()]);
    }

    #[test]
    fn supports_subsumption_is_true() {
        assert!(backend().supports_subsumption());
    }

    #[test]
    fn bounded_cache_insert_evicts_instead_of_freezing() {
        // The pre-fix policy froze the cache once full: keys beyond `max` were
        // never admitted. With eviction, the map stays at `max` but always
        // admits the newest key (the regression we are guarding against).
        let mut map: HashMap<i32, i32> = HashMap::new();
        let max = 3;
        for i in 0..100 {
            bounded_cache_insert(&mut map, i, i * 10, max);
            assert!(map.len() <= max, "cache must never exceed its bound");
            // The just-inserted key is always present (random replacement only
            // evicts a *different*, pre-existing entry to make room).
            assert_eq!(map.get(&i), Some(&(i * 10)), "newest key must be admitted");
        }
        assert_eq!(map.len(), max, "a saturated cache stays at its bound");
    }

    #[test]
    fn bounded_cache_insert_overwrite_does_not_evict() {
        // Re-inserting an existing key updates in place without evicting, so a
        // full cache of distinct keys is preserved on a refresh.
        let mut map: HashMap<&str, i32> = HashMap::new();
        let max = 2;
        bounded_cache_insert(&mut map, "a", 1, max);
        bounded_cache_insert(&mut map, "b", 2, max);
        bounded_cache_insert(&mut map, "a", 99, max); // overwrite, not grow
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("a"), Some(&99));
        assert_eq!(map.get("b"), Some(&2));
    }

    #[test]
    fn bounded_cache_insert_refuses_an_oversized_key() {
        let limit = crate::backends::BACKEND_CACHE_MAX_KEY_BYTES;
        let mut map: HashMap<String, i32> = HashMap::new();
        bounded_cache_insert(&mut map, "k".repeat(limit), 1, 8);
        assert_eq!(map.len(), 1, "a key at the limit is stored");
        bounded_cache_insert(&mut map, "k".repeat(limit + 1), 2, 8);
        assert_eq!(map.len(), 1, "a key above the limit is not stored");

        let mut pairs: HashMap<(String, String), bool> = HashMap::new();
        bounded_cache_insert(
            &mut pairs,
            ("s".repeat(limit / 2), "c".repeat(limit / 2 + 1)),
            true,
            8,
        );
        assert!(pairs.is_empty(), "a pair is measured as a whole");
    }

    #[test]
    fn bounded_cache_insert_stores_nothing_for_an_abandoned_request() {
        let mut map: HashMap<i32, i32> = HashMap::new();
        {
            let _abandoned = request_scope::abandoned_for_test();
            bounded_cache_insert(&mut map, 1, 1, 8);
            assert!(map.is_empty(), "an abandoned request must not fill a cache");
        }
        bounded_cache_insert(&mut map, 1, 1, 8);
        assert_eq!(map.get(&1), Some(&1));
    }

    #[test]
    fn bounded_cache_insert_zero_max_is_noop() {
        let mut map: HashMap<i32, i32> = HashMap::new();
        bounded_cache_insert(&mut map, 1, 1, 0);
        assert!(map.is_empty(), "max=0 must never store anything");
    }

    #[test]
    fn new_with_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("hts_test.db");
        let b = SqliteTerminologyBackend::new(db_path.to_str().unwrap())
            .expect("file-based backend should initialise");
        assert_eq!(b.backend_name(), "sqlite");
        assert!(b.supported_systems().is_empty());
    }
}
