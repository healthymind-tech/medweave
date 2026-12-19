//! PostgreSQL implementation of [`ValueSetOperations`].

#![cfg(feature = "postgres")]

use super::CachedQuery;
use async_trait::async_trait;
use helios_persistence::tenant::TenantContext;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

use crate::error::HtsError;
use crate::implicit_vs::{ImplicitVsPattern, parse_implicit_vs_url};
use crate::traits::ValueSetOperations;
use crate::types::{
    ExpandRequest, ExpandResponse, ExpansionContains, ResourceSearchQuery, ValidateCodeRequest,
    ValidateCodeResponse,
};

use super::{PostgresTerminologyBackend, error_chain};
use crate::backends::expansion_cache::{CachedExpansion, serve_from_cached};

// ── Iter 7k+: process-global cache for the closure COUNT(*) query ──────────
// `SELECT COUNT(*) FROM concept_closure WHERE (system_id, ancestor_code) =
// (?, ?)` is the per-request bottleneck on the iter 7k fast path: for a
// SNOMED root with ~140 k descendants it takes ~50-100 ms on PG (no
// index-only scan without VACUUM). The COUNT for a given (system_id,
// root_code) is invariant for the lifetime of the import, so we memoise it
// process-wide.
//
// Keyed by `(system_id, root_code)`. Cleared on import via
// `PostgresTerminologyBackend::clear_response_caches`, which mirrors the
// eviction hook used by the other per-instance caches
// (`inline_compose_cache`, `lookup_response_cache`, ...).
//
// Bounded to `CLOSURE_COUNT_CACHE_MAX` (16384) to mirror the existing
// `PG_COMPOSE_CACHE_MAX` pattern — once full, new entries are silently
// dropped. The bench pool is ~100 unique roots per system, far under the cap.
//
// Per backend instance (not process-global): two backends on different
// databases in one process must not share counts keyed by storage id.
pub(super) type ClosureCountCache = Arc<RwLock<HashMap<(String, String), u32>>>;

const CLOSURE_COUNT_CACHE_MAX: usize = 16384;

fn closure_count_get(cache: &ClosureCountCache, system_id: &str, root_code: &str) -> Option<u32> {
    cache
        .read()
        .ok()?
        .get(&(system_id.to_owned(), root_code.to_owned()))
        .copied()
}

fn closure_count_put(cache: &ClosureCountCache, system_id: &str, root_code: &str, count: u32) {
    if !crate::backends::cache_key_fits(&(system_id, root_code)) {
        return;
    }
    if let Ok(mut g) = cache.write() {
        if g.len() >= CLOSURE_COUNT_CACHE_MAX {
            return;
        }
        g.insert((system_id.to_owned(), root_code.to_owned()), count);
    }
}

// ── Iter 7n: process-global per-root prefix cache for `?fhir_vs=isa/X` ─────
// EX01 issues `GET ?fhir_vs=isa/<root>&_count=N&_offset=M` against a fixed
// pool of ~6.5k (root, count, offset) combos drawn from only ~100 distinct
// roots. The iter-7k closure fast path served each request with two SQL
// round-trips while holding a pool connection — capping EX01 at ~316 RPS at
// vu50. Iter 7m cached each (root, count, offset) PAGE, but that still paid
// ~6.5k cold DB queries to warm the pool; SQLite warms in ~100 because it
// caches per ROOT.
//
// This cache mirrors SQLite: one entry per `(root, version)` holding a
// bounded PREFIX of the root's descendant list (ordered by code). Every
// (count, offset) combo for that root then slices the prefix in memory with
// no pool connection. Caching only a prefix — not the full ~140k-descendant
// list iter 7k rejected — keeps memory tiny: the EX01 pool never pages past
// offset+count ≈ 1500, and [`CLOSURE_PREFIX_LEN`] gives generous headroom.
//
// Keyed by `fnv64(url | value_set_version)`. Cleared on import via
// `clear_response_caches`. Bounded to `CLOSURE_PREFIX_CACHE_MAX`.
pub(crate) struct RootPrefix {
    system: String,
    /// Total descendant count (closure rows for this ancestor).
    total: u32,
    /// First `<= CLOSURE_PREFIX_LEN` descendants as `(code, display)`,
    /// ordered by code — the same order the cold SQL `ORDER BY` produces.
    prefix: Vec<(String, Option<String>)>,
    /// True when `prefix` holds *every* descendant (`total <= prefix.len()`).
    complete: bool,
}

/// How many leading descendants to cache per root. The EX01 benchmark pool
/// never requests past `offset 500 + count 1000`; 4096 leaves headroom for
/// other callers while keeping the cold prefix fetch and memory bounded.
const CLOSURE_PREFIX_LEN: usize = 4096;

/// Per backend instance, like [`ClosureCountCache`].
pub(super) type RootPrefixCache = Arc<RwLock<HashMap<u64, Arc<RootPrefix>>>>;

const CLOSURE_PREFIX_CACHE_MAX: usize = 16384;

fn root_prefix_get(cache: &RootPrefixCache, key: u64) -> Option<Arc<RootPrefix>> {
    cache.read().ok()?.get(&key).cloned()
}

fn root_prefix_put(cache: &RootPrefixCache, key: u64, rp: Arc<RootPrefix>) {
    if let Ok(mut g) = cache.write() {
        if g.len() >= CLOSURE_PREFIX_CACHE_MAX {
            return;
        }
        g.insert(key, rp);
    }
}

/// Cache key for a `?fhir_vs=isa/X` root prefix — folds the URL and the
/// optional value-set version pin (count / offset are post-cache slicing
/// knobs and are NOT part of the key).
fn build_root_prefix_key(url: &str, value_set_version: Option<&str>) -> u64 {
    let canonical = format!("root-prefix|{url}|{}", value_set_version.unwrap_or(""));
    fnv64(canonical.as_bytes())
}

/// Slice the `[offset, offset + count)` window out of a cached root prefix.
/// Returns `None` when the window extends past the cached prefix and the
/// prefix is not known-complete — the caller must then fall through to a DB
/// query (the EX01 pool never triggers this).
fn serve_root_prefix(
    rp: &RootPrefix,
    offset: u32,
    count: u32,
    req_offset: Option<u32>,
) -> Option<ExpandResponse> {
    let off = offset as usize;
    let end = off.saturating_add(count as usize);
    if !rp.complete && end > rp.prefix.len() {
        return None;
    }
    let contains = rp
        .prefix
        .iter()
        .skip(off)
        .take(count as usize)
        .map(|(code, display)| ExpansionContains {
            system: rp.system.clone(),
            version: None,
            code: code.clone(),
            display: display.clone(),
            is_abstract: None,
            inactive: None,
            designations: vec![],
            properties: vec![],
            extensions: vec![],
            contains: vec![],
        })
        .collect();
    Some(ExpandResponse {
        total: Some(rp.total),
        offset: req_offset,
        contains,
        warnings: vec![],
    })
}

#[async_trait]
impl ValueSetOperations for PostgresTerminologyBackend {
    async fn find_stored(
        &self,
        ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError> {
        let generation = match self.meta.resources.get("ValueSet", &query) {
            Ok(hit) => return Ok(hit),
            Err(generation) => generation,
        };
        let found = self.search(ctx, query.clone()).await?;
        self.meta
            .resources
            .insert(generation, "ValueSet", &query, &found);
        Ok(found)
    }

    async fn expand(
        &self,
        _ctx: &TenantContext,
        req: ExpandRequest,
    ) -> Result<ExpandResponse, HtsError> {
        // Accept either a canonical URL or an inline ValueSet body. The
        // tx-ecosystem IG POSTs hundreds of fixtures with an inline `valueSet`
        // parameter (no URL) — `notSelectable/`, `language/`, `overload/`,
        // `parameters/`, `simple/`, `extensions/`, `permutations/` etc.
        // The operations layer (`operations/expand.rs`) takes care of
        // emitting `used-codesystem` parameters by reading the inline VS's
        // `compose.include[]` after the backend returns, so the backend just
        // needs to produce a correct flat/tree expansion of the inline
        // compose body. See Task A/B in the porting brief.
        if req.url.is_none() && req.value_set.is_none() {
            return Err(HtsError::InvalidRequest(
                "Missing required parameter: url (ValueSet canonical URL) \
                 or valueSet (inline ValueSet resource)"
                    .into(),
            ));
        }
        let meta_ref: &super::PgMeta = &self.meta;

        // ── Pool-free warm-hit fast path ─────────────────────────────────
        // Check the in-memory inline_compose_cache before acquiring a pool
        // connection. The bench's warm path (90%+ of requests once caches
        // are populated) does not need DB access at all; holding a pool
        // connection on warm-hit was the bottleneck causing EX01 to stay
        // at 123 RPS in iter 4+5 even with full cache coverage.
        let warm_cache_key: Option<u64> = if let Some(url) = req.url.as_deref() {
            // URL-based: key is the same as the URL cold-miss path. Skip when
            // hierarchical (those bypass the cache).
            if req.hierarchical != Some(true) {
                Some(build_url_cache_key(
                    url,
                    req.value_set_version.as_deref(),
                    req.date.as_deref(),
                    &req.force_system_versions,
                    &req.system_version_defaults,
                    &req.default_value_set_versions,
                ))
            } else {
                None
            }
        } else if let Some(vs) = req.value_set.as_ref() {
            // Inline VS: key is the same as the inline cold-miss path.
            if req.hierarchical != Some(true) && req.tx_resources.is_empty() {
                let compose_str_opt = vs.get("compose").map(|c| c.to_string());
                let contained_vec: Vec<serde_json::Value> = vs
                    .get("contained")
                    .and_then(|c| c.as_array())
                    .cloned()
                    .unwrap_or_default();
                compose_str_opt.map(|compose_str| {
                    build_inline_cache_key(
                        &compose_str,
                        &req.force_system_versions,
                        &req.system_version_defaults,
                        &req.default_value_set_versions,
                        &contained_vec,
                    )
                })
            } else {
                None
            }
        } else {
            None
        };
        if let Some(k) = warm_cache_key {
            if let Some(arc) = cache_get_initialized(&self.inline_compose_cache, k) {
                return serve_from_cached(&arc, &req);
            }
        }

        // ── Root-prefix warm-hit fast path (EX01) ────────────────────────
        // `?fhir_vs=isa/X` descendant prefixes are cached per root; a warm
        // hit slices the requested (count, offset) window in memory and
        // returns without ever acquiring a pool connection. The gate matches
        // the iter-7k closure fast path that populates the cache, so a
        // cached prefix is always semantically valid for the request.
        if let Some(url) = req.url.as_deref() {
            if let Some(count) = req.count.filter(|&c| c > 0) {
                if req.filter.is_none()
                    && req.hierarchical != Some(true)
                    && req.force_system_versions.is_empty()
                    && req.system_version_defaults.is_empty()
                    && req.default_value_set_versions.is_empty()
                    && req.tx_resources.is_empty()
                {
                    let key = build_root_prefix_key(url, req.value_set_version.as_deref());
                    if let Some(rp) = root_prefix_get(&self.root_prefix_cache, key) {
                        if let Some(resp) =
                            serve_root_prefix(&rp, req.offset.unwrap_or(0), count, req.offset)
                        {
                            return Ok(resp);
                        }
                    }
                }
            }
        }

        let _slot = self.expansion_slots.acquire().await?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let mut compose_is_enumerated = false;
        // Warnings of an inline expansion (`expansion.parameter` "warning").
        let mut expansion_warnings: Vec<String> = Vec::new();
        // Implicit ValueSets keep expansion order for text-filtered pages
        // (SQLite's implicit index); other expansions rank the hits.
        let mut implicit_result = false;
        let all_codes: Vec<ExpansionContains> = if let Some(url) = req.url.as_deref() {
            // ── `?fhir_vs` implicit ValueSet short-circuit (FHIR R4 §4.8.7) ──
            // A CodeSystem URL with `?fhir_vs` or `?fhir_vs=isa/<code>` is an
            // implicit ValueSet description. Resolving via the value_sets
            // table never matches (no stored VS has that URL); the legacy
            // `find_cs_for_implicit_vs` fallback only catches the
            // `?fhir_vs`-bare form when a CS's `.valueSet` field happens to
            // match, and never `?fhir_vs=isa/X`. Translate either form to a
            // synthetic compose so `compute_expansion` handles it via the
            // normal SNOMED hierarchy filter (mirrors sqlite's
            // `implicit_short_circuit` at backends/sqlite/value_set.rs).
            if let Some((cs_url, pattern)) = parse_implicit_vs_url(url) {
                // Resolve once and keep the id around: the iter 7k fast path
                // below needs it for the closure-table query, and the
                // existing slow path needs the existence check to reject
                // unknown CodeSystems before recurring into `compute_expansion`.
                let system_id = match resolve_system_id_pg(&client, &self.meta, &cs_url).await? {
                    Some(id) => id,
                    None => {
                        return Err(HtsError::NotFound(format!(
                            "A definition for the value Set '{url}' could not be found"
                        )));
                    }
                };

                // ── Iter 7k: paginated closure-table fast path ─────────────
                // For `?fhir_vs=isa/X` with a bounded `count` and no other
                // request modifiers we can serve the page directly off the
                // `concept_closure` table. This bypasses:
                //   * `compute_expansion` / `apply_compose_filters_pg`
                //   * `pg_filter_is_a`'s full descendant-set fetch (~140k rows
                //     for a SNOMED root) and the `Vec<ExpansionContains>`
                //     materialisation that follows
                //   * the in-memory `inline_compose_cache` Arc allocation
                //     (which only helps once warm, and at the cost of holding
                //     a 140k-element Vec per distinct `?fhir_vs=isa/<code>`)
                //
                // The PK on `concept_closure(system_id, ancestor_code,
                // descendant_code)` lets `WHERE (system_id, ancestor_code) =
                // ($1, $2) ORDER BY descendant_code` run as an index-order
                // range scan — no sort, no temp table. The JOIN to `concepts`
                // picks up the display for the page rows only.
                //
                // Iter 7a-2 (commit b6072493 "drop paginated PG fast path;
                // rely on closure-backed compute") removed this path with the
                // assumption that closure-backed `pg_filter_is_a` would be
                // fast enough. But `pg_filter_is_a` still returns the FULL
                // descendant set, so EX01/EX05 remained materialisation-bound.
                // This restores the paginated path on top of iter 7j's
                // closure table — that's the combination SQLite uses via its
                // `implicit_expansion_cache` table, and the reason SQLite
                // gets 10k RPS on EX01 vs PG's 183 RPS at iter 7j.
                //
                // Gate (all must hold) — otherwise fall through to the
                // existing closure-backed compute path which handles the
                // rare/complex cases:
                //   * pattern is `IsA(root)` (AllConcepts is the bare
                //     `?fhir_vs` form, served via different SQL elsewhere);
                //   * `count.is_some()` and `count > 0`;
                //   * `filter.is_none()` (a free-text filter would have to
                //     run over the full set);
                //   * `hierarchical != Some(true)` (tree mode disables paging);
                //   * no version pins (force/system-default/default-vs) and
                //     no `tx_resources` (those can change resolution and
                //     would diverge from the closure built at import time);
                //   * `max_expansion_size` is not enforced (the closure
                //     fast path skips the cap; matches the pattern's
                //     bounded-page semantics — caller already requested
                //     a page).
                if matches!(pattern, ImplicitVsPattern::IsA(_))
                    && req.count.filter(|&c| c > 0).is_some()
                    && req.filter.is_none()
                    && req.hierarchical != Some(true)
                    && req.force_system_versions.is_empty()
                    && req.system_version_defaults.is_empty()
                    && req.default_value_set_versions.is_empty()
                    && req.tx_resources.is_empty()
                {
                    let root_code = match &pattern {
                        ImplicitVsPattern::IsA(c) => c.clone(),
                        _ => unreachable!(),
                    };

                    // Iter 7n: fetch the root's descendant PREFIX once (PK
                    // index-order scan, no sort — `ORDER BY descendant_code`
                    // mirrors `apply_compose_filters_pg`'s code-sorted
                    // output). One extra row probes whether the prefix holds
                    // the whole expansion; if so we skip the COUNT(*)
                    // entirely. Every (count, offset) combo for this root
                    // then serves warm from the cached prefix.
                    let prefix_limit = (CLOSURE_PREFIX_LEN as i64) + 1;
                    let rows = client
                        .cq(
                            "SELECT cc.descendant_code, c.display
                               FROM concept_closure cc
                               JOIN concepts c
                                 ON c.system_id = $1 AND c.code = cc.descendant_code
                              WHERE cc.system_id = $1 AND cc.ancestor_code = $2
                              ORDER BY cc.descendant_code
                              LIMIT $3",
                            &[&system_id, &root_code, &prefix_limit],
                        )
                        .await
                        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

                    let complete = rows.len() <= CLOSURE_PREFIX_LEN;
                    let prefix: Vec<(String, Option<String>)> = rows
                        .into_iter()
                        .take(CLOSURE_PREFIX_LEN)
                        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
                        .collect();

                    // Total for `ExpandResponse.total`: free when the prefix
                    // is complete; otherwise the process-wide memoised
                    // COUNT(*) (invariant for the import lifetime).
                    let total: u32 = if complete {
                        prefix.len() as u32
                    } else if let Some(c) =
                        closure_count_get(&self.closure_count_cache, &system_id, &root_code)
                    {
                        c
                    } else {
                        let total_row = client
                            .cq_one(
                                "SELECT COUNT(*) FROM concept_closure \
                                  WHERE system_id = $1 AND ancestor_code = $2",
                                &[&system_id, &root_code],
                            )
                            .await
                            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
                        let c: i64 = total_row.get(0);
                        c.max(0) as u32
                    };
                    closure_count_put(&self.closure_count_cache, &system_id, &root_code, total);

                    let rp = Arc::new(RootPrefix {
                        system: cs_url.clone(),
                        total,
                        prefix,
                        complete,
                    });
                    root_prefix_put(
                        &self.root_prefix_cache,
                        build_root_prefix_key(url, req.value_set_version.as_deref()),
                        Arc::clone(&rp),
                    );

                    if let Some(resp) = serve_root_prefix(
                        &rp,
                        req.offset.unwrap_or(0),
                        req.count.unwrap(),
                        req.offset,
                    ) {
                        return Ok(resp);
                    }
                    // Requested window lies past the cached prefix — fall
                    // through to the compute path below (EX01 never does).
                }

                // Single-flight cache check — keyed by URL + version pins. EX01
                // hits the same `?fhir_vs=isa/<code>` per pool entry hundreds
                // of times during a 30s vu=50 run; cold-miss is a recursive
                // CTE on SNOMED. The OnceCell collapses simultaneous misses
                // onto one compute.
                let cache_key = build_url_cache_key(
                    url,
                    req.value_set_version.as_deref(),
                    req.date.as_deref(),
                    &req.force_system_versions,
                    &req.system_version_defaults,
                    &req.default_value_set_versions,
                );
                let cache_eligible = req.hierarchical != Some(true);
                let cell = if cache_eligible {
                    cache_cell(&self.inline_compose_cache, cache_key)
                } else {
                    None
                };
                if let Some(cell) = cell.as_ref() {
                    let force_sv = &req.force_system_versions;
                    let sysv = &req.system_version_defaults;
                    let defvs = &req.default_value_set_versions;
                    let client_ref = &client;
                    let cs_url_ref = &cs_url;
                    let pattern_ref = &pattern;
                    let arc = cell
                        .get_or_try_init(|| async move {
                            let compose_val = build_implicit_compose_value(cs_url_ref, pattern_ref);
                            let compose_str = compose_val.to_string();
                            let mut codes = compute_expansion(
                                client_ref,
                                meta_ref,
                                Some(&compose_str),
                                force_sv,
                                sysv,
                                defvs,
                            )
                            .await?;
                            normalize_implicit_expansion(&mut codes);
                            Ok::<_, HtsError>(std::sync::Arc::new(CachedExpansion::new(
                                codes, /*implicit=*/ true,
                            )))
                        })
                        .await?;
                    return serve_from_cached(arc, &req);
                }
                // Cache at capacity OR cache_eligible=false (hierarchical):
                // unprotected compute, no caching.
                let compose_val = build_implicit_compose_value(&cs_url, &pattern);
                let compose_str = compose_val.to_string();
                let mut codes = compute_expansion(
                    &client,
                    meta_ref,
                    Some(&compose_str),
                    &req.force_system_versions,
                    &req.system_version_defaults,
                    &req.default_value_set_versions,
                )
                .await?;
                normalize_implicit_expansion(&mut codes);
                implicit_result = true;
                codes
            } else {
                // ── URL-based path (unchanged) ───────────────────────────────────
                match resolve_value_set_versioned(
                    &client,
                    url,
                    req.value_set_version.as_deref(),
                    req.date.as_deref(),
                )
                .await
                {
                    Ok((vs_id, compose_json)) => {
                        compose_is_enumerated = compose_is_enumerated_json(compose_json.as_deref());

                        // Bypass the value_set_expansions cache when the compose
                        // describes a multi-version overload — its PRIMARY KEY
                        // (vs_id, system_url, code) silently dedupes the second
                        // version's row, dropping half the expansion. Recomputing
                        // is cheap for these small overload ValueSets.
                        let multi_version = compose_has_multi_version_pins(compose_json.as_deref());
                        // Version pins (`force-system-version`, `system-version`,
                        // `default-valueset-version`) change the result, and the
                        // DB cache is keyed by ValueSet id only: a pinned request
                        // neither reads nor writes it (SQLite does the same).
                        let pinned = !req.force_system_versions.is_empty()
                            || !req.system_version_defaults.is_empty()
                            || !req.default_value_set_versions.is_empty();
                        let use_db_cache = !multi_version && !pinned;
                        let db_cached = if use_db_cache {
                            fetch_cache(&client, &vs_id).await?
                        } else {
                            Vec::new()
                        };

                        // ── Pure-extensional fast path ─────────────────────────
                        // SQLite's `compose_page_fast`: with nothing in the DB
                        // cache yet, a bounded unpinned request for a ValueSet
                        // that only enumerates `include[].concept[]` (VSAC) is
                        // sliced straight from the compose JSON.
                        if let Some(count) = req.count.filter(|&c| c > 0) {
                            if db_cached.is_empty() && !pinned {
                                let page_offset = req.offset.unwrap_or(0) as usize;
                                if let Some((page, total)) = compose_page_fast_pg(
                                    &client,
                                    &self.meta,
                                    compose_json.as_deref(),
                                    page_offset,
                                    count as usize,
                                    req.filter.as_deref(),
                                )
                                .await?
                                {
                                    return Ok(ExpandResponse {
                                        total: Some(total),
                                        offset: req.offset,
                                        contains: page,
                                        warnings: vec![],
                                    });
                                }
                            }
                        }

                        // Single-flight in-memory cache keyed by URL, version,
                        // date and pins. A freshly computed expansion keeps its
                        // compose order (SQLite's first response, which its
                        // handler cache then keeps serving); one read back from
                        // the DB cache comes in `(system_url, code)` order, as
                        // on SQLite after a restart.
                        let cache_key = build_url_cache_key(
                            url,
                            req.value_set_version.as_deref(),
                            req.date.as_deref(),
                            &req.force_system_versions,
                            &req.system_version_defaults,
                            &req.default_value_set_versions,
                        );
                        let cache_eligible = req.hierarchical != Some(true) && !multi_version;
                        let cell = if cache_eligible {
                            cache_cell(&self.inline_compose_cache, cache_key)
                        } else {
                            None
                        };
                        if let Some(cell) = cell.as_ref() {
                            let force_sv = &req.force_system_versions;
                            let sysv = &req.system_version_defaults;
                            let defvs = &req.default_value_set_versions;
                            let client_ref = &mut client;
                            let vs_id_ref = vs_id.as_str();
                            let compose_json_ref = compose_json.as_deref();
                            // SQLite answers the request that computes the
                            // expansion with the computed list, and every later
                            // request (other count / offset / filter) from its
                            // DB cache — deduplicated by (system, code) and in
                            // that order. Same here: the computing request gets
                            // `first`, the cell keeps the DB-cache form.
                            let mut first: Option<Vec<ExpansionContains>> = None;
                            let first_ref = &mut first;
                            let arc = cell
                                .get_or_try_init(|| async move {
                                    let codes = if db_cached.is_empty() {
                                        let computed = compute_expansion(
                                            &*client_ref,
                                            meta_ref,
                                            compose_json_ref,
                                            force_sv,
                                            sysv,
                                            defvs,
                                        )
                                        .await?;
                                        if use_db_cache {
                                            populate_cache(client_ref, vs_id_ref, &computed)
                                                .await?;
                                            let stored = db_cache_form(&computed);
                                            *first_ref = Some(computed);
                                            stored
                                        } else {
                                            computed
                                        }
                                    } else {
                                        db_cached
                                    };
                                    Ok::<_, HtsError>(std::sync::Arc::new(CachedExpansion::new(
                                        codes, /*implicit=*/ false,
                                    )))
                                })
                                .await?;
                            if let Some(first) = first {
                                return serve_from_cached(
                                    &CachedExpansion::new(first, /*implicit=*/ false),
                                    &req,
                                );
                            }
                            return serve_from_cached(arc, &req);
                        }

                        // Not cacheable in memory (hierarchical / multi-version)
                        // or the cache is full: compute without it.
                        if db_cached.is_empty() {
                            let codes = compute_expansion(
                                &client,
                                meta_ref,
                                compose_json.as_deref(),
                                &req.force_system_versions,
                                &req.system_version_defaults,
                                &req.default_value_set_versions,
                            )
                            .await?;
                            if use_db_cache {
                                populate_cache(&mut client, &vs_id, &codes).await?;
                            }
                            codes
                        } else {
                            db_cached
                        }
                    }
                    Err(HtsError::NotFound(_)) => {
                        // A CodeSystem whose `valueSet` names this URL: its
                        // all-concepts expansion, served like SQLite's implicit
                        // cache (code order, filtered hits in that order).
                        let cs_url =
                            find_cs_for_implicit_vs(&client, url, req.date.as_deref()).await?;
                        let compose = serde_json::json!({
                            "include": [{ "system": cs_url }]
                        })
                        .to_string();
                        let mut codes = compute_expansion(
                            &client,
                            meta_ref,
                            Some(&compose),
                            &req.force_system_versions,
                            &req.system_version_defaults,
                            &req.default_value_set_versions,
                        )
                        .await?;
                        normalize_implicit_expansion(&mut codes);
                        implicit_result = true;
                        codes
                    }
                    Err(e) => return Err(e),
                }
            }
        } else {
            // ── Inline-ValueSet path ─────────────────────────────────────────
            // The caller passed a full ValueSet resource in the `valueSet`
            // Parameters entry; treat its `.compose` as authoritative.
            // Mirrors `sqlite::value_set::expand`'s `if let Some(vs_resource)
            // = req.value_set` branch. We deliberately skip the
            // `value_set_expansions` cache: that table is keyed by stored VS
            // id, and an inline body has no id we can safely key on.
            //
            // TODO: parity — SQLite caches inline composes in the
            // `implicit_expansion_cache` table under an `inline-compose:<hash>`
            // key, plus an in-memory `inline_compose_index`. Porting both is
            // performance-only; correctness here matches SQLite without them.
            // TODO: parity — SQLite threads request `force_system_versions`,
            // `system_version_defaults`, `default_value_set_versions`, and
            // `tx_resources` through an `InlineResolutionContext` so nested
            // `compose.include[].valueSet[]` refs honour the pins. PG's
            // `compute_expansion` doesn't accept those yet.
            // TODO: parity — SQLite emits an empty-compose NotFound
            // ("None of the systems in the inline ValueSet compose could be
            // resolved") when every include misses. PG silently returns an
            // empty expansion here; the IG fixtures we care about all have
            // resolvable systems so this hasn't bitten yet.
            let vs = req.value_set.as_ref().expect("inline VS branch");
            let compose = vs.get("compose");
            // Pull the inline VS's `contained[]` so `compose.include[].
            // valueSet[]: ["#fragment"]` references can resolve to inline
            // contained ValueSets — drives the IG `simple/simple-expand-
            // contained` and `validation/validate-contained-good` fixtures.
            let contained_vec: Vec<serde_json::Value> = vs
                .get("contained")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();

            if let Some(compose_val) = compose {
                compose_is_enumerated = compose_is_enumerated_value(compose_val);
                let compose_str = compose_val.to_string();

                // No compose-JSON shortcut for an inline ValueSet (SQLite only
                // takes it for stored ones): an inline enumeration is expanded
                // against the CodeSystems, so unknown codes drop out and the
                // CodeSystem's display and abstract children apply.

                // ── Iter 7k: paginated closure-table fast path (inline VS) ─
                // Mirrors the URL `?fhir_vs=isa/X` fast path above for the
                // narrow inline-VS shape that EX05 emits with a single is-a
                // filter (and EX02 with a single descendent-of filter) and
                // no other constraints. The intersected multi-filter case
                // (e.g. is-a AND property=) is harder to serve from the
                // closure alone and falls through to the existing path; the
                // conservative-scope conditions below capture only the
                // single-filter pool entries.
                //
                // Conditions (all must hold; otherwise fall through):
                //   * `compose.include` has exactly one entry with a `system`;
                //   * that entry has exactly one `filter[]`: op=is-a or
                //     op=descendent-of on property=concept with a non-empty
                //     `value` (`descendent-of` excludes the root itself);
                //   * no `concept[]`, no nested `valueSet[]` refs;
                //   * no top-level `exclude[]`;
                //   * no version pins (force/system-default/default-vs),
                //     no `tx_resources`, no contained VS refs;
                //   * `count.is_some()` and `count > 0`, `filter.is_none()`,
                //     `hierarchical != Some(true)`;
                //   * the include's `system` resolves to a known CodeSystem.
                if req.count.filter(|&c| c > 0).is_some()
                    && req.filter.is_none()
                    && req.hierarchical != Some(true)
                    && req.force_system_versions.is_empty()
                    && req.system_version_defaults.is_empty()
                    && req.default_value_set_versions.is_empty()
                    && req.tx_resources.is_empty()
                    && contained_vec.is_empty()
                {
                    if let Some((cs_url_isa, root_code_isa, exclude_self)) =
                        extract_single_hierarchy_include(compose_val)
                    {
                        if let Some(system_id_isa) =
                            resolve_system_id_pg(&client, &self.meta, &cs_url_isa).await?
                        {
                            let limit = i64::from(req.count.unwrap());
                            let offset = i64::from(req.offset.unwrap_or(0));

                            // Iter 7k+: process-global COUNT memo (see the
                            // URL fast path above for rationale). The memo
                            // stores the raw is-a count (closure rows for
                            // ancestor=root, self-link included); for
                            // `descendent-of` the strict-subtree total drops
                            // the root's own self-link.
                            let raw_total: u32 = if let Some(c) = closure_count_get(
                                &self.closure_count_cache,
                                &system_id_isa,
                                &root_code_isa,
                            ) {
                                c
                            } else {
                                let total_row = client
                                    .cq_one(
                                        "SELECT COUNT(*) FROM concept_closure \
                                          WHERE system_id = $1 AND ancestor_code = $2",
                                        &[&system_id_isa, &root_code_isa],
                                    )
                                    .await
                                    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
                                let c: i64 = total_row.get(0);
                                let c = c.max(0) as u32;
                                closure_count_put(
                                    &self.closure_count_cache,
                                    &system_id_isa,
                                    &root_code_isa,
                                    c,
                                );
                                c
                            };
                            let total: u32 = if exclude_self {
                                raw_total.saturating_sub(1)
                            } else {
                                raw_total
                            };

                            // `descendent-of` excludes the root's self-link
                            // `(root, root)` from the closure scan.
                            let page_sql = if exclude_self {
                                "SELECT cc.descendant_code, c.display
                                       FROM concept_closure cc
                                       JOIN concepts c
                                         ON c.system_id = $1
                                        AND c.code = cc.descendant_code
                                      WHERE cc.system_id = $1
                                        AND cc.ancestor_code = $2
                                        AND cc.descendant_code <> cc.ancestor_code
                                      ORDER BY cc.descendant_code
                                      LIMIT $3 OFFSET $4"
                            } else {
                                "SELECT cc.descendant_code, c.display
                                       FROM concept_closure cc
                                       JOIN concepts c
                                         ON c.system_id = $1
                                        AND c.code = cc.descendant_code
                                      WHERE cc.system_id = $1
                                        AND cc.ancestor_code = $2
                                      ORDER BY cc.descendant_code
                                      LIMIT $3 OFFSET $4"
                            };
                            let rows = client
                                .cq(page_sql, &[&system_id_isa, &root_code_isa, &limit, &offset])
                                .await
                                .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

                            let contains: Vec<ExpansionContains> = rows
                                .into_iter()
                                .map(|r| ExpansionContains {
                                    system: cs_url_isa.clone(),
                                    version: None,
                                    code: r.get(0),
                                    display: r.get(1),
                                    is_abstract: None,
                                    inactive: None,
                                    designations: vec![],
                                    properties: vec![],
                                    extensions: vec![],
                                    contains: vec![],
                                })
                                .collect();

                            return Ok(ExpandResponse {
                                total: Some(total),
                                offset: req.offset,
                                contains,
                                warnings: vec![],
                            });
                        }
                    }
                }

                // Single-flight inline-compose cache — EX02/05/06/07/08 POST
                // identical inline composes per pool entry. The OnceCell
                // collapses simultaneous misses onto one compute; warm-hit
                // skips the recursive-CTE / pg_filter_is_a expansion entirely.
                let cache_key = build_inline_cache_key(
                    &compose_str,
                    &req.force_system_versions,
                    &req.system_version_defaults,
                    &req.default_value_set_versions,
                    &contained_vec,
                );
                let cache_eligible = req.hierarchical != Some(true) && req.tx_resources.is_empty();
                let cell = if cache_eligible {
                    cache_cell(&self.inline_compose_cache, cache_key)
                } else {
                    None
                };
                let include_count = compose_val["include"].as_array().map_or(0, |a| a.len());
                if let Some(cell) = cell.as_ref() {
                    let force_sv = &req.force_system_versions;
                    let sysv = &req.system_version_defaults;
                    let defvs = &req.default_value_set_versions;
                    let client_ref = &client;
                    let compose_str_ref = compose_str.as_str();
                    let contained_ref = contained_vec.as_slice();
                    let arc = cell
                        .get_or_try_init(|| async move {
                            let (codes, warnings) = compute_expansion_inline(
                                client_ref,
                                meta_ref,
                                Some(compose_str_ref),
                                force_sv,
                                sysv,
                                defvs,
                                contained_ref,
                                &[],
                            )
                            .await?;
                            total_miss_guard(include_count, &codes, &warnings)?;
                            let mut codes = codes;
                            strip_cacheable_inline_versions(
                                &mut codes,
                                &warnings,
                                contained_ref,
                                &[],
                            );
                            Ok::<_, HtsError>(std::sync::Arc::new(
                                CachedExpansion::new(codes, /*implicit=*/ false)
                                    .with_warnings(warnings),
                            ))
                        })
                        .await?;
                    return serve_from_cached(arc, &req);
                }
                // Non-cacheable branch (hierarchical / tx_resources) or
                // cache at capacity: unprotected compute, no caching.
                let (codes, warnings) = compute_expansion_inline(
                    &client,
                    meta_ref,
                    Some(&compose_str),
                    &req.force_system_versions,
                    &req.system_version_defaults,
                    &req.default_value_set_versions,
                    &contained_vec,
                    &req.tx_resources,
                )
                .await?;
                total_miss_guard(include_count, &codes, &warnings)?;
                let mut codes = codes;
                strip_cacheable_inline_versions(
                    &mut codes,
                    &warnings,
                    &contained_vec,
                    &req.tx_resources,
                );
                expansion_warnings = warnings;
                codes
            } else {
                // No compose: nothing to expand (SQLite returns an empty
                // expansion too, also when the body carries an `expansion`).
                Vec::new()
            }
        };

        // Text filter, ordering, size cap and paging — one implementation for
        // the cached and the uncached paths.
        if req.hierarchical == Some(true) && !compose_is_enumerated {
            // Tree mode: the filtered, ranked flat list nested under its
            // in-result parents; unpaged. A tree ignores count and offset and
            // returns every code, so it is held to the limit whether or not
            // count was sent (upstream #2779).
            let filtered = filter_and_rank(all_codes, req.filter.as_deref(), implicit_result);
            let total = filtered.len() as u32;
            if let Some(limit) = req.max_expansion_size
                && total > limit
            {
                return Err(HtsError::expansion_too_costly(
                    "ValueSet expansion",
                    total,
                    limit,
                ));
            }
            let tree =
                build_hierarchical_expansion(&client, filtered, req.max_expansion_size).await?;
            return Ok(ExpandResponse {
                total: Some(total),
                offset: None,
                contains: tree,
                warnings: expansion_warnings,
            });
        }
        serve_from_cached(
            &CachedExpansion::new(all_codes, implicit_result).with_warnings(expansion_warnings),
            &req,
        )
    }

    async fn value_set_version_for_url(
        &self,
        _ctx: &TenantContext,
        url: &str,
    ) -> Result<Option<String>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        Ok(lookup_value_set_version(&client, &self.meta, url).await)
    }

    async fn validate_code(
        &self,
        _ctx: &TenantContext,
        req: ValidateCodeRequest,
    ) -> Result<ValidateCodeResponse, HtsError> {
        let url = req.url.clone().ok_or_else(|| {
            HtsError::InvalidRequest(
                "Missing required parameter: url (ValueSet canonical URL)".into(),
            )
        })?;

        if let Some(resp) = crate::bcp13::validate_mimetypes_code(&url, &req) {
            return Ok(resp);
        }

        // Per-instance response memo, keyed like SQLite's on every request
        // field that shapes the answer; skipped when a default-valueset-version
        // pin is set (as SQLite does). Errors are never cached.
        let cache_key: Option<String> = req.default_value_set_versions.is_empty().then(|| {
            format!(
                "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                url,
                req.value_set_version.as_deref().unwrap_or(""),
                req.system.as_deref().unwrap_or(""),
                req.code,
                req.version.as_deref().unwrap_or(""),
                req.display.as_deref().unwrap_or(""),
                req.include_abstract
                    .map(|b| if b { "1" } else { "0" })
                    .unwrap_or(""),
                req.date.as_deref().unwrap_or(""),
                req.input_form.as_deref().unwrap_or(""),
                req.lenient_display_validation
                    .map(|b| if b { "1" } else { "0" })
                    .unwrap_or(""),
            )
        });
        if let Some(k) = cache_key.as_ref() {
            if let Ok(read) = self.validate_code_response_cache.read() {
                if let Some(hit) = read.get(k) {
                    return Ok((**hit).clone());
                }
            }
        }
        let response = self.validate_code_uncached(url, req).await?;
        if let Some(k) = cache_key {
            if let Ok(mut w) = self.validate_code_response_cache.write() {
                crate::backends::bounded_cache_insert(
                    &mut *w,
                    k,
                    Arc::new(response.clone()),
                    super::PG_VALIDATE_CODE_RESPONSE_CACHE_MAX,
                );
            }
        }
        Ok(response)
    }

    async fn count(
        &self,
        _ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<u64, HtsError> {
        self.count_search_matches("value_sets", query).await
    }

    /// Search ValueSet resources by query parameters.
    ///
    /// `url`, `version`, and `status` use exact matching. `name` and `title`
    /// use normalized FHIR prefix matching by default and support `:contains`
    /// and `:exact`. Multiple populated fields are ANDed.
    async fn search(
        &self,
        _ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        super::search_table(&mut client, "value_sets", "ValueSet", query, true).await
    }
}

impl PostgresTerminologyBackend {
    /// `ValueSet/$validate-code` without the response memo.
    async fn validate_code_uncached(
        &self,
        url: String,
        req: ValidateCodeRequest,
    ) -> Result<ValidateCodeResponse, HtsError> {
        let meta_ref: &super::PgMeta = &self.meta;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // ?fhir_vs URLs: a persisted stub VS with one of those canonical URLs
        // would expand to zero codes and force result=false for every input —
        // short-circuit straight to the implicit-VS validator.
        let implicit_short_circuit = parse_implicit_vs_url(&url).is_some();

        let resolution = if implicit_short_circuit {
            Err(HtsError::NotFound("__fhir_vs_short_circuit__".into()))
        } else {
            resolve_value_set_versioned(
                &client,
                &url,
                req.value_set_version.as_deref(),
                req.date.as_deref(),
            )
            .await
        };

        let (all_codes, compose_json_for_version): (Vec<ExpansionContains>, Option<String>) =
            match resolution {
                Ok((vs_id, compose_json)) => {
                    let saved = compose_json.clone();
                    // Bypass the value_set_expansions cache when the compose
                    // describes a multi-version overload (see expand path for
                    // the same rationale).
                    let multi_version = compose_has_multi_version_pins(compose_json.as_deref());
                    // Also bypass when a default-valueset-version pin is in
                    // effect — the cached expansion reflects the unpinned
                    // resolution of any nested `compose.include[].valueSet[]`
                    // refs (latest version), which would diverge from the
                    // pinned version's content. Mirrors sqlite/value_set.rs:1318-1324.
                    let has_vs_pin = !req.default_value_set_versions.is_empty();
                    let cached = if multi_version || has_vs_pin {
                        None
                    } else {
                        fetch_cache_for_code(
                            &client,
                            meta_ref,
                            &vs_id,
                            req.system.as_deref(),
                            &req.code,
                        )
                        .await?
                    };
                    let codes = if let Some(hits) = cached {
                        hits
                    } else {
                        // ValidateCodeRequest doesn't carry the
                        // force-system-version / system-version pins
                        // (those are $expand-only request params), so
                        // pass empty maps for those. The IG-level
                        // interaction between validate-code and
                        // force-system-version is handled separately via
                        // the version-mismatch detector below.
                        //
                        // It DOES carry default_value_set_versions, which
                        // controls how `compose.include[].valueSet[]` refs
                        // are version-pinned during indirect resolution
                        // (Cluster C). Without threading this, the
                        // `valueset-version/coding-indirect-zero-pinned`
                        // fixture regressed when indirect refs started
                        // resolving — they'd always pick the latest VS
                        // instead of honouring the request-side pin.
                        // validate-code is allowed to expand against a VS
                        // whose compose.include pins a CS-version that
                        // doesn't resolve — the validate-code response path
                        // emits its own UNKNOWN_CODESYSTEM_VERSION (no `_EXP`
                        // suffix) issue. Convert the
                        // `__UNKNOWN_CS_VERSION_EXP__` sentinel raised by
                        // compute_expansion into an empty include contribution
                        // here so the sentinel only escapes through the
                        // `$expand` handler (which renders the 4xx
                        // OperationOutcome with UNKNOWN_CODESYSTEM_VERSION_EXP
                        // the IG version/vs-expand-v-wb fixtures expect).
                        // Mirrors sqlite/value_set.rs:1318-1357.
                        let _slot = match self.expansion_slots.try_acquire() {
                            Some(slot) => slot,
                            None => {
                                drop(client);
                                let slot = self.expansion_slots.acquire().await?;
                                client = self.pool.get().await.map_err(|e| {
                                    HtsError::StorageError(format!(
                                        "Pool error: {}",
                                        error_chain(&e)
                                    ))
                                })?;
                                slot
                            }
                        };
                        let empty: HashMap<String, String> = HashMap::new();
                        let codes = match compute_expansion(
                            &client,
                            meta_ref,
                            compose_json.as_deref(),
                            &empty,
                            &empty,
                            &req.default_value_set_versions,
                        )
                        .await
                        {
                            Ok(c) => c,
                            Err(HtsError::NotFound(msg))
                                if msg.starts_with("__UNKNOWN_CS_VERSION_EXP__:") =>
                            {
                                Vec::new()
                            }
                            Err(e) => return Err(e),
                        };
                        if !multi_version && !has_vs_pin {
                            populate_cache(&mut client, &vs_id, &codes).await?;
                        }
                        codes
                    };
                    (codes, saved)
                }
                Err(HtsError::NotFound(_)) => {
                    // ?fhir_vs implicit ValueSet: targeted O(1)/O(depth) lookup.
                    if let Some((cs_url, pattern)) = parse_implicit_vs_url(&url) {
                        let found = validate_fhir_vs(
                            &client,
                            &self.meta,
                            &cs_url,
                            &pattern,
                            &req.code,
                            req.system.as_deref(),
                        )
                        .await?;
                        let abstract_for_msg = req.include_abstract == Some(false)
                            && match found.as_ref() {
                                Some(c) => {
                                    is_concept_abstract(&client, &self.meta, &c.system, &c.code)
                                        .await
                                }
                                None => false,
                            };
                        let inactive_for_msg = match found.as_ref() {
                            Some(c) => {
                                is_concept_inactive(&client, &self.meta, &c.system, &c.code).await
                            }
                            None => false,
                        };
                        let inactive_in_cs = if found.is_none() {
                            match req.system.as_deref() {
                                Some(s) => {
                                    is_concept_inactive(&client, &self.meta, s, &req.code).await
                                }
                                None => false,
                            }
                        } else {
                            false
                        };
                        let code_unknown_in_cs = if found.is_none() {
                            match req.system.as_deref() {
                                Some(s) => !is_code_in_cs(&client, s, &req.code).await,
                                None => false,
                            }
                        } else {
                            false
                        };
                        let cs_version = match req.system.as_deref() {
                            Some(s) => cs_version_for_msg(&client, &self.meta, s).await,
                            None => None,
                        };
                        let cs_content: Option<String> = match req.system.as_deref() {
                            Some(s) => cs_content_for_url(&client, &self.meta, s).await,
                            None => None,
                        };
                        let vs_version_owned =
                            lookup_value_set_version(&client, &self.meta, &url).await;
                        return finish_validate_code_response(
                            found,
                            &req.code,
                            &url,
                            req.display.as_deref(),
                            req.system.as_deref(),
                            abstract_for_msg,
                            inactive_for_msg,
                            vs_version_owned.as_deref(),
                            inactive_in_cs,
                            false, // an implicit ValueSet keeps inactive codes
                            code_unknown_in_cs,
                            false,
                            cs_version.as_deref(),
                            req.version.as_deref(),
                            req.lenient_display_validation.unwrap_or(false),
                            cs_content.as_deref(),
                            None,
                            None,
                        );
                    }

                    // CodeSystem.valueSet link: find the backing CS and
                    // treat it as an AllConcepts implicit ValueSet.
                    // TODO: parity — port the SQLite `implicit_expansion_cache`
                    // table for repeated lookups instead of recomputing.
                    match find_cs_for_implicit_vs(&client, &url, req.date.as_deref()).await {
                        Ok(cs_url) => {
                            let pattern = ImplicitVsPattern::AllConcepts;
                            let found = validate_fhir_vs(
                                &client,
                                &self.meta,
                                &cs_url,
                                &pattern,
                                &req.code,
                                req.system.as_deref(),
                            )
                            .await?;
                            // SQLite reports abstract here whatever
                            // `includeAbstract` says.
                            let abstract_for_msg = match found.as_ref() {
                                Some(c) => {
                                    is_concept_abstract(&client, &self.meta, &c.system, &c.code)
                                        .await
                                }
                                None => false,
                            };
                            let inactive_for_msg = match found.as_ref() {
                                Some(c) => {
                                    is_concept_inactive(&client, &self.meta, &c.system, &c.code)
                                        .await
                                }
                                None => false,
                            };
                            let inactive_in_cs = if found.is_none() {
                                match req.system.as_deref() {
                                    Some(s) => {
                                        is_concept_inactive(&client, &self.meta, s, &req.code).await
                                    }
                                    None => false,
                                }
                            } else {
                                false
                            };
                            let code_unknown_in_cs = if found.is_none() {
                                match req.system.as_deref() {
                                    Some(s) => !is_code_in_cs(&client, s, &req.code).await,
                                    None => false,
                                }
                            } else {
                                false
                            };
                            let cs_version = match req.system.as_deref() {
                                Some(s) => cs_version_for_msg(&client, &self.meta, s).await,
                                None => None,
                            };
                            let cs_content: Option<String> = match req.system.as_deref() {
                                Some(s) => cs_content_for_url(&client, &self.meta, s).await,
                                None => None,
                            };
                            let vs_version_owned =
                                lookup_value_set_version(&client, &self.meta, &url).await;
                            return finish_validate_code_response(
                                found,
                                &req.code,
                                &url,
                                req.display.as_deref(),
                                req.system.as_deref(),
                                abstract_for_msg,
                                inactive_for_msg,
                                vs_version_owned.as_deref(),
                                inactive_in_cs,
                                false, // an implicit ValueSet keeps inactive codes
                                code_unknown_in_cs,
                                false,
                                cs_version.as_deref(),
                                req.version.as_deref(),
                                req.lenient_display_validation.unwrap_or(false),
                                cs_content.as_deref(),
                                None,
                                None,
                            );
                        }
                        Err(_) => {
                            // No explicit VS, no `?fhir_vs` implicit form, no
                            // CodeSystem.valueSet link — the canonical is truly
                            // unresolvable. Bubble as `HtsError::NotFound` so
                            // the handler emits a top-level OperationOutcome
                            // (4xx) per the IG `version/*-vsbb-*` fixtures, not
                            // a `Parameters { result: false }` wrapper.
                            return Err(HtsError::NotFound(format!(
                                "A definition for the value Set '{url}' could not be found"
                            )));
                        }
                    }
                }
                Err(e) => return Err(e),
            };

        // Search the expansion for the requested code — the same steps, in
        // the same order, as SQLite's `validate_code`: candidates (with the
        // case-insensitive fallback), inferSystem ambiguity, candidate choice
        // for overloads and version pins, then version-mismatch detection
        // against the effective system.
        let req_ver_exact: Option<&str> = req
            .version
            .as_deref()
            .filter(|v| !v.contains(".x") && *v != "x");

        let mut candidates: Vec<&ExpansionContains> = if let Some(system) = req.system.as_deref() {
            all_codes
                .iter()
                .filter(|c| c.system == system && c.code == req.code)
                .collect()
        } else {
            all_codes.iter().filter(|c| c.code == req.code).collect()
        };

        // Case-insensitive fallback for systems with caseSensitive: false.
        let mut normalized_code: Option<String> = None;
        if candidates.is_empty() {
            let ci_candidates: Vec<&ExpansionContains> = if let Some(system) = req.system.as_deref()
            {
                all_codes
                    .iter()
                    .filter(|c| c.system == system && c.code.eq_ignore_ascii_case(&req.code))
                    .collect()
            } else {
                all_codes
                    .iter()
                    .filter(|c| c.code.eq_ignore_ascii_case(&req.code))
                    .collect()
            };
            let mut ci_filtered: Vec<&ExpansionContains> = Vec::new();
            for c in ci_candidates {
                if cs_is_case_insensitive(&client, &self.meta, &c.system).await {
                    ci_filtered.push(c);
                }
            }
            if !ci_filtered.is_empty() {
                if let Some(c) = ci_filtered.first() {
                    if c.code != req.code {
                        normalized_code = Some(c.code.clone());
                    }
                }
                candidates = ci_filtered;
            }
        }

        // inferSystem ambiguity: when the caller did not supply a system
        // and the bare code matches in two or more distinct CodeSystems
        // within the VS expansion, the system URI cannot be inferred. The
        // IG `errors/errors-combination-bad` fixture expects two issues:
        // not-in-vs + cannot-infer ("multiple matches"). Mirrors
        // sqlite/value_set.rs:1569-1644.
        if req.system.is_none() && !candidates.is_empty() {
            let distinct_systems: std::collections::BTreeSet<String> =
                candidates.iter().map(|c| c.system.clone()).collect();
            if distinct_systems.len() >= 2 {
                let systems_list: Vec<String> = distinct_systems.into_iter().collect();
                let vs_v = lookup_value_set_version(&client, &self.meta, &url).await;
                let vs_canonical = match vs_v.as_deref() {
                    Some(v) if !v.is_empty() => format!("{url}|{v}"),
                    _ => url.clone(),
                };
                let cannot_infer_text = format!(
                    "The System URI could not be determined for the code '{}' in the ValueSet '{}': value set expansion has multiple matches: {}",
                    req.code,
                    vs_canonical,
                    systems_list.join(",")
                );
                let not_in_vs_text = format!(
                    "The provided code '#{}' is not in the value set '{}'",
                    req.code, vs_canonical
                );
                let issues = vec![
                    crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "code-invalid".into(),
                        tx_code: "not-in-vs".into(),
                        text: not_in_vs_text.clone(),
                        expression: Some("code".into()),
                        location: Some("code".into()),
                        message_id: Some(
                            "None_of_the_provided_codes_are_in_the_value_set_one".into(),
                        ),
                    },
                    crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "not-found".into(),
                        tx_code: "cannot-infer".into(),
                        text: cannot_infer_text.clone(),
                        expression: Some("code".into()),
                        location: Some("code".into()),
                        message_id: Some(
                            "Unable_to_resolve_system__value_set_has_multiple_matches".into(),
                        ),
                    },
                ];
                let mut texts: Vec<&str> = issues.iter().map(|i| i.text.as_str()).collect();
                texts.sort_unstable();
                let message = texts.join("; ");
                return Ok(crate::types::ValidateCodeResponse {
                    result: false,
                    message: Some(message),
                    display: None,
                    system: None,
                    cs_version: None,
                    inactive: None,
                    issues,
                    caused_by_unknown_system: None,
                    concept_status: None,
                    normalized_code: None,
                });
            }
        }

        let found: Option<ExpansionContains> = if candidates.is_empty() {
            None
        } else if let Some(req_v) = req_ver_exact {
            // (1) Explicit version pin. When a candidate exists at the
            // requested version use it directly.
            //
            // When no candidate matches the requested version we have to
            // discriminate between two scenarios:
            //   (a) Overload pattern (multiple candidates from different
            //       versions, the requested version simply lacks the code):
            //       returning None lets the not-in-VS + Unknown_Code_in_Version
            //       diagnostics fire — what `validate-bad-v1code4` /
            //       `validate-bad-v2code3` expect.
            //   (b) Single-include / single-candidate case where the
            //       requested version genuinely doesn't exist as a stored
            //       CS row (the failure is UNKNOWN_CODESYSTEM_VERSION, not
            //       Unknown_Code_in_Version): the IG `code-vbb-vs10`,
            //       `simple-code-bad-version1`, etc. expect to still echo
            //       the lone candidate's display so the consumer can see
            //       which code's metadata is being shown — fall back.
            //
            // Mirrors `sqlite/value_set.rs:1644-1702`.
            let exact_clone = candidates
                .iter()
                .find(|c| c.version.as_deref() == Some(req_v))
                .map(|c| (*c).clone());
            if let Some(c) = exact_clone {
                Some(c)
            } else if candidates.len() == 1 {
                let single = candidates.into_iter().next().cloned();
                let code_at_req = if let Some(c) = single.as_ref() {
                    is_code_in_cs_at_version(&client, &c.system, req_v, &c.code).await
                } else {
                    false
                };
                let req_version_exists = if let Some(c) = single.as_ref() {
                    cs_version_exists(&client, &c.system, req_v).await
                } else {
                    false
                };
                // The value set has the requested version of the system
                // (other codes of it are members) but not this code in it:
                // that version of the code was left out, e.g. excluded.
                let version_covered = single.as_ref().is_some_and(|c| {
                    all_codes
                        .iter()
                        .any(|o| o.system == c.system && o.version.as_deref() == Some(req_v))
                });
                if (code_at_req && !version_covered) || !req_version_exists {
                    single
                } else {
                    None
                }
            } else {
                None
            }
        } else if candidates.len() == 1 {
            candidates.into_iter().next().cloned()
        } else {
            // No version pin and multiple candidates: prefer display match,
            // else the highest-version candidate.
            let display_match: Option<&ExpansionContains> = req.display.as_deref().and_then(|d| {
                candidates
                    .iter()
                    .find(|c| {
                        c.display
                            .as_deref()
                            .map(|cd| cd.eq_ignore_ascii_case(d))
                            .unwrap_or(false)
                    })
                    .copied()
            });
            if let Some(c) = display_match {
                Some(c.clone())
            } else {
                let mut sorted = candidates.clone();
                sorted.sort_by(|a, b| {
                    crate::version_order::compare_versions(
                        b.version.as_deref(),
                        a.version.as_deref(),
                    )
                });
                sorted.into_iter().next().cloned()
            }
        };

        // Effective system: the caller's, else the one inferred from the
        // matched code, so version-mismatch detection also fires for a bare
        // code.
        let effective_system: Option<String> = req
            .system
            .clone()
            .or_else(|| found.as_ref().map(|c| c.system.clone()));

        // Location strings depend on which FHIR input form was used.
        let (version_loc, system_loc) = match req.input_form.as_deref() {
            Some("code") => ("version", "system"),
            Some("codeableConcept") => (
                "CodeableConcept.coding[0].version",
                "CodeableConcept.coding[0].system",
            ),
            _ => ("Coding.version", "Coding.system"),
        };

        // Version mismatch: the caller's version (wildcards included) against
        // the stored versions and the VS include pin; without a caller version,
        // a VS pin naming a version that is not stored.
        let vs_version_for_mismatch = lookup_value_set_version(&client, &self.meta, &url).await;
        let mismatch = if let (Some(req_ver), Some(system)) =
            (req.version.as_deref(), effective_system.as_deref())
        {
            detect_cs_version_mismatch(
                &client,
                system,
                req_ver,
                compose_json_for_version.as_deref(),
                vs_version_for_mismatch.as_deref(),
                version_loc,
                system_loc,
            )
            .await
        } else if let Some(system) = effective_system.as_deref() {
            detect_vs_pin_unknown(
                &client,
                system,
                compose_json_for_version.as_deref(),
                system_loc,
            )
            .await
        } else {
            None
        };
        if let Some((issues, caused_by, echo_version)) = mismatch {
            let display = found.as_ref().and_then(|c| c.display.clone());
            let mut texts: Vec<&str> = issues
                .iter()
                .filter(|i| i.severity == "error")
                .map(|i| i.text.as_str())
                .collect();
            texts.sort_unstable();
            let message = texts.join("; ");
            return Ok(ValidateCodeResponse {
                result: false,
                message: Some(message),
                display,
                system: None,
                cs_version: echo_version,
                inactive: None,
                issues,
                caused_by_unknown_system: caused_by,
                concept_status: None,
                normalized_code: None,
            });
        }

        // When compose.inactive=false the VS excludes inactive concepts.
        // The expansion may have been computed without applying this filter
        // (the cache path doesn't honour it), so apply it here: when the
        // matched concept is inactive in the underlying CS, treat it as
        // not-found. The IG `inactive/validate-inactive-2a` fixture relies
        // on this — code is in CS but inactive, VS pins inactive=false, so
        // validate-code returns result=false plus the STATUS_CODE_WARNING_CODE
        // issue. Mirrors sqlite/value_set.rs:1808-1822.
        let compose_inactive_false = compose_json_for_version
            .as_deref()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
            .and_then(|v| v.get("inactive").and_then(|b| b.as_bool()))
            == Some(false);
        let found = if compose_inactive_false {
            match found {
                Some(c) => {
                    if is_concept_inactive(&client, &self.meta, &c.system, &c.code).await {
                        None
                    } else {
                        Some(c)
                    }
                }
                None => None,
            }
        } else {
            found
        };
        // UCUM is a grammar: a value set taking all of UCUM contains every
        // well-formed unit expression, which no expansion enumerates.
        let found = found.or_else(|| {
            crate::ucum_validate::whole_ucum_member(
                compose_json_for_version.as_deref(),
                effective_system.as_deref(),
                &req.code,
            )
        });

        // An exact caller version shows that version's display, even when
        // the expansion resolved another one (e.g. `1.x` → 1.2.0).
        let found = match (found, req.version.as_deref(), effective_system.as_deref()) {
            (Some(mut concept), Some(ver), Some(sys)) if !ver.contains(".x") && ver != "x" => {
                if let Some(disp) = pg_lookup_cs_display(&client, sys, Some(ver), &req.code).await {
                    concept.display = Some(disp);
                }
                Some(concept)
            }
            (f, _, _) => f,
        };

        let system_for_msg: Option<String> = req
            .system
            .clone()
            .or_else(|| found.as_ref().map(|c| c.system.clone()));
        let abstract_for_msg = req.include_abstract == Some(false)
            && match found.as_ref() {
                Some(c) => is_concept_abstract(&client, &self.meta, &c.system, &c.code).await,
                None => false,
            };
        let inactive_for_msg = match found.as_ref() {
            Some(c) => is_concept_inactive(&client, &self.meta, &c.system, &c.code).await,
            None => false,
        };
        let inactive_in_cs = if found.is_none() {
            match req.system.as_deref() {
                Some(s) => is_concept_inactive(&client, &self.meta, s, &req.code).await,
                None => false,
            }
        } else {
            false
        };
        // A code system that is not case sensitive holds the code in another
        // case: the code is known, just not in this value set.
        let mut ci_code: Option<String> = None;
        let code_unknown_in_cs_anywhere = if found.is_none() {
            match req.system.as_deref() {
                Some(s) => {
                    let unknown = !is_code_in_cs(&client, s, &req.code).await;
                    if unknown {
                        ci_code = code_in_cs_any_case(&client, &self.meta, s, &req.code).await;
                    }
                    unknown && ci_code.is_none()
                }
                None => false,
            }
        } else {
            false
        };
        let code_unknown_in_cs_at_version = if found.is_none() {
            match (req.system.as_deref(), req.version.as_deref()) {
                (Some(s), Some(v)) if !v.contains(".x") && v != "x" => {
                    !is_code_in_cs_at_version(&client, s, v, &req.code).await
                }
                _ => false,
            }
        } else {
            false
        };
        let code_unknown_at_version_only =
            !code_unknown_in_cs_anywhere && code_unknown_in_cs_at_version;
        let code_unknown_in_cs = code_unknown_in_cs_anywhere || code_unknown_in_cs_at_version;

        // cs_version for the response and messages, SQLite's rules (only when
        // the caller named the system): (1) the caller's exact version,
        // (2) the matched concept's version, (3) the VS include pin when it is
        // the only one for this system, (4) the latest stored version.
        let cs_version: Option<String> = match req.system.as_deref() {
            Some(s) => {
                let from_req = req
                    .version
                    .as_deref()
                    .filter(|v| !v.contains(".x") && *v != "x")
                    .map(str::to_string);
                let from_found = found.as_ref().and_then(|c| c.version.clone());
                let pins = compose_json_for_version
                    .as_deref()
                    .and_then(|cj| vs_all_pinned_include_versions(cj, s));
                let from_compose = match pins.as_deref() {
                    Some([Some(v)]) if !v.contains(".x") && v.as_str() != "x" => Some(v.clone()),
                    _ => None,
                };
                match from_req.or(from_found).or(from_compose) {
                    Some(v) => Some(v),
                    None => cs_version_for_msg(&client, &self.meta, s).await,
                }
            }
            None => None,
        };
        let vs_version_owned = lookup_value_set_version(&client, &self.meta, &url).await;
        let cs_content: Option<String> = match system_for_msg.as_deref() {
            Some(s) => cs_content_for_url(&client, &self.meta, s).await,
            None => None,
        };
        // Display echoed for a code that is in the CodeSystem but not in the
        // ValueSet, when the caller sent none: the CodeSystem's display at the
        // resolved version (never put into the not-in-vs message text).
        let cs_display_lookup: Option<String> = if req.display.is_some() || code_unknown_in_cs {
            None
        } else if let Some(sys) = system_for_msg.as_deref() {
            // A versionless CodeSystem has no cs_version: take the winning row.
            let echo_code = ci_code.as_deref().unwrap_or(&req.code);
            pg_lookup_cs_display(&client, sys, cs_version.as_deref(), echo_code).await
        } else {
            None
        };

        let matched_code: Option<String> = found.as_ref().map(|c| c.code.clone());
        let mut response = finish_validate_code_response(
            found,
            &req.code,
            &url,
            req.display.as_deref(),
            system_for_msg.as_deref(),
            abstract_for_msg,
            inactive_for_msg,
            vs_version_owned.as_deref(),
            inactive_in_cs,
            compose_inactive_false,
            code_unknown_in_cs,
            code_unknown_at_version_only,
            cs_version.as_deref(),
            req.version.as_deref(),
            req.lenient_display_validation.unwrap_or(false),
            cs_content.as_deref(),
            cs_display_lookup.as_deref(),
            normalized_code.as_deref(),
        )?;
        // Membership via enumeration without stored CS content → warning
        // (SQLite twin, fork issue T8).
        if let (true, Some(sys), Some(code)) = (
            response.result,
            system_for_msg.as_deref(),
            matched_code.as_deref(),
        ) && !is_code_in_cs(&client, sys, code).await
        {
            crate::backends::push_unverified_code_system_warning(&mut response, sys, &url);
        }
        Ok(response)
    }
}

// ── Private helpers ────────────────────────────────────────────────────────────

/// Look up a ValueSet by canonical URL with an optional version pin.
///
/// Mirrors `sqlite::value_set::resolve_value_set_versioned`: when `version`
/// is `Some`, only the matching `(url, version)` row is returned (or
/// NotFound). When `version` is `None`, the highest-versioned row sharing
/// the URL wins.
async fn resolve_value_set_versioned(
    client: &super::PgClient,
    url: &str,
    version: Option<&str>,
    date: Option<&str>,
) -> Result<(String, Option<String>), HtsError> {
    let sql = format!(
        "SELECT id, compose_json, version FROM value_sets \
         WHERE url = $1 \
           AND ($2::text IS NULL OR (resource_json->>'date') <= $2) \
         ORDER BY {}",
        crate::backends::vs_precedence_order_by("value_sets")
    );
    let rows = client
        .cq(&sql, &[&url, &date])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    if rows.is_empty() {
        let qualified = match version {
            Some(v) => format!("{url}|{v}"),
            None => url.to_string(),
        };
        return Err(HtsError::NotFound(format!(
            "A definition for the value Set \'{qualified}\' could not be found"
        )));
    }

    let row = match version {
        Some(v) => rows
            .into_iter()
            .find(|r| r.get::<_, Option<String>>(2).as_deref() == Some(v))
            .ok_or_else(|| {
                HtsError::NotFound(format!(
                    "A definition for the value Set \'{url}|{v}\' could not be found"
                ))
            })?,
        None => rows.into_iter().next().expect("non-empty"),
    };

    Ok((row.get(0), row.get(1)))
}

/// Fetch all cached expansion entries for `vs_id`.
async fn fetch_cache(
    client: &super::PgClient,
    vs_id: &str,
) -> Result<Vec<ExpansionContains>, HtsError> {
    let rows = client
        .cq(
            "SELECT system_url, code, display, version
             FROM value_set_expansions
             WHERE value_set_id = $1
             ORDER BY system_url, code",
            &[&vs_id],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|row| ExpansionContains {
            system: row.get(0),
            version: row.get(3),
            code: row.get(1),
            display: row.get(2),
            is_abstract: None,

            inactive: None,

            designations: vec![],

            properties: vec![],
            extensions: vec![],
            contains: vec![],
        })
        .collect())
}

/// The cached expansion entries of `vs_id` that `$validate-code` may match
/// `code` with, without reading the whole expansion (a value set over SNOMED CT
/// caches 100,000+ rows): the exact code, else, in a code system that declares
/// `caseSensitive: false`, the same code in another case.
///
/// `None` when nothing is cached for `vs_id`; `Some(vec![])` when the
/// expansion is cached and does not hold the code.
async fn fetch_cache_for_code(
    client: &super::PgClient,
    meta: &super::PgMeta,
    vs_id: &str,
    system: Option<&str>,
    code: &str,
) -> Result<Option<Vec<ExpansionContains>>, HtsError> {
    let storage = |e: tokio_postgres::Error| HtsError::StorageError(error_chain(&e));
    let entry = |row: tokio_postgres::Row| ExpansionContains {
        system: row.get(0),
        code: row.get(1),
        display: row.get(2),
        version: row.get(3),
        ..Default::default()
    };
    // Steps through the primary key from one system to the next, so it reads
    // one row per system however large the expansion is.
    let systems: Vec<String> = client
        .cq(
            "WITH RECURSIVE s(system_url) AS (
                 (SELECT system_url FROM value_set_expansions WHERE value_set_id = $1
                  ORDER BY system_url LIMIT 1)
                 UNION ALL
                 SELECT (SELECT e.system_url FROM value_set_expansions e
                         WHERE e.value_set_id = $1 AND e.system_url > s.system_url
                         ORDER BY e.system_url LIMIT 1)
                 FROM s WHERE s.system_url IS NOT NULL
             )
             SELECT system_url FROM s WHERE system_url IS NOT NULL",
            &[&vs_id],
        )
        .await
        .map_err(storage)?
        .into_iter()
        .map(|row| row.get(0))
        .collect();
    if systems.is_empty() {
        return Ok(None);
    }
    let systems: Vec<String> = systems
        .into_iter()
        .filter(|s| system.is_none_or(|wanted| wanted == s))
        .collect();
    let mut hits: Vec<ExpansionContains> = client
        .cq(
            "SELECT system_url, code, display, version
             FROM value_set_expansions
             WHERE value_set_id = $1 AND system_url = ANY($2) AND code = $3
             ORDER BY system_url",
            &[&vs_id, &systems, &code],
        )
        .await
        .map_err(storage)?
        .into_iter()
        .map(entry)
        .collect();
    if hits.is_empty() && code.bytes().any(|b| b.is_ascii_alphabetic()) {
        for s in &systems {
            if !cs_is_case_insensitive(client, meta, s).await {
                continue;
            }
            let rows = client
                .cq(
                    "SELECT system_url, code, display, version
                     FROM value_set_expansions
                     WHERE value_set_id = $1 AND system_url = $2 AND lower(code) = lower($3)
                     ORDER BY code",
                    &[&vs_id, s, &code],
                )
                .await
                .map_err(storage)?;
            hits.extend(rows.into_iter().map(entry));
        }
    }
    Ok(Some(hits))
}

/// Returns true when every `compose.include[]` is a curated explicit
/// `concept[]` enumeration (no `filter[]`, no `valueSet[]` ref). The IG
/// `parameters/parameters-expand-enum-*` fixtures expect this shape to
/// stay flat in the response even when `excludeNested=false` (or
/// `hierarchical=true`) is requested — re-imposing the underlying CS
/// hierarchy on a hand-curated list contradicts the curator's intent.
///
/// Mirrors the detection at sqlite/value_set.rs:520-539.
fn compose_is_enumerated_value(compose: &serde_json::Value) -> bool {
    match compose.get("include").and_then(|v| v.as_array()) {
        Some(includes) if !includes.is_empty() => includes.iter().all(|inc| {
            let has_concept = inc
                .get("concept")
                .and_then(|c| c.as_array())
                .is_some_and(|a| !a.is_empty());
            let no_filter = inc
                .get("filter")
                .and_then(|f| f.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            let no_vs_ref = inc
                .get("valueSet")
                .and_then(|v| v.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            has_concept && no_filter && no_vs_ref
        }),
        _ => false,
    }
}

/// Same as [`compose_is_enumerated_value`] but accepts the compose as a
/// serialised JSON string (the URL-path branch carries it in that form).
fn compose_is_enumerated_json(compose_json: Option<&str>) -> bool {
    let Some(s) = compose_json else { return false };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(s) else {
        return false;
    };
    compose_is_enumerated_value(&v)
}

/// Returns true when `compose_json` describes the "overload" pattern: at
/// least one `system` URL appearing in `include[]` (or `exclude[]`) at
/// multiple distinct `version` values. Used to bypass the
/// `value_set_expansions` cache for those ValueSets — its PRIMARY KEY does
/// not include `version`, so caching would silently dedupe `(system, code)`
/// pairs that legitimately differ across versions.
///
/// Mirrors `sqlite/value_set.rs:compose_has_multi_version_pins`.
fn compose_has_multi_version_pins(compose_json: Option<&str>) -> bool {
    let cj = match compose_json {
        Some(s) => s,
        None => return false,
    };
    let compose: serde_json::Value = match serde_json::from_str(cj) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let mut by_system: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    for key in ["include", "exclude"] {
        if let Some(arr) = compose.get(key).and_then(|v| v.as_array()) {
            for inc in arr {
                let sys = match inc.get("system").and_then(|v| v.as_str()) {
                    Some(s) => s.to_string(),
                    None => continue,
                };
                let ver = inc
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or_default();
                by_system.entry(sys).or_default().insert(ver);
            }
        }
    }
    by_system.values().any(|s| s.len() > 1)
}

/// Compute an expansion from the raw `compose_json`. Entry point used by
/// `expand` and `validate_code` callers — sets up the recursion context
/// (depth 0, empty `visited` set).
async fn compute_expansion(
    client: &super::PgClient,
    meta: &super::PgMeta,
    compose_json: Option<&str>,
    force_system_versions: &HashMap<String, String>,
    system_version_defaults: &HashMap<String, String>,
    default_value_set_versions: &HashMap<String, String>,
) -> Result<Vec<ExpansionContains>, HtsError> {
    // Stored ValueSets: like SQLite, expansion warnings are not reported.
    let ctx = PgExpandCtx::new(
        meta,
        force_system_versions,
        system_version_defaults,
        default_value_set_versions,
        &[],
        &[],
    );
    let mut warnings = Vec::new();
    compute_expansion_inner(client, compose_json, &ctx, 0, &mut warnings).await
}

/// Expansion of an inline ValueSet body: `#fragment` references resolve to
/// its `contained[]`, canonical ones to `tx-resource` ValueSets before the
/// database, and the warnings (unknown systems, unresolved references,
/// cycles, depth limit) are returned for `expansion.parameter`. SQLite's
/// `InlineResolutionContext` path.
#[allow(clippy::too_many_arguments)]
async fn compute_expansion_inline(
    client: &super::PgClient,
    meta: &super::PgMeta,
    compose_json: Option<&str>,
    force_system_versions: &HashMap<String, String>,
    system_version_defaults: &HashMap<String, String>,
    default_value_set_versions: &HashMap<String, String>,
    contained: &[serde_json::Value],
    tx_resources: &[serde_json::Value],
) -> Result<(Vec<ExpansionContains>, Vec<String>), HtsError> {
    let ctx = PgExpandCtx::new(
        meta,
        force_system_versions,
        system_version_defaults,
        default_value_set_versions,
        contained,
        tx_resources,
    );
    let mut warnings = Vec::new();
    let codes = compute_expansion_inner(client, compose_json, &ctx, 0, &mut warnings).await?;
    Ok((codes, warnings))
}

/// Resolution context threaded through nested `valueSet[]` references — the
/// PostgreSQL twin of SQLite's `InlineResolutionContext`. Cloned for each
/// nested reference, so `visited` and `exclude_chain` follow the path.
#[derive(Clone)]
struct PgExpandCtx<'a> {
    meta: &'a super::PgMeta,
    force_system_versions: &'a HashMap<String, String>,
    system_version_defaults: &'a HashMap<String, String>,
    default_value_set_versions: &'a HashMap<String, String>,
    contained: &'a [serde_json::Value],
    tx_resources: Vec<&'a serde_json::Value>,
    visited: std::collections::BTreeSet<String>,
    /// `Some((origin, chain))` while resolving an `exclude.valueSet[]`
    /// reference: a cycle found there is a hard error naming the path.
    exclude_chain: Option<(String, Vec<String>)>,
    /// The `valueSet[]` references followed to get here, in order: the
    /// pathway a circularity is reported with.
    include_path: Vec<String>,
}

impl<'a> PgExpandCtx<'a> {
    fn new(
        meta: &'a super::PgMeta,
        force_system_versions: &'a HashMap<String, String>,
        system_version_defaults: &'a HashMap<String, String>,
        default_value_set_versions: &'a HashMap<String, String>,
        contained: &'a [serde_json::Value],
        tx_resources: &'a [serde_json::Value],
    ) -> Self {
        PgExpandCtx {
            meta,
            force_system_versions,
            system_version_defaults,
            default_value_set_versions,
            contained,
            tx_resources: tx_resources
                .iter()
                .filter(|r| r.get("resourceType").and_then(|v| v.as_str()) == Some("ValueSet"))
                .collect(),
            visited: std::collections::BTreeSet::new(),
            exclude_chain: None,
            include_path: Vec::new(),
        }
    }

    /// The compose of a reference found in the request itself: `#id` in the
    /// inline `contained[]`, a canonical among the `tx-resource` ValueSets
    /// (an exact `(url, version)` match when the reference or a
    /// `default-valueset-version` pins one, else the highest version).
    fn lookup_compose(&self, ref_str: &str) -> Option<String> {
        if let Some(id) = ref_str.strip_prefix('#') {
            return self.contained.iter().find_map(|r| {
                (r.get("id").and_then(|v| v.as_str()) == Some(id)
                    && r.get("resourceType").and_then(|v| v.as_str()) == Some("ValueSet"))
                .then(|| r.get("compose").map(|c| c.to_string()))
                .flatten()
            });
        }
        let (bare, pinned) = match ref_str.split_once('|') {
            Some((u, v)) => (u, Some(v)),
            None => (ref_str, None),
        };
        let want = pinned.or_else(|| {
            self.default_value_set_versions
                .get(bare)
                .map(String::as_str)
        });
        if let Some(want) = want {
            return self.tx_resources.iter().find_map(|r| {
                (r.get("url").and_then(|v| v.as_str()) == Some(bare)
                    && r.get("version").and_then(|v| v.as_str()) == Some(want))
                .then(|| r.get("compose").map(|c| c.to_string()))
                .flatten()
            });
        }
        let mut best: Option<&serde_json::Value> = None;
        for r in self.tx_resources.iter().copied() {
            if r.get("url").and_then(|v| v.as_str()) != Some(bare) {
                continue;
            }
            best = Some(match (best, r.get("version").and_then(|v| v.as_str())) {
                (None, _) => r,
                (Some(prev), Some(this_v)) => {
                    let prev_v = prev.get("version").and_then(|v| v.as_str()).unwrap_or("");
                    if this_v > prev_v { r } else { prev }
                }
                (Some(prev), None) => prev,
            });
        }
        best.and_then(|r| r.get("compose").map(|c| c.to_string()))
    }
}

/// Recursive worker for `compute_expansion`. `depth` and the context thread
/// through `compose.include[].valueSet[]` references; depth >= 4 warns and
/// skips the nested reference. Mirrors SQLite's
/// `compute_expansion_depth_inner` / `expand_includes_per_clause`.
fn compute_expansion_inner<'a>(
    client: &'a super::PgClient,
    compose_json: Option<&'a str>,
    ctx: &'a PgExpandCtx<'a>,
    depth: u8,
    warnings: &'a mut Vec<String>,
) -> futures::future::BoxFuture<'a, Result<Vec<ExpansionContains>, HtsError>> {
    Box::pin(compute_expansion_inner_body(
        client,
        compose_json,
        ctx,
        depth,
        warnings,
    ))
}

async fn compute_expansion_inner_body(
    client: &super::PgClient,
    compose_json: Option<&str>,
    ctx: &PgExpandCtx<'_>,
    depth: u8,
    warnings: &mut Vec<String>,
) -> Result<Vec<ExpansionContains>, HtsError> {
    let force_system_versions = ctx.force_system_versions;
    let system_version_defaults = ctx.system_version_defaults;
    let Some(raw) = compose_json else {
        return Ok(vec![]);
    };

    let compose: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| HtsError::Internal(format!("Failed to parse compose_json: {e}")))?;
    // The hierarchy-term budget of one compose, as on SQLite (upstream #3300).
    crate::ecl::check_compose_focus_budget(&compose)?;
    crate::stored_expansion::refuse_incomplete(&compose)?;

    let empty_arr = vec![];
    let includes = compose["include"].as_array().unwrap_or(&empty_arr);
    let mut included: Vec<ExpansionContains> = Vec::new();

    for inc in includes {
        let vs_refs_present = inc["valueSet"].as_array().is_some_and(|a| !a.is_empty());
        let has_local_system = inc["system"].as_str().is_some_and(|s| !s.is_empty());

        // ── compose.include[].valueSet[] handling (FHIR R5 §4.9.5) ─────────
        // Each entry is an additional condition on the include: a concept
        // matches only if it appears in EVERY referenced ValueSet. When the
        // include also has system / concept / filter, those local conditions
        // are intersected with the ref expansions. When the include has only
        // valueSet[] entries, the result is the intersection of the refs.
        if vs_refs_present {
            if depth >= 4 {
                warnings.push(
                    "Max ValueSet include depth (4) reached; skipping nested valueSet references"
                        .to_owned(),
                );
                continue;
            }

            let vs_refs = inc["valueSet"].as_array().unwrap();
            // Preserve the FIRST referenced VS's emission order (mirrors
            // sqlite/value_set.rs:3252-3262 — pagination determinism for
            // exclude/exclude-gender2 etc.).
            let mut ref_sets: Vec<HashSet<(String, String)>> = Vec::new();
            let mut display_index: HashMap<(String, String), Option<String>> = HashMap::new();
            let mut version_index: HashMap<(String, String), Option<String>> = HashMap::new();
            let mut first_ref_order: Vec<(String, String)> = Vec::new();
            let mut first_ref_seen: HashSet<(String, String)> = HashSet::new();

            for (idx, vs_ref) in vs_refs.iter().enumerate() {
                let ref_url = match vs_ref.as_str() {
                    Some(u) => u,
                    None => continue,
                };
                let codes = pg_expand_vs_reference(client, ref_url, depth, ctx, warnings).await?;
                let mut set: HashSet<(String, String)> = HashSet::new();
                for c in codes {
                    let key = (c.system.clone(), c.code.clone());
                    display_index
                        .entry(key.clone())
                        .or_insert_with(|| c.display.clone());
                    version_index
                        .entry(key.clone())
                        .or_insert_with(|| c.version.clone());
                    if idx == 0 && first_ref_seen.insert(key.clone()) {
                        first_ref_order.push(key.clone());
                    }
                    set.insert(key);
                }
                ref_sets.push(set);
            }

            let mut intersected: HashSet<(String, String)> = match ref_sets.first() {
                Some(first) => first.clone(),
                None => HashSet::new(),
            };
            for set in ref_sets.iter().skip(1) {
                intersected.retain(|k| set.contains(k));
            }

            // Build the local "base set" (system + concept + filter) and
            // intersect with the ref intersection. When the include has no
            // local system the result is just the ref intersection.
            let final_set: HashSet<(String, String)> = if has_local_system {
                let mut single_inc = inc.clone();
                if let Some(obj) = single_inc.as_object_mut() {
                    obj.remove("valueSet");
                }
                // The local part is expanded at this include's own depth, as
                // SQLite's `expand_single_include_local` does.
                let single_compose = serde_json::json!({ "include": [single_inc] });
                let single_compose = single_compose.to_string();
                let base_codes =
                    compute_expansion_inner(client, Some(&single_compose), ctx, depth, warnings)
                        .await?;
                let mut bs: HashSet<(String, String)> = HashSet::new();
                for c in &base_codes {
                    let key = (c.system.clone(), c.code.clone());
                    bs.insert(key.clone());
                    display_index
                        .entry(key.clone())
                        .or_insert_with(|| c.display.clone());
                    version_index
                        .entry(key.clone())
                        .or_insert_with(|| c.version.clone());
                }
                intersected.intersection(&bs).cloned().collect()
            } else {
                intersected
            };

            // Emit in the first ref's order; survivors not in first_ref_order
            // (shouldn't happen — they must have been in ref_sets[0]) are
            // skipped silently.
            for key in &first_ref_order {
                if !final_set.contains(key) {
                    continue;
                }
                let (system, code) = key.clone();
                let display = display_index.get(key).cloned().unwrap_or(None);
                included.push(ExpansionContains {
                    system,
                    version: None,
                    code,
                    display,
                    is_abstract: None,
                    inactive: None,
                    designations: vec![],
                    properties: vec![],
                    extensions: vec![],
                    contains: vec![],
                });
            }

            continue;
        }

        let system_url = match inc["system"].as_str() {
            Some(s) if !s.is_empty() => s,
            _ => continue,
        };
        // Override order (mirrors `operations/expand.rs` + SQLite):
        //   force_system_versions[url] > include.version > system_version_defaults[url]
        // `force-system-version` overrides even an explicit include pin;
        // `system-version` only applies when the include omits version.
        let forced = force_system_versions.get(system_url).map(String::as_str);
        let raw_inc_version = inc["version"].as_str();
        let defaulted = system_version_defaults.get(system_url).map(String::as_str);
        let inc_version = forced.or(raw_inc_version).or(defaulted);

        let system_id = match resolve_compose_system_id(client, system_url, inc_version).await? {
            Some(id) => id,
            None => {
                // Distinguish two flavours of "not resolved":
                //   (a) the system URL itself isn't present in any
                //       CodeSystem row → silent warning + empty contribution
                //       (preserves the IG `*-not-found` fixtures).
                //   (b) the system exists, but the include's pinned version
                //       didn't match any stored CS version → bubble up as
                //       UNKNOWN_CODESYSTEM_VERSION_EXP per IG
                //       `version/vs-expand-v-wb` family. The operations
                //       layer (operations/expand.rs:UNKNOWN_CS_VERSION_EXP_PREFIX)
                //       recognises this sentinel and renders the proper 4xx
                //       OperationOutcome.
                //
                // Mirrors sqlite/value_set.rs:3392-3429.
                if let Some(inc_ver) = inc_version {
                    let any_row: bool = client
                        .cq_one(
                            "SELECT EXISTS(SELECT 1 FROM code_systems WHERE url = $1)",
                            &[&system_url],
                        )
                        .await
                        .map(|r| r.get::<_, bool>(0))
                        .unwrap_or(false);
                    if any_row {
                        let all_versions = cs_all_stored_versions(client, system_url).await;
                        let valid_str = format_valid_versions_msg(&all_versions);
                        let text = format!(
                            "A definition for CodeSystem '{system_url}' version '{inc_ver}' \
                             could not be found, so the value set cannot be expanded. \
                             Valid versions: {valid_str}"
                        );
                        return Err(HtsError::NotFound(format!(
                            "__UNKNOWN_CS_VERSION_EXP__:{text}"
                        )));
                    }
                }
                // Enumerated include for an unknown system: return the listed
                // codes as-is (see the SQLite twin, fork issue T8).
                if let Some(explicit) = inc["concept"].as_array().filter(|a| !a.is_empty()) {
                    warnings.push(format!(
                        "CodeSystem {system_url} was not found; its {} enumerated codes are \
                         included as listed in the ValueSet",
                        explicit.len()
                    ));
                    included.extend(crate::backends::enumerated_from_compose(
                        system_url,
                        inc_version,
                        explicit,
                        &HashSet::new(),
                    ));
                    continue;
                }
                warnings.push(format!(
                    "CodeSystem {system_url} was not found and has been excluded from the expansion"
                ));
                continue;
            }
        };

        // Look up the resolved CS row's actual version, so each
        // ExpansionContains can carry it. The compose-pin (`inc_version`)
        // may be a wildcard pattern like "1.x" that resolved to the
        // concrete `1.0.0` — we want the concrete value to land on items
        // and feed `used-codesystem` deduplication in `operations/expand.rs`.
        // Mirrors the SQLite `cs_version.clone()` writes in
        // `sqlite/value_set.rs:compute_expansion_with_versions`.
        let cs_version: Option<String> = client
            .cq_opt(
                "SELECT version FROM code_systems WHERE id = $1",
                &[&system_id],
            )
            .await
            .ok()
            .flatten()
            .and_then(|r| r.get::<_, Option<String>>(0));

        let respelled =
            respell_case_insensitive(client, ctx.meta, system_url, &system_id, inc).await?;
        let inc = respelled.as_ref().unwrap_or(inc);

        // ── Filter-only include fast path ───────────────────────────────
        // When the include carries `filter[]` but no explicit `concept[]`,
        // the filter evaluation IS the candidate set. The Phase A branch
        // below would otherwise `SELECT code, display FROM concepts WHERE
        // system_id = $1` — for SNOMED that materialises ~350k
        // `ExpansionContains` structs only for Phase B to discard almost
        // all of them. That full enumeration was the dominant cost of cold
        // EX02/EX05 expansions. Mirrors sqlite/value_set.rs:3433, which
        // evaluates `apply_compose_filters` before falling back to a
        // whole-system scan.
        if inc["concept"].as_array().is_none()
            && inc["filter"].as_array().is_some_and(|a| !a.is_empty())
        {
            if let Some(mut filtered) =
                apply_compose_filters_pg(client, ctx.meta, system_url, &system_id, inc).await?
            {
                for item in &mut filtered {
                    item.version = cs_version.clone();
                }
                included.extend(filtered);
            }
            continue;
        }

        // Phase A: collect the candidate concepts dictated by `concept[]` or
        // by enumerating the whole CodeSystem.
        let mut candidates: Vec<ExpansionContains> =
            if let Some(explicit_codes) = inc["concept"].as_array() {
                // One batched join in compose order (SQLite's `json_each`
                // join) instead of a query per listed code. Codes the
                // CodeSystem does not define drop out (IG
                // `simple-expand-enum-bad`).
                let listed: Vec<&str> = explicit_codes
                    .iter()
                    .filter_map(|e| e["code"].as_str())
                    .collect();
                let rows = client
                    .cq(
                        "SELECT c.code, c.display
                           FROM UNNEST($2::text[]) WITH ORDINALITY AS l(code, ord)
                           JOIN concepts c ON c.system_id = $1::text AND c.code = l.code
                          ORDER BY l.ord",
                        &[&system_id, &listed],
                    )
                    .await
                    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
                let mut out = Vec::with_capacity(rows.len());
                let mut seen_codes: HashSet<String> = HashSet::new();
                for row in rows {
                    let code: String = row.get(0);
                    let display: Option<String> = row.get(1);
                    seen_codes.insert(code.clone());
                    out.push(ExpansionContains {
                        system: system_url.to_owned(),
                        version: cs_version.clone(),
                        code,
                        display,
                        is_abstract: None,
                        inactive: None,
                        designations: vec![],
                        properties: vec![],
                        extensions: vec![],
                        contains: vec![],
                    });
                }
                // CS row without concept content (`not-present` stub): keep the
                // enumerated codes the lookup dropped (SQLite twin, T8).
                if seen_codes.len() < explicit_codes.len() {
                    let has_concepts: bool = client
                        .cq_one(
                            "SELECT EXISTS(SELECT 1 FROM concepts WHERE system_id = $1)",
                            &[&system_id],
                        )
                        .await
                        .map(|r| r.get::<_, bool>(0))
                        .unwrap_or(false);
                    let stored_expansion = crate::backends::include_is_stored_expansion(inc);
                    if !has_concepts || stored_expansion {
                        let extra = crate::backends::enumerated_from_compose(
                            system_url,
                            cs_version.as_deref(),
                            explicit_codes,
                            &seen_codes,
                        );
                        if !extra.is_empty() {
                            warnings.push(format!(
                                "CodeSystem {system_url} has no concept content loaded; {} \
                                 enumerated codes are included as listed in the ValueSet",
                                extra.len()
                            ));
                        }
                        for c in extra {
                            seen_codes.insert(c.code.clone());
                            out.push(c);
                        }
                    }
                }
                // UCUM is a grammar: enumerated units the stored atoms table
                // lacks (`mm[Hg]`, `kg`) are still members when well-formed.
                if seen_codes.len() < explicit_codes.len() {
                    let extra = crate::backends::ucum_grammar_from_compose(
                        system_url,
                        cs_version.as_deref(),
                        explicit_codes,
                        &seen_codes,
                    );
                    if !extra.is_empty() {
                        for c in extra {
                            seen_codes.insert(c.code.clone());
                            out.push(c);
                        }
                        crate::backends::sort_by_compose_order(&mut out, explicit_codes);
                    }
                }
                out
            } else {
                // ORDER BY id preserves CodeSystem-defined insertion order
                // (concepts.id is BIGSERIAL → monotonic), which is what FHIR
                // expansion semantics require and what the IG
                // `exclude/exclude-gender2` fixture pins (`male` first, not
                // `female`). Concepts are inserted in the order they appear
                // in the source CodeSystem.concept[] array, so the
                // autoincrement column doubles as a stable definition-order
                // column. Mirrors sqlite/value_set.rs:3547-3556.
                let code_rows = client
                    .cq(
                        "SELECT code, display FROM concepts WHERE system_id = $1 ORDER BY id",
                        &[&system_id],
                    )
                    .await
                    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
                code_rows
                    .into_iter()
                    .map(|row| ExpansionContains {
                        system: system_url.to_owned(),
                        version: cs_version.clone(),
                        code: row.get(0),
                        display: row.get(1),
                        is_abstract: None,
                        inactive: None,
                        designations: vec![],
                        properties: vec![],
                        extensions: vec![],
                        contains: vec![],
                    })
                    .collect()
            };

        // Phase B: narrow by `compose.include[].filter[]` (ANDed). Filters
        // operate on the underlying CodeSystem; we intersect each filter's
        // matching code set against `candidates`.
        if let Some(filtered) =
            apply_compose_filters_pg(client, ctx.meta, system_url, &system_id, inc).await?
        {
            let keep: HashSet<String> = filtered.into_iter().map(|c| c.code).collect();
            candidates.retain(|c| keep.contains(&c.code));
        }

        included.extend(candidates);
    }

    if includes.len() > 1 {
        crate::backends::known_props::dedupe_contains(&mut included);
    }

    // Apply excludes — both explicit `concept[]` entries AND `filter[]`
    // entries (filters appear on exclude blocks too; same semantics).
    //
    // Version-aware exclude: per the IG `overload-expand-exclude*` fixtures,
    // an `exclude.concept[]` listing with a `version` pin removes only the
    // pinned version's copies of that code (mirrors sqlite/value_set.rs:3712-3735).
    // The version-blind `denied` covers exc.concept[] without a pin and
    // exc.filter[] without versionsMatch=false. The
    // `denied_whole_system_versioned` set holds filter-based excludes with
    // version pins; their effect is whole-system version-aware ONLY when
    // the VS sets `versionsMatch=false` (otherwise collapsed into `denied`).
    //
    // versionsMatch=false detection mirrors sqlite/value_set.rs:3140-3169 —
    // looks for a `valueset-expansion-parameter` extension on `compose` whose
    // inner `name=versionsMatch, value=false`.
    let versions_match_false = compose
        .get("extension")
        .and_then(|e| e.as_array())
        .map(|exts| {
            exts.iter().any(|ext| {
                let url_match = ext.get("url").and_then(|u| u.as_str())
                    == Some("http://hl7.org/fhir/StructureDefinition/valueset-expansion-parameter");
                if !url_match {
                    return false;
                }
                let inner = ext.get("extension").and_then(|e| e.as_array());
                let mut name: Option<&str> = None;
                let mut value: Option<&str> = None;
                if let Some(arr) = inner {
                    for sub in arr {
                        match sub.get("url").and_then(|u| u.as_str()) {
                            Some("name") => {
                                name = sub.get("valueCode").and_then(|v| v.as_str());
                            }
                            Some("value") => {
                                value = sub.get("valueString").and_then(|v| v.as_str());
                            }
                            _ => {}
                        }
                    }
                }
                name == Some("versionsMatch") && value == Some("false")
            })
        })
        .unwrap_or(false);

    let excludes = compose["exclude"].as_array().unwrap_or(&empty_arr);
    let mut denied: HashSet<(String, String)> = HashSet::new();
    let mut denied_versioned: HashSet<(String, String, String)> = HashSet::new();
    let mut denied_whole_system_versioned: HashSet<(String, String, String)> = HashSet::new();

    for exc in excludes {
        let exc_vs_refs_present = exc["valueSet"].as_array().is_some_and(|a| !a.is_empty());

        // exclude.valueSet[] handling — mirror sqlite/value_set.rs:3631-3697.
        // Each ref's expansion contributes (system, code) pairs to the denied
        // set. Multiple refs are intersected. When the exclude also has a
        // local system condition, the ref intersection is further narrowed
        // by the local set.
        if exc_vs_refs_present {
            if depth >= 4 {
                warnings.push(
                    "Max ValueSet exclude depth (4) reached; skipping nested valueSet references"
                        .to_owned(),
                );
                continue;
            }
            let mut ref_sets: Vec<HashSet<(String, String)>> = Vec::new();
            for vs_ref in exc["valueSet"].as_array().unwrap() {
                let ref_url = match vs_ref.as_str() {
                    Some(u) => u,
                    None => continue,
                };
                // Start the exclude chain, so a cycle found while resolving
                // this exclusion is a hard error naming the path.
                let mut excl_ctx = ctx.clone();
                if excl_ctx.exclude_chain.is_none() {
                    excl_ctx.exclude_chain = Some((ref_url.to_owned(), Vec::new()));
                }
                let resolved =
                    pg_expand_vs_reference(client, ref_url, depth, &excl_ctx, warnings).await?;
                let mut set = HashSet::new();
                for c in resolved {
                    set.insert((c.system, c.code));
                }
                ref_sets.push(set);
            }
            let mut intersected: HashSet<(String, String)> = match ref_sets.first() {
                Some(first) => first.clone(),
                None => HashSet::new(),
            };
            for set in ref_sets.iter().skip(1) {
                intersected.retain(|k| set.contains(k));
            }

            let has_exc_local_system = exc["system"].as_str().is_some_and(|s| !s.is_empty());
            if has_exc_local_system {
                let mut single_exc = exc.clone();
                if let Some(obj) = single_exc.as_object_mut() {
                    obj.remove("valueSet");
                }
                // Reuse the include path with a synthesized single-include
                // compose to materialise the local exclude condition's
                // codes — same shape as the SQLite expand_single_include_local
                // helper.
                let single_compose = serde_json::json!({ "include": [single_exc] });
                let single_compose = single_compose.to_string();
                let local =
                    compute_expansion_inner(client, Some(&single_compose), ctx, depth, warnings)
                        .await?;
                let local_set: HashSet<(String, String)> =
                    local.into_iter().map(|c| (c.system, c.code)).collect();
                intersected.retain(|k| local_set.contains(k));
            }

            for k in intersected {
                denied.insert(k);
            }
            continue;
        }

        let exc_system = exc["system"].as_str().unwrap_or("").to_owned();
        let exc_version_pin: Option<String> = exc["version"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let respelled = if exc["concept"].as_array().is_some_and(|a| !a.is_empty()) {
            match resolve_compose_system_id(client, &exc_system, exc_version_pin.as_deref()).await?
            {
                Some(id) => {
                    respell_case_insensitive(client, ctx.meta, &exc_system, &id, exc).await?
                }
                None => None,
            }
        } else {
            None
        };
        let exc = respelled.as_ref().unwrap_or(exc);
        if let Some(codes) = exc["concept"].as_array() {
            for entry in codes {
                if let Some(code) = entry["code"].as_str() {
                    match &exc_version_pin {
                        Some(v) => {
                            denied_versioned.insert((
                                exc_system.clone(),
                                v.clone(),
                                code.to_owned(),
                            ));
                        }
                        None => {
                            denied.insert((exc_system.clone(), code.to_owned()));
                        }
                    }
                }
            }
        }

        // Filter-based excludes: resolve system_id and apply the same filter
        // helper, then add the resulting codes to the appropriate denied
        // set. Whole-system version-aware exclude only fires when the VS has
        // `versionsMatch=false`; otherwise the version pin is collapsed to
        // version-blind. Mirrors sqlite/value_set.rs:3744-3755.
        let has_exc_filter = exc["filter"].as_array().is_some_and(|a| !a.is_empty());
        let has_exc_concept = exc["concept"].as_array().is_some_and(|a| !a.is_empty());
        // exclude { system: X } with no concept[], no filter[], no valueSet[]
        // means "remove every code from X". Mirrors sqlite/value_set.rs:3738-3754
        // (whole-system exclude branch). Without this PG silently dropped the
        // exclude, leaving total != 0 for the IG `exclude/exclude-all` fixture.
        if (has_exc_filter || (!has_exc_concept && !exc_system.is_empty()))
            && !exc_system.is_empty()
        {
            // Same override order as the include loop above.
            let exc_forced = force_system_versions.get(&exc_system).map(String::as_str);
            let exc_raw = exc["version"].as_str();
            let exc_def = system_version_defaults.get(&exc_system).map(String::as_str);
            let exc_version = exc_forced.or(exc_raw).or(exc_def);
            if let Some(exc_system_id) =
                resolve_compose_system_id(client, &exc_system, exc_version).await?
            {
                // Either apply the explicit filters or, when there are
                // none, expand the entire CodeSystem (whole-system exclude).
                let codes_to_deny: Vec<String> = if has_exc_filter {
                    let filtered = apply_compose_filters_pg(
                        client,
                        ctx.meta,
                        &exc_system,
                        &exc_system_id,
                        exc,
                    )
                    .await?;
                    filtered
                        .unwrap_or_default()
                        .into_iter()
                        .map(|c| c.code)
                        .collect()
                } else {
                    let rows = client
                        .cq(
                            "SELECT code FROM concepts WHERE system_id = $1",
                            &[&exc_system_id],
                        )
                        .await
                        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
                    rows.into_iter().map(|r| r.get::<_, String>(0)).collect()
                };
                for code in codes_to_deny {
                    match (&exc_version_pin, versions_match_false) {
                        (Some(v), true) => {
                            denied_whole_system_versioned.insert((
                                exc_system.clone(),
                                v.clone(),
                                code,
                            ));
                        }
                        _ => {
                            denied.insert((exc_system.clone(), code));
                        }
                    }
                }
            }
        }
    }

    if !denied.is_empty()
        || !denied_versioned.is_empty()
        || (versions_match_false && !denied_whole_system_versioned.is_empty())
    {
        included.retain(|c| {
            if denied.contains(&(c.system.clone(), c.code.clone())) {
                return false;
            }
            if let Some(ver) = c.version.as_deref() {
                if denied_versioned.contains(&(c.system.clone(), ver.to_owned(), c.code.clone())) {
                    return false;
                }
                if versions_match_false
                    && denied_whole_system_versioned.contains(&(
                        c.system.clone(),
                        ver.to_owned(),
                        c.code.clone(),
                    ))
                {
                    return false;
                }
            }
            true
        });
    }

    Ok(included)
}

/// Resolve a `compose.include[].valueSet[]` / `exclude.valueSet[]`
/// reference to its expansion — SQLite's `expand_vs_reference`:
///
/// - A reference already on the path is a cycle: inside an exclusion a hard
///   `VsInvalid` naming the chain, otherwise a warning and an empty set.
/// - `#fragment` and `tx-resource` references resolve from the request
///   ([`PgExpandCtx::lookup_compose`]); an unmatched `#fragment` warns.
/// - Otherwise the stored ValueSet (an explicit `|version` or a
///   `default-valueset-version` pin is honoured; an unresolvable pin is a
///   NotFound), served from its persistent expansion cache when it has one.
async fn pg_expand_vs_reference(
    client: &super::PgClient,
    ref_url: &str,
    depth: u8,
    ctx: &PgExpandCtx<'_>,
    warnings: &mut Vec<String>,
) -> Result<Vec<ExpansionContains>, HtsError> {
    if ctx.visited.contains(ref_url) {
        if let Some((origin, chain)) = ctx.exclude_chain.as_ref() {
            let mut full_chain = chain.clone();
            full_chain.push(ref_url.to_owned());
            return Err(HtsError::VsInvalid(format!(
                "Cyclic reference detected when excluding {origin} via [{}]",
                full_chain.join(", ")
            )));
        }
        // A value set that includes itself, directly or through others, has
        // no defined expansion (IG `simple/simple-expand-contained-circular`).
        return Err(HtsError::VsInvalid(format!(
            "Cyclic reference detected when including {ref_url} via [{}]: the value set includes itself",
            ctx.include_path.join(", ")
        )));
    }
    let mut child = ctx.clone();
    child.visited.insert(ref_url.to_owned());
    child.include_path.push(ref_url.to_owned());
    if let Some((_, chain)) = child.exclude_chain.as_mut() {
        chain.push(ref_url.to_owned());
    }

    if let Some(compose) = ctx.lookup_compose(ref_url) {
        return compute_expansion_inner(client, Some(&compose), &child, depth + 1, warnings).await;
    }
    if ref_url.starts_with('#') {
        warnings.push(format!(
            "Referenced contained ValueSet {ref_url} not found; excluded from expansion"
        ));
        return Ok(vec![]);
    }

    let (bare_url, ref_version) = match ref_url.split_once('|') {
        Some((u, v)) => (u, Some(v.to_string())),
        None => (ref_url, None),
    };
    let effective_version: Option<String> = ref_version
        .clone()
        .or_else(|| ctx.default_value_set_versions.get(bare_url).cloned());
    let pin_was_explicit = ref_version.is_some() || effective_version.is_some();
    match resolve_value_set_versioned(client, bare_url, effective_version.as_deref(), None).await {
        Ok((ref_vs_id, ref_compose)) => {
            let cached = fetch_cache(client, &ref_vs_id).await?;
            if !cached.is_empty() {
                return Ok(cached);
            }
            compute_expansion_inner(client, ref_compose.as_deref(), &child, depth + 1, warnings)
                .await
        }
        Err(e) => {
            if pin_was_explicit && matches!(e, HtsError::NotFound(_)) {
                return Err(e);
            }
            warnings.push(format!(
                "Referenced ValueSet {ref_url} not found; excluded from expansion"
            ));
            Ok(vec![])
        }
    }
}
/// The CodeSystem's own spelling of `code`, for a case-insensitive system that
/// defines it (see `CodeSystemOperations::stored_spelling`).
pub(super) async fn stored_spelling(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    version: Option<&str>,
    code: &str,
) -> Result<Option<String>, HtsError> {
    if !cs_is_case_insensitive(client, meta, system_url).await {
        return Ok(None);
    }
    let Some(system_id) = resolve_compose_system_id(client, system_url, version).await? else {
        return Ok(None);
    };
    Ok(stored_spellings(client, &system_id, &[code.to_owned()])
        .await?
        .remove(&code.to_lowercase()))
}

/// Lower-cased code → stored code, for those of `codes` the system defines in
/// some spelling. Exact spellings are answered by the primary key; only the
/// rest needs a comparison over the system's concepts.
async fn stored_spellings(
    client: &super::PgClient,
    system_id: &str,
    codes: &[String],
) -> Result<HashMap<String, String>, HtsError> {
    let mut stored: HashMap<String, String> = HashMap::new();
    let exact = client
        .cq(
            "SELECT code FROM concepts WHERE system_id = $1 AND code = ANY($2::text[])",
            &[&system_id, &codes],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    for row in exact {
        let code: String = row.get(0);
        stored.entry(code.to_lowercase()).or_insert(code);
    }
    let rest: Vec<String> = codes
        .iter()
        .map(|c| c.to_lowercase())
        .filter(|c| !stored.contains_key(c))
        .collect();
    if !rest.is_empty() {
        let rows = client
            .cq(
                "SELECT code FROM concepts WHERE system_id = $1 AND lower(code) = ANY($2::text[])",
                &[&system_id, &rest],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        for row in rows {
            let code: String = row.get(0);
            stored.entry(code.to_lowercase()).or_insert(code);
        }
    }
    Ok(stored)
}

/// `inc` with its filters in the form the evaluators read, after checking that
/// they can be answered ([`crate::backends::filters`]); `None` when it has none.
/// SQLite twin of the same name.
async fn prepare_filters(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    inc: &serde_json::Value,
) -> Result<Option<serde_json::Value>, HtsError> {
    use crate::backends::filters::{self, SNOMED_REFSET_ROOT};

    async fn exists(
        client: &super::PgClient,
        sql: &str,
        params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    ) -> Result<bool, HtsError> {
        let row = client
            .cq_one(sql, params)
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        Ok(row.get(0))
    }
    const HAS_ROWS: &str = "SELECT EXISTS(SELECT 1 FROM concept_properties cp
           JOIN concepts c ON c.id = cp.concept_id
          WHERE c.system_id = $1 AND cp.property = $2)";

    let Some(mut p) = filters::prepare(system_url, inc)? else {
        return Ok(None);
    };
    for i in p.refsets.clone() {
        let code = p.value(i).to_owned();
        if exists(
            client,
            "SELECT EXISTS(SELECT 1 FROM refset_members
                           WHERE system_id = $1 AND refset_id = $2)",
            &[&system_id, &code],
        )
        .await?
        {
            p.use_members(i);
        } else if exists(
            client,
            "SELECT EXISTS(SELECT 1 FROM concept_closure
                           WHERE system_id = $1 AND ancestor_code = $2
                             AND descendant_code = $3 AND descendant_code <> $2)",
            &[&system_id, &SNOMED_REFSET_ROOT, &code],
        )
        .await?
        {
            return Err(crate::ecl::no_refset_members(&code));
        }
    }
    for (i, links) in p.list_links.clone() {
        let rows = client
            .cq(
                "SELECT DISTINCT cp.value FROM concept_properties cp
                 JOIN concepts c ON c.id = cp.concept_id
                 WHERE c.system_id = $1 AND cp.property = $2 AND c.code = ANY($3)
                 ORDER BY cp.value",
                &[&system_id, &links.property, &links.codes],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        p.resolve_list_links(i, rows.iter().map(|r| r.get::<_, String>(0)).collect());
    }
    for i in p.properties.clone() {
        let property = p.property(i).to_owned();
        if exists(client, HAS_ROWS, &[&system_id, &property]).await? {
            continue;
        }
        let mut renamed = false;
        for local in cs_property_local_codes(client, meta, system_url, &property).await {
            if local != property && exists(client, HAS_ROWS, &[&system_id, &local]).await? {
                p.rename_property(i, &local);
                renamed = true;
                break;
            }
        }
        if renamed || p.parent_as_hierarchy(i) {
            continue;
        }
        let resource: serde_json::Value = client
            .cq_opt(
                "SELECT resource_json FROM code_systems WHERE id = $1",
                &[&system_id],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?
            .and_then(|r| r.get(0))
            .unwrap_or_default();
        if filters::declares_property(system_url, &resource, &property)
            || filters::may_be_snomed_attribute(system_url, &property)
                && exists(
                    client,
                    "SELECT EXISTS(SELECT 1 FROM concepts WHERE system_id = $1 AND code = $2)",
                    &[&system_id, &property],
                )
                .await?
        {
            continue;
        }
        return Err(p.unsupported(system_url, i));
    }
    Ok(Some(p.inc))
}

/// [`apply_stored_filters_pg`] plus what the stored property rows alone cannot
/// answer; the SQLite twin is `apply_compose_filters`.
async fn apply_compose_filters_pg(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    inc: &serde_json::Value,
) -> Result<Option<Vec<ExpansionContains>>, HtsError> {
    use crate::backends::known_props::{self, KNOWN_PROPERTY_CODES, KnownFacts};

    let Some(prepared) = prepare_filters(client, meta, system_url, system_id, inc).await? else {
        return Ok(None);
    };
    let inc = &prepared;
    let respelled = respell_case_insensitive(client, meta, system_url, system_id, inc).await?;
    let inc = respelled.as_ref().unwrap_or(inc);
    let Some(filters) = inc["filter"].as_array() else {
        return Ok(None);
    };
    let (known, stored): (Vec<_>, Vec<_>) = filters
        .iter()
        .cloned()
        .partition(known_props::is_known_filter);
    if known.is_empty() {
        return apply_stored_filters_pg(client, meta, system_url, system_id, inc).await;
    }

    let mut aliases: known_props::Aliases = Default::default();
    for (slot, code) in aliases.iter_mut().zip(KNOWN_PROPERTY_CODES) {
        *slot = cs_property_local_codes(client, meta, system_url, code).await;
    }
    let all: Vec<&str> = aliases.iter().flatten().map(String::as_str).collect();
    let rows = client
        .cq(
            "SELECT c.code, c.display, cp.property, cp.value
               FROM concept_properties cp
               JOIN concepts c ON c.id = cp.concept_id
              WHERE c.system_id = $1 AND cp.property = ANY($2::text[])",
            &[&system_id, &all],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    let facts = KnownFacts::from_rows(
        rows.iter()
            .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))),
        &aliases,
    );

    let contains = |(code, display): (String, Option<String>)| ExpansionContains {
        system: system_url.to_owned(),
        version: None,
        code,
        display,
        is_abstract: None,
        inactive: None,
        designations: vec![],
        properties: vec![],
        extensions: vec![],
        contains: vec![],
    };
    let mut candidates: Vec<ExpansionContains> = if stored.is_empty() {
        match facts.bounded_matches(&known)? {
            Some(matches) => return Ok(Some(matches.into_iter().map(contains).collect())),
            None => {
                let mut all =
                    pg_filter_property_ne(client, meta, system_url, system_id, "", "").await?;
                all.sort();
                all.into_iter().map(contains).collect()
            }
        }
    } else {
        let mut inc = inc.clone();
        inc["filter"] = serde_json::Value::Array(stored);
        apply_stored_filters_pg(client, meta, system_url, system_id, &inc)
            .await?
            .unwrap_or_default()
    };
    let mut keep = Vec::with_capacity(candidates.len());
    for c in &candidates {
        keep.push(facts.matches(&c.code, &known)?);
    }
    let mut keep = keep.into_iter();
    candidates.retain(|_| keep.next().unwrap_or(false));
    Ok(Some(candidates))
}

/// For a case-insensitive CodeSystem, `inc` with the codes it names spelled as
/// the CodeSystem spells them; `None` when nothing changes. SQLite twin of the
/// same name.
async fn respell_case_insensitive(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    inc: &serde_json::Value,
) -> Result<Option<serde_json::Value>, HtsError> {
    use crate::backends::known_props::{codes_in_include, respell_include};
    let codes = codes_in_include(inc);
    if codes.is_empty() || !cs_is_case_insensitive(client, meta, system_url).await {
        return Ok(None);
    }
    let stored = stored_spellings(client, system_id, &codes).await?;
    let mut inc = inc.clone();
    respell_include(&mut inc, &stored);
    Ok(Some(inc))
}

/// Apply `compose.include[].filter[]` (or `compose.exclude[].filter[]`) to
/// produce the set of concepts the filter chain matches in the underlying
/// CodeSystem identified by (`system_url`, `system_id`).
///
/// Returns:
/// - `Ok(None)` when the block carries no filters.
/// - `Ok(Some(vec))` with the AND-intersection of every filter's match set.
///
/// Supported ops:
/// - `=` (and single-value `in`): property-equality on `concept_properties`,
///   with boolean-style "absence means false" for the `= false` case.
/// - `is-a`: a recursive CTE walking `concept_hierarchy` downward from the
///   root (including the root itself).
/// - `regex`: whole-value match against `code`, `display` or a named property,
///   evaluated in Rust with the `regex` crate.
///
/// Filters nothing here answers were refused by [`prepare_filters`].
async fn apply_stored_filters_pg(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    inc: &serde_json::Value,
) -> Result<Option<Vec<ExpansionContains>>, HtsError> {
    let filters: &[serde_json::Value] = match inc["filter"].as_array() {
        Some(f) if !f.is_empty() => f,
        _ => return Ok(None),
    };

    // Regex patterns are compiled before anything runs, so an invalid one is
    // a vs-invalid error whatever the other filters select (SQLite compiles
    // them in its last phase even when the candidate set is already empty).
    for f in filters {
        if f["op"].as_str() == Some("regex") {
            compile_regex_filter(f["value"].as_str().unwrap_or(""))?;
        }
    }

    let mut result: Option<HashSet<String>> = None;
    let mut display_map: HashMap<String, Option<String>> = HashMap::new();

    for f in filters {
        let property = f["property"].as_str().unwrap_or("");
        let op = f["op"].as_str().unwrap_or("");
        let value = f["value"].as_str().unwrap_or("");

        // `constraint = <ECL>`: evaluate the expression (SNOMED CT ECL, or the
        // HTS alphanumeric-code extension), narrowing an earlier filter's
        // candidates when there are some. Mirrors SQLite's phase-2 ECL path.
        if property == "constraint" && op == "=" {
            let codes: HashSet<String> = match result.as_ref() {
                Some(prev) => {
                    let cands: Vec<String> = prev.iter().cloned().collect();
                    crate::ecl::filter_candidates_pg(client, system_id, value, &cands).await?
                }
                None => {
                    let resolved =
                        crate::ecl::parse_and_evaluate_pg(client, system_id, value).await?;
                    let mut set = HashSet::with_capacity(resolved.len());
                    for c in resolved {
                        display_map.entry(c.code.clone()).or_insert(c.display);
                        set.insert(c.code);
                    }
                    set
                }
            };
            match result.as_mut() {
                Some(prev) => prev.retain(|c| codes.contains(c)),
                None => result = Some(codes),
            }
            continue;
        }

        let matches: Vec<(String, Option<String>)> = match op {
            "=" => {
                pg_filter_property_eq(client, meta, system_url, system_id, property, value).await?
            }
            // `in`: comma-separated list — union of the per-value equalities;
            // `property=concept|code` means code-list membership. Mirrors the
            // SQLite `query_property_in`.
            "in" => {
                let values = pg_split_filter_values(value);
                if property == "concept" || property == "code" {
                    pg_filter_codes_in(client, system_id, &values).await?
                } else {
                    let mut seen: HashSet<String> = HashSet::new();
                    let mut out = Vec::new();
                    for v in values {
                        for row in
                            pg_filter_property_eq(client, meta, system_url, system_id, property, v)
                                .await?
                        {
                            if seen.insert(row.0.clone()) {
                                out.push(row);
                            }
                        }
                    }
                    out
                }
            }
            "is-a" => pg_filter_is_a(client, system_url, system_id, value).await?,
            // `generalizes`: ancestors-or-self of the value (closure, reverse direction).
            "generalizes" => pg_filter_generalizes(client, system_url, system_id, value).await?,
            // `exists`: concepts that carry (true) / lack (false) the property.
            "exists" => {
                let want_present = match value.trim() {
                    "true" => true,
                    "false" => false,
                    other => {
                        return Err(HtsError::VsInvalid(format!(
                            "ValueSet compose filter with op='exists' requires value 'true' or \
                             'false', got '{other}'"
                        )));
                    }
                };
                if property == "concept" || property == "code" {
                    // Every concept has a code: `true` keeps all, `false` none.
                    if want_present {
                        pg_filter_property_ne(client, meta, system_url, system_id, "", "").await?
                    } else {
                        Vec::new()
                    }
                } else {
                    pg_filter_property_exists(
                        client,
                        meta,
                        system_url,
                        system_id,
                        property,
                        want_present,
                    )
                    .await?
                }
            }
            // `descendent-of` is `is-a` minus the root itself — strict subtree.
            // The IG `other/dual-filter` fixture uses
            // `op=descendent-of, value=AA` AND-intersected with property=A; PG
            // previously fell through to the "unsupported, treat as empty" branch
            // and the include collapsed.
            "descendent-of" => {
                let mut v = pg_filter_is_a(client, system_url, system_id, value).await?;
                v.retain(|(c, _)| c != value);
                v
            }
            "child-of" => pg_filter_child_of(client, system_url, system_id, value).await?,
            // `is-not-a`: the complement of `is-a` — every concept except the
            // value and its descendants.
            "is-not-a" => {
                let subtree: HashSet<String> = pg_filter_is_a(client, system_url, system_id, value)
                    .await?
                    .into_iter()
                    .map(|(c, _)| c)
                    .collect();
                let mut all =
                    pg_filter_property_ne(client, meta, system_url, system_id, "", "").await?;
                all.retain(|(c, _)| !subtree.contains(c));
                all
            }
            "regex" => pg_filter_regex(client, system_url, system_id, property, value).await?,
            // Single-value `not-in` reduces to `!=`; both return concepts
            // whose property is NOT this value (concepts without the
            // property pass). Drives notSelectable-prop-out* IG fixtures.
            "!=" => {
                pg_filter_property_ne(client, meta, system_url, system_id, property, value).await?
            }
            // `not-in`: a concept passes when it matches none of the listed
            // values — the intersection of the per-value `!=` sets.
            "not-in" => {
                let values = pg_split_filter_values(value);
                if property == "concept" || property == "code" {
                    let unwanted: HashSet<&str> = values.iter().copied().collect();
                    let mut all =
                        pg_filter_property_ne(client, meta, system_url, system_id, "", "").await?;
                    all.retain(|(code, _)| !unwanted.contains(code.as_str()));
                    all
                } else {
                    let mut acc: Option<Vec<(String, Option<String>)>> = None;
                    for v in values {
                        let ne =
                            pg_filter_property_ne(client, meta, system_url, system_id, property, v)
                                .await?;
                        acc = Some(match acc {
                            None => ne,
                            Some(prev) => {
                                let keep: HashSet<String> = ne.into_iter().map(|r| r.0).collect();
                                prev.into_iter().filter(|r| keep.contains(&r.0)).collect()
                            }
                        });
                    }
                    acc.unwrap_or_default()
                }
            }
            other => {
                return Err(HtsError::Internal(format!(
                    "compose filter {property} {other} was not checked before evaluation"
                )));
            }
        };

        let code_set: HashSet<String> = matches
            .iter()
            .map(|(code, display)| {
                // First-seen display wins; tolerates duplicates from the
                // intersection of property and hierarchy filters.
                display_map
                    .entry(code.clone())
                    .or_insert_with(|| display.clone());
                code.clone()
            })
            .collect();

        match result.as_mut() {
            Some(prev) => prev.retain(|c| code_set.contains(c)),
            None => result = Some(code_set),
        }
    }

    let codes = result.unwrap_or_default();
    let mut out: Vec<ExpansionContains> = codes
        .into_iter()
        .map(|code| {
            let display = display_map.get(&code).cloned().unwrap_or(None);
            ExpansionContains {
                system: system_url.to_owned(),
                version: None,
                code,
                display,
                is_abstract: None,
                inactive: None,
                designations: vec![],
                properties: vec![],
                extensions: vec![],
                contains: vec![],
            }
        })
        .collect();
    out.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(Some(out))
}

/// Resolve every concept in `system_id` matching the FHIR property/value
/// equality (strict). Honours locally-renamed property aliases. Returns the
/// concepts that have an EXPLICIT row in `concept_properties` matching
/// the (property-alias, value) pair — concepts that omit the property
/// entirely do not match (mirrors SQLite's `query_property_eq`). The IG
/// `notSelectable/notSelectable-{prop,noprop,reprop,unprop}-false`
/// fixtures depend on strict equality for the `=false` case (a previous
/// "absence means false" hack returned every code without an explicit
/// =true marker, which silently included unannotated codes the IG
/// expects filtered out).
async fn pg_filter_property_eq(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    property: &str,
    value: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    let property_aliases = cs_property_local_codes(client, meta, system_url, property).await;
    let values = pg_loinc_filter_values(client, system_url, system_id, property, value).await?;

    // Drive the query from `idx_props_property_value` (property, value,
    // concept_id): the inner scan returns the (small) set of concept ids
    // carrying the pair, then a primary-key semi-join fetches their
    // code/display. The previous `EXISTS`-correlated form let the planner
    // scan every concept in the system and probe per row — ~350k probes for
    // SNOMED, the dominant cost of cold EX05 property-filter expansions.
    //
    // Two statements, not one: in a single `IN (subquery)` the planner cannot
    // know how many ids the pair matches (it guessed 761 for LOINC
    // `SCALE_TYP = Doc`, which has 24 834 across two LOINC versions) and
    // fetched each concept with a primary-key probe — ~100 k random page
    // reads, the dominant cost of a cold filtered LOINC expansion on a disk
    // that is not an SSD. Given the ids as an array parameter it sees the
    // real count and reads the concept pages in physical order with a bitmap
    // heap scan (4.7 k pages instead of 99 k for that filter).
    let ids: Vec<i64> = client
        .cq(
            "SELECT DISTINCT cp.concept_id
               FROM concept_properties cp
              WHERE cp.property = ANY($1::text[])
                AND cp.value = ANY($2::text[])",
            &[&property_aliases, &values],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?
        .into_iter()
        .map(|r| r.get(0))
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concepts c
              WHERE c.id = ANY($2::bigint[])
                AND c.system_id = $1",
            &[&system_id, &ids],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// The values a filter value on `property` stands for: itself, plus — for
/// a LOINC part property naming a part (`SCALE_TYP = DOC`) — the codes of
/// the parts with that name (see [`crate::loinc_filters`]). Mirrors the
/// SQLite `loinc_filter_values`.
async fn pg_loinc_filter_values(
    client: &super::PgClient,
    system_url: &str,
    system_id: &str,
    property: &str,
    value: &str,
) -> Result<Vec<String>, HtsError> {
    if system_url != crate::loinc_filters::LOINC_URL
        || !crate::loinc_filters::wants_name_lookup(property, value)
    {
        return Ok(vec![value.to_string()]);
    }
    if let Some(codes) = crate::loinc_filters::cached(system_id, value) {
        return Ok(crate::loinc_filters::with_codes(value, codes));
    }
    let name = value.trim();
    // Two indexed probes (`idx_concepts_loinc_part_name`,
    // `idx_designations_lower_value`) instead of one `OR EXISTS`, which the
    // planner ran as a sequential scan of every designation.
    let rows = client
        .cq(
            "SELECT c.code FROM concepts c
              WHERE c.system_id = $1 AND c.code >= 'LP' AND c.code < 'LQ'
                AND lower(c.display) = lower($2)
             UNION
             SELECT c.code FROM concept_designations d
               JOIN concepts c ON c.id = d.concept_id
              WHERE lower(d.value) = lower($2) AND d.use_code IS NULL
                AND c.system_id = $1 AND c.code >= 'LP' AND c.code < 'LQ'
             ORDER BY 1",
            &[&system_id, &name],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    let codes: Vec<String> = rows.into_iter().map(|r| r.get(0)).collect();
    crate::loinc_filters::remember(system_id, value, &codes);
    Ok(crate::loinc_filters::with_codes(value, codes))
}

/// Inverse of [`pg_filter_property_eq`]: returns every concept in
/// `system_id` MINUS those matching the (property-alias, value) equality.
/// Drives FHIR `op=!=` and single-value `op=not-in`. Concepts without the
/// property at all PASS — the IG `notSelectable-prop-out*` fixtures rely on
/// "select every concept whose `notSelectable` is NOT `true` (or absent)".
/// Mirrors sqlite/value_set.rs:3998-4021.
async fn pg_filter_property_ne(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    property: &str,
    value: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    let property_aliases = cs_property_local_codes(client, meta, system_url, property).await;
    let values = pg_loinc_filter_values(client, system_url, system_id, property, value).await?;

    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concepts c
              WHERE c.system_id = $1
                AND NOT EXISTS (
                    SELECT 1 FROM concept_properties cp
                     WHERE cp.concept_id = c.id
                       AND cp.property = ANY($2::text[])
                       AND cp.value = ANY($3::text[])
                )",
            &[&system_id, &property_aliases, &values],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// Split a compose-filter list value (`in` / `not-in`): comma-separated,
/// trimmed, empties dropped.
fn pg_split_filter_values(value: &str) -> Vec<&str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect()
}

/// The listed codes that exist in `system_id` (`property=concept, op=in`).
async fn pg_filter_codes_in(
    client: &super::PgClient,
    system_id: &str,
    codes: &[&str],
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    let owned: Vec<String> = codes.iter().map(|c| c.to_string()).collect();
    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concepts c
              WHERE c.system_id = $1 AND c.code = ANY($2::text[])",
            &[&system_id, &owned],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// Concepts in `system_id` that carry (`want_present`) / lack the property —
/// the FHIR `exists` operator. Honours locally-renamed property aliases like
/// the equality filters.
async fn pg_filter_property_exists(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    system_id: &str,
    property: &str,
    want_present: bool,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    let property_aliases = cs_property_local_codes(client, meta, system_url, property).await;
    let sql = if want_present {
        "SELECT c.code, c.display
           FROM concepts c
          WHERE c.system_id = $1
            AND EXISTS (
                SELECT 1 FROM concept_properties cp
                 WHERE cp.concept_id = c.id AND cp.property = ANY($2::text[])
            )"
    } else {
        "SELECT c.code, c.display
           FROM concepts c
          WHERE c.system_id = $1
            AND NOT EXISTS (
                SELECT 1 FROM concept_properties cp
                 WHERE cp.concept_id = c.id AND cp.property = ANY($2::text[])
            )"
    };
    let rows = client
        .cq(sql, &[&system_id, &property_aliases])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// `generalizes`: every ancestor of `value_code` plus the code itself (the
/// closure stores self-links). Mirrors the SQLite `query_ancestors_full`.
async fn pg_filter_generalizes(
    client: &super::PgClient,
    system_url: &str,
    system_id: &str,
    value_code: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    if value_code.is_empty() {
        return Err(HtsError::VsInvalid(format!(
            "The system {system_url} filter with property = concept, op = generalizes has no value"
        )));
    }
    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concept_closure cc
               JOIN concepts c ON c.system_id = $1 AND c.code = cc.ancestor_code
              WHERE cc.system_id = $1 AND cc.descendant_code = $2",
            &[&system_id, &value_code],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// Resolve `is-a` filter: the root code itself plus every descendant.
///
/// Queries the precomputed `concept_closure` table (PK
/// `(system_id, ancestor_code, descendant_code)`) for an indexed range scan
/// instead of a per-request recursive CTE on `concept_hierarchy`. Mirrors the
/// SQLite is-a path.
///
/// Assumes the closure has been built for `system_id` —
/// `PostgresTerminologyBackend::new` runs `migrate_concept_closure_pg` before
/// serving the first request, and the CLI bulk import runs the same migration
/// at end-of-import. If a system somehow lacks closure rows (bypassed
/// migration?), an empty result falls through here — same UX as an unknown
/// root code.
async fn pg_filter_is_a(
    client: &super::PgClient,
    system_url: &str,
    system_id: &str,
    root_code: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    if root_code.is_empty() {
        return Err(HtsError::VsInvalid(format!(
            "The system {system_url} filter with property = concept, op = is-a has no value"
        )));
    }

    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concept_closure cc
               JOIN concepts c ON c.system_id = $1 AND c.code = cc.descendant_code
              WHERE cc.system_id = $1 AND cc.ancestor_code = $2",
            &[&system_id, &root_code],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// Direct children of `parent_code` (one level only, parent NOT included).
/// Mirrors the SQLite `child-of` filter semantics: returns the codes whose
/// `concept_hierarchy.parent_code` literally equals the supplied code.
async fn pg_filter_child_of(
    client: &super::PgClient,
    system_url: &str,
    system_id: &str,
    parent_code: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    if parent_code.is_empty() {
        return Err(HtsError::VsInvalid(format!(
            "The system {system_url} filter with property = concept, op = child-of has no value"
        )));
    }

    let rows = client
        .cq(
            "SELECT c.code, c.display
               FROM concept_hierarchy h
               JOIN concepts c
                 ON c.system_id = h.system_id AND c.code = h.child_code
              WHERE h.system_id = $1 AND h.parent_code = $2",
            &[&system_id, &parent_code],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect())
}

/// Longest `regex` filter value accepted. The pattern is compiled by the
/// `regex` crate, whose matching time is linear in the pattern and the
/// input; this bounds the pattern.
pub(crate) const MAX_REGEX_FILTER_LEN: usize = 1024;

/// Refuses a `regex` filter value longer than [`MAX_REGEX_FILTER_LEN`].
fn check_regex_filter_len(value: &str) -> Result<(), HtsError> {
    if value.len() > MAX_REGEX_FILTER_LEN {
        return Err(HtsError::InvalidRequest(format!(
            "regex filter value exceeds the maximum length of {MAX_REGEX_FILTER_LEN} bytes"
        )));
    }
    Ok(())
}

/// Compiles a `regex` compose filter value into a matcher that must match
/// the whole candidate string.
///
/// The value is compiled by the `regex` crate, as the SQLite backend does:
/// it has no backreferences or lookaround and matches in time linear in the
/// input. A value that is too long is refused with
/// [`HtsError::InvalidRequest`]; an empty value, or one the `regex` crate
/// does not accept, is refused with [`HtsError::VsInvalid`].
fn compile_regex_filter(value: &str) -> Result<regex::Regex, HtsError> {
    check_regex_filter_len(value)?;
    if value.is_empty() {
        return Err(HtsError::VsInvalid(
            "ValueSet compose filter with op='regex' has an empty value".to_string(),
        ));
    }
    regex::Regex::new(&format!("\\A(?:{value})\\z")).map_err(|e| {
        HtsError::VsInvalid(format!(
            "ValueSet compose filter has an invalid regular expression '{value}': {e}"
        ))
    })
}

/// What a `regex` compose filter is matched against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegexFilterTarget {
    /// The concept code (`code`, `concept`, or no property).
    Code,
    /// The concept display. A concept without a display never matches.
    Display,
    /// The values of a named concept property.
    Property,
}

impl RegexFilterTarget {
    fn for_property(property: &str) -> Self {
        match property {
            "code" | "concept" | "" => Self::Code,
            "display" => Self::Display,
            _ => Self::Property,
        }
    }

    /// Whether a concept row passes the filter. `property_value` is the
    /// value of the named property and is only read for
    /// [`RegexFilterTarget::Property`].
    fn matches(
        self,
        regex: &regex::Regex,
        code: &str,
        display: Option<&str>,
        property_value: Option<&str>,
    ) -> bool {
        let candidate = match self {
            Self::Code => Some(code),
            Self::Display => display,
            Self::Property => property_value,
        };
        candidate.is_some_and(|c| regex.is_match(c))
    }
}

#[cfg(test)]
mod regex_filter_tests {
    use super::*;

    #[test]
    fn a_regex_filter_longer_than_the_maximum_is_refused() {
        assert!(check_regex_filter_len(&"a".repeat(MAX_REGEX_FILTER_LEN)).is_ok());
        assert!(matches!(
            check_regex_filter_len(&"a".repeat(MAX_REGEX_FILTER_LEN + 1)),
            Err(HtsError::InvalidRequest(_))
        ));
        assert!(compile_regex_filter(&"a".repeat(MAX_REGEX_FILTER_LEN)).is_ok());
        assert!(matches!(
            compile_regex_filter(&"a".repeat(MAX_REGEX_FILTER_LEN + 1)),
            Err(HtsError::InvalidRequest(_))
        ));
    }

    #[test]
    fn a_backreference_pattern_is_refused_as_vs_invalid() {
        assert!(matches!(
            compile_regex_filter(r"a(a*)(a*)(a*)(a*)(a*)\1\2\3\4\5x[0-9]+"),
            Err(HtsError::VsInvalid(_))
        ));
        assert!(matches!(
            compile_regex_filter(r"(a)\1"),
            Err(HtsError::VsInvalid(_))
        ));
    }

    #[test]
    fn lookaround_and_malformed_patterns_are_refused_as_vs_invalid() {
        for pattern in ["a(?=b)", "a(?!b)", "(?<=a)b", "(unclosed", "[a-", ""] {
            assert!(
                matches!(compile_regex_filter(pattern), Err(HtsError::VsInvalid(_))),
                "pattern {pattern:?} must be refused"
            );
        }
    }

    #[test]
    fn a_pattern_must_match_the_whole_value() {
        let regex = compile_regex_filter("ab+").unwrap();
        assert!(regex.is_match("abbb"));
        assert!(!regex.is_match("xabbb"));
        assert!(!regex.is_match("abbbx"));
        assert!(!regex.is_match("abbb\n"));

        let alternation = compile_regex_filter("a|bc").unwrap();
        assert!(alternation.is_match("a"));
        assert!(alternation.is_match("bc"));
        assert!(!alternation.is_match("ac"));
        assert!(!alternation.is_match("abc"));
    }

    #[test]
    fn nested_quantifiers_match_in_linear_time() {
        let regex = compile_regex_filter("(a+)+(a*)*(a|aa)+x[0-9]+").unwrap();
        let value = format!("{}y1", "a".repeat(20_000));
        let started = std::time::Instant::now();
        assert!(!regex.is_match(&value));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn the_property_name_selects_what_is_matched() {
        assert_eq!(
            RegexFilterTarget::for_property("code"),
            RegexFilterTarget::Code
        );
        assert_eq!(
            RegexFilterTarget::for_property("concept"),
            RegexFilterTarget::Code
        );
        assert_eq!(RegexFilterTarget::for_property(""), RegexFilterTarget::Code);
        assert_eq!(
            RegexFilterTarget::for_property("display"),
            RegexFilterTarget::Display
        );
        assert_eq!(
            RegexFilterTarget::for_property("status"),
            RegexFilterTarget::Property
        );
    }

    #[test]
    fn each_target_matches_its_own_column() {
        let regex = compile_regex_filter("A[0-9]+").unwrap();

        let code = RegexFilterTarget::Code;
        assert!(code.matches(&regex, "A12", Some("other"), None));
        assert!(!code.matches(&regex, "B12", Some("A12"), Some("A12")));

        let display = RegexFilterTarget::Display;
        assert!(display.matches(&regex, "B12", Some("A12"), None));
        assert!(!display.matches(&regex, "A12", Some("other"), Some("A12")));
        assert!(!display.matches(&regex, "A12", None, Some("A12")));

        let property = RegexFilterTarget::Property;
        assert!(property.matches(&regex, "B12", None, Some("A12")));
        assert!(!property.matches(&regex, "A12", Some("A12"), Some("other")));
        assert!(!property.matches(&regex, "A12", Some("A12"), None));
    }
}

/// Evaluates a `regex` compose filter over the concepts of `system_id`.
///
/// `property` may be `code` / `concept` (the concept code), `display`, or
/// any concept property name. The rows are streamed from PostgreSQL and
/// matched in Rust with the `regex` crate, so the cost is linear in the
/// pattern and the data and both backends accept the same syntax. For a
/// named property the query is narrowed to the `concept_properties` rows
/// of that property; a concept is kept when any of its values matches.
async fn pg_filter_regex(
    client: &super::PgClient,
    system_url: &str,
    system_id: &str,
    property: &str,
    value: &str,
) -> Result<Vec<(String, Option<String>)>, HtsError> {
    use futures::TryStreamExt;

    let regex = compile_regex_filter(value)?;
    let target = RegexFilterTarget::for_property(property);

    let rows = match target {
        RegexFilterTarget::Code => {
            client
                .query_raw(
                    "SELECT c.code, c.display, NULL::text, NULL::text FROM concepts c
                      WHERE c.system_id = $1 ORDER BY c.code",
                    [system_id],
                )
                .await
        }
        RegexFilterTarget::Display => {
            client
                .query_raw(
                    "SELECT c.code, c.display, NULL::text, NULL::text FROM concepts c
                      WHERE c.system_id = $1 AND c.display IS NOT NULL",
                    [system_id],
                )
                .await
        }
        // A LOINC property that names a Part also matches on that Part's
        // display (the fourth column).
        RegexFilterTarget::Property if crate::loinc_filters::names_parts(system_url, property) => {
            client
                .query_raw(
                    "SELECT c.code, c.display, cp.value, p.display
                       FROM concept_properties cp
                       JOIN concepts c ON c.id = cp.concept_id AND c.system_id = $1
                       LEFT JOIN concepts p ON p.system_id = $1 AND p.code = cp.value
                      WHERE cp.property = $2",
                    [system_id, property],
                )
                .await
        }
        RegexFilterTarget::Property => {
            client
                .query_raw(
                    "SELECT c.code, c.display, cp.value, NULL::text
                       FROM concept_properties cp
                       JOIN concepts c ON c.id = cp.concept_id AND c.system_id = $1
                      WHERE cp.property = $2",
                    [system_id, property],
                )
                .await
        }
    }
    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    let mut rows = std::pin::pin!(rows);

    let dedupe = target == RegexFilterTarget::Property;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    while let Some(row) = rows
        .try_next()
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?
    {
        let code: &str = row.get(0);
        let display: Option<&str> = row.get(1);
        let property_value: Option<&str> = row.get(2);
        let part_display: Option<&str> = row.get(3);
        let part_matches = target == RegexFilterTarget::Property
            && part_display.is_some_and(|d| regex.is_match(d));
        if (target.matches(&regex, code, display, property_value) || part_matches)
            && (!dedupe || seen.insert(code.to_string()))
        {
            out.push((code.to_string(), display.map(str::to_string)));
        }
    }
    Ok(out)
}

/// Resolve the storage id of the `code_systems` row matching the (url,
/// optional version) pair declared on a `compose.include[]` entry.
///
/// Mirrors the SQLite helper: `1.x.x`-style patterns match the highest
/// version sharing the literal segments, an exact version requires a literal
/// match, and `None` falls back to the latest revision.
async fn resolve_compose_system_id(
    client: &super::PgClient,
    url: &str,
    version: Option<&str>,
) -> Result<Option<String>, HtsError> {
    // Candidates come back best-first under the shared precedence rule, so the
    // unpinned branch below can simply take the head. Previously ordered by
    // `COALESCE(version,'') DESC` alone, which ignored the content/has-concepts
    // tiers and the original-vs-copy tier.
    let sql = format!(
        "SELECT id, version FROM code_systems WHERE url = $1 ORDER BY {}",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let rows = client
        .cq(&sql, &[&url])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    let candidates: Vec<(String, Option<String>)> = rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect();
    if candidates.is_empty() {
        return Ok(None);
    }
    // A SNOMED CT edition URI names a stored release (a URI also contains
    // dots, which would otherwise send it down the pattern branch).
    let mapped = crate::operations::snomed_version::map_compose_version(
        url,
        version,
        candidates.iter().filter_map(|(_, v)| v.as_deref()),
    );
    let version = mapped.as_deref().or(version);

    let chosen = match version {
        // Pattern matching ONLY for `.x` wildcards / bare "x" / dot-containing
        // versions ("1.0" → highest "1.0.x"). Single-integer versions ("1",
        // "2") with no dot must EXACT-match — IG fixtures (vs-expand-v-wb)
        // treat bare "1" as a distinct unrecognised version that must
        // surface UNKNOWN_CODESYSTEM_VERSION rather than alias to "1.x.x".
        // Mirrors sqlite/value_set.rs:resolve_ver_against_candidates rules.
        Some(v) if v.contains(".x") || v == "x" || v.contains('.') => {
            compose_select_version(&candidates, v)
        }
        Some(v) => candidates
            .into_iter()
            .find(|(_, ver)| ver.as_deref() == Some(v)),
        None => candidates.into_iter().next(),
    };
    Ok(chosen.map(|(id, _)| id))
}

fn compose_select_version(
    candidates: &[(String, Option<String>)],
    pattern: &str,
) -> Option<(String, Option<String>)> {
    let segments: Vec<&str> = pattern.split('.').collect();
    candidates
        .iter()
        .filter(|(_, v)| match v {
            Some(actual) => compose_version_matches(actual, &segments),
            None => false,
        })
        .max_by(|a, b| a.1.cmp(&b.1))
        .cloned()
}

fn compose_version_matches(actual: &str, pattern_segments: &[&str]) -> bool {
    let actual_segments: Vec<&str> = actual.split('.').collect();
    if pattern_segments.len() > actual_segments.len() {
        return false;
    }
    pattern_segments
        .iter()
        .zip(actual_segments.iter())
        .all(|(p, a)| *p == "x" || *p == *a)
}

/// Find the canonical URL of a CodeSystem whose `valueSet` property equals `vs_url`.
async fn find_cs_for_implicit_vs(
    client: &super::PgClient,
    vs_url: &str,
    date: Option<&str>,
) -> Result<String, HtsError> {
    let rows = client
        .cq(
            "SELECT url FROM code_systems
             WHERE (resource_json->>'valueSet') = $1
               AND ($2::text IS NULL OR (resource_json->>'date') <= $2)",
            &[&vs_url, &date],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    rows.into_iter()
        .next()
        .map(|r| r.get::<_, String>(0))
        .ok_or_else(|| {
            HtsError::NotFound(format!(
                "A definition for the value Set \'{vs_url}\' could not be found"
            ))
        })
}

/// Build a tree-structured expansion from a flat list of concepts.
async fn build_hierarchical_expansion(
    client: &super::PgClient,
    flat: Vec<ExpansionContains>,
    max_nodes: Option<u32>,
) -> Result<Vec<ExpansionContains>, HtsError> {
    if flat.is_empty() {
        return Ok(flat);
    }

    let expansion_set: HashSet<crate::backends::hierarchy::ConceptKey> = flat
        .iter()
        .map(|c| (c.system.clone(), c.code.clone(), c.version.clone()))
        .collect();

    // Use the version already resolved for each concept, including compose
    // pins and request overrides. Only concepts with no version metadata keep
    // the existing precedence fallback.
    let systems: HashSet<(String, Option<String>)> = flat
        .iter()
        .map(|c| (c.system.clone(), c.version.clone()))
        .collect();
    let mut system_id_map: HashMap<(String, Option<String>), String> = HashMap::new();
    for (sys_url, version) in &systems {
        let sql = format!(
            "SELECT id FROM code_systems WHERE url = $1 AND ($2::text IS NULL OR version = $2) \
             ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let rows = client
            .query(&sql, &[sys_url, version])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        if let Some(row) = rows.into_iter().next() {
            system_id_map.insert((sys_url.clone(), version.clone()), row.get(0));
        }
    }

    let mut parent_to_children: HashMap<
        crate::backends::hierarchy::ConceptKey,
        Vec<crate::backends::hierarchy::ConceptKey>,
    > = HashMap::new();

    for ((sys_url, version), sys_id) in &system_id_map {
        let edge_rows = client
            .query(
                "SELECT parent_code, child_code FROM concept_hierarchy WHERE system_id = $1",
                &[sys_id],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

        for row in edge_rows {
            let parent_code: String = row.get(0);
            let child_code: String = row.get(1);
            let parent_key = (sys_url.clone(), parent_code, version.clone());
            let child_key = (sys_url.clone(), child_code, version.clone());
            if expansion_set.contains(&parent_key) && expansion_set.contains(&child_key) {
                parent_to_children
                    .entry(parent_key)
                    .or_default()
                    .push(child_key);
            }
        }
    }

    crate::backends::hierarchy::nest_expansion(flat, &parent_to_children, max_nodes)
}

/// Replace the `value_set_dependencies` rows of `vs_id`: every code system
/// and value set canonical its compose names, transitively through
/// `include.valueSet` (depth 4). A CodeSystem or ValueSet write then drops the
/// cached expansions that depend on it (`invalidate_dependents`).
pub(crate) async fn record_dependencies(
    client: &impl tokio_postgres::GenericClient,
    vs_id: &str,
) -> Result<(), HtsError> {
    let db = |e: tokio_postgres::Error| HtsError::StorageError(error_chain(&e));
    let parse = |rows: Vec<tokio_postgres::Row>| -> Vec<serde_json::Value> {
        rows.into_iter()
            .filter_map(|r| r.get::<_, Option<String>>(0))
            .filter_map(|c| serde_json::from_str(&c).ok())
            .collect()
    };
    let own = parse(
        client
            .query(
                "SELECT compose_json FROM value_sets WHERE id = $1",
                &[&vs_id],
            )
            .await
            .map_err(db)?,
    );
    let mut deps: Vec<String> = Vec::new();
    let mut frontier = own;
    for _depth in 0..5 {
        let mut refs: Vec<String> = Vec::new();
        for c in &frontier {
            let (systems, value_sets) = crate::backends::compose_dependencies(c);
            for s in systems {
                if !deps.contains(&s) {
                    deps.push(s);
                }
            }
            for v in value_sets {
                if !deps.contains(&v) {
                    deps.push(v.clone());
                    refs.push(v);
                }
            }
        }
        if refs.is_empty() {
            break;
        }
        frontier = parse(
            client
                .query(
                    "SELECT compose_json FROM value_sets WHERE url = ANY($1::text[])",
                    &[&refs],
                )
                .await
                .map_err(db)?,
        );
    }
    client
        .execute(
            "DELETE FROM value_set_dependencies WHERE value_set_id = $1",
            &[&vs_id],
        )
        .await
        .map_err(db)?;
    if !deps.is_empty() {
        client
            .execute(
                "INSERT INTO value_set_dependencies (value_set_id, dep_url)
                 SELECT $1, d FROM UNNEST($2::text[]) AS d ON CONFLICT DO NOTHING",
                &[&vs_id, &deps],
            )
            .await
            .map_err(db)?;
    }
    Ok(())
}

/// Write computed expansion entries into the `value_set_expansions` cache.
///
/// Uses a transaction so the DELETE+INSERTs are atomic: without it, another
/// connection running `write_value_set` (which also DELETEs expansion rows
/// for the same `value_set_id` inside its own import transaction) can
/// interleave its buffered DELETE with our per-statement autocommits and
/// leave the cache with only the entries we inserted *after* that DELETE.
/// The symptom is a validate-code call reading a partially populated cache
/// (e.g. only the last-inserted code survives).
async fn populate_cache(
    client: &mut tokio_postgres::Client,
    vs_id: &str,
    codes: &[ExpansionContains],
) -> Result<(), HtsError> {
    let tx = client
        .transaction()
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    tx.execute(
        "DELETE FROM value_set_expansions WHERE value_set_id = $1",
        &[&vs_id],
    )
    .await
    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    // Bulk-insert via UNNEST over four parallel arrays. Replaces 5,975
    // per-row roundtrips with one query for a typical VSAC VS — measurable
    // on the EX04 cold-miss path. `ON CONFLICT DO NOTHING` is evaluated
    // per row, preserving the prior dedupe semantics.
    if !codes.is_empty() {
        let n = codes.len();
        let mut systems: Vec<&str> = Vec::with_capacity(n);
        let mut codes_arr: Vec<&str> = Vec::with_capacity(n);
        let mut displays: Vec<Option<&str>> = Vec::with_capacity(n);
        let mut versions: Vec<Option<&str>> = Vec::with_capacity(n);
        for item in codes {
            systems.push(item.system.as_str());
            codes_arr.push(item.code.as_str());
            displays.push(item.display.as_deref());
            versions.push(item.version.as_deref());
        }

        tx.execute(
            "INSERT INTO value_set_expansions (value_set_id, system_url, code, display, version)
             SELECT $1, sys, code, display, version
             FROM UNNEST($2::text[], $3::text[], $4::text[], $5::text[])
                  AS t(sys, code, display, version)
             ON CONFLICT DO NOTHING",
            &[&vs_id, &systems, &codes_arr, &displays, &versions],
        )
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    }
    record_dependencies(&tx, vs_id).await?;

    tx.commit()
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(())
}

// ── Implicit-ValueSet (?fhir_vs) helpers ──────────────────────────────────────

/// Recognise the narrow inline-compose shape that iter 7k's paginated
/// closure-table fast path can serve directly: a single `include` with a
/// single hierarchy filter on `property=concept` and nothing else.
///
/// Returns `Some((system_url, root_code, exclude_self))` only when the compose
/// body matches EXACTLY:
/// ```text
/// {
///   "include": [{
///     "system": "<url>",
///     "filter": [{
///       "property": "concept",
///       "op":       "is-a" | "descendent-of",
///       "value":    "<root>",
///     }],
///   }],
///   // no "exclude", no "concept", no nested "valueSet" refs
/// }
/// ```
/// `exclude_self` is `true` for `descendent-of` (strict subtree, root
/// excluded) and `false` for `is-a` (subtree including the root).
///
/// Anything else (multiple includes, multiple filters, AND-intersected
/// property filters, concept lists, valueSet refs, an `exclude[]`) returns
/// `None` so the caller falls through to the existing compute path.
fn extract_single_hierarchy_include(compose: &serde_json::Value) -> Option<(String, String, bool)> {
    // Reject any top-level `exclude` (even an empty one is fine, but a
    // non-empty one would change the result).
    if let Some(excl) = compose.get("exclude").and_then(|v| v.as_array()) {
        if !excl.is_empty() {
            return None;
        }
    }
    let include = compose.get("include")?.as_array()?;
    if include.len() != 1 {
        return None;
    }
    let inc = &include[0];

    // Bail on any nested valueSet refs or concept enumerations.
    if let Some(vs_refs) = inc.get("valueSet").and_then(|v| v.as_array()) {
        if !vs_refs.is_empty() {
            return None;
        }
    }
    if let Some(concepts) = inc.get("concept").and_then(|v| v.as_array()) {
        if !concepts.is_empty() {
            return None;
        }
    }

    let system = inc.get("system")?.as_str()?;
    if system.is_empty() {
        return None;
    }
    let filters = inc.get("filter")?.as_array()?;
    if filters.len() != 1 {
        return None;
    }
    let f = &filters[0];
    let prop = f.get("property")?.as_str()?;
    let op = f.get("op")?.as_str()?;
    let val = f.get("value")?.as_str()?;
    if prop != "concept" || val.is_empty() {
        return None;
    }
    let exclude_self = match op {
        "is-a" => false,
        "descendent-of" => true,
        _ => return None,
    };
    Some((system.to_owned(), val.to_owned(), exclude_self))
}

/// Resolve the winning `code_systems.id` for a given canonical URL.
///
/// Multiple rows can share a URL (empty stub + real import, or an original and a
/// re-published copy). Ordering comes from [`crate::backends::cs_precedence_order_by`],
/// the same text SQLite uses.
///
/// This previously ordered by `COALESCE(version,'') DESC` alone while claiming in
/// its doc comment to match SQLite — it did not. It lacked the content and
/// has-concepts tiers, so on Postgres an empty `content=not-present` stub whose
/// version string merely sorted higher (e.g. SNOMED's `"current"` stub, since
/// `'c' > '2'`) would beat a fully imported edition and `$expand` would return
/// nothing. That was a Postgres-only defect independent of the copy-vs-original
/// bug this ordering also fixes.
async fn resolve_system_id_pg(
    client: &super::PgClient,
    meta: &super::PgMeta,
    cs_url: &str,
) -> Result<Option<String>, HtsError> {
    if let Some(hit) = meta
        .system_id
        .read()
        .ok()
        .and_then(|g| g.get(cs_url).cloned())
    {
        return Ok(hit);
    }
    let id = resolve_system_id_uncached(client, cs_url).await?;
    if let Ok(mut w) = meta.system_id.write() {
        crate::backends::bounded_cache_insert(
            &mut *w,
            cs_url.to_owned(),
            id.clone(),
            super::PG_META_CACHE_MAX,
        );
    }
    Ok(id)
}

async fn resolve_system_id_uncached(
    client: &super::PgClient,
    cs_url: &str,
) -> Result<Option<String>, HtsError> {
    let sql = format!(
        "SELECT id FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let row = client
        .cq_opt(&sql, &[&cs_url])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
    Ok(row.map(|r| r.get::<_, String>(0)))
}

/// Validate a code against a `?fhir_vs` implicit ValueSet pattern directly,
/// without materializing the full expansion.
///
/// - `AllConcepts` — O(1) point lookup in the `concepts` table.
/// - `IsA(root)` — recursive CTE walking `concept_hierarchy` downward from
///   `root` to check whether `code` is a descendant-or-self.
async fn validate_fhir_vs(
    client: &super::PgClient,
    meta: &super::PgMeta,
    cs_url: &str,
    pattern: &ImplicitVsPattern,
    code: &str,
    system: Option<&str>,
) -> Result<Option<ExpansionContains>, HtsError> {
    if let Some(sys) = system {
        if sys != cs_url {
            return Ok(None);
        }
    }

    let system_id = match resolve_system_id_pg(client, meta, cs_url).await? {
        Some(id) => id,
        None => {
            return Err(HtsError::NotFound(format!(
                "CodeSystem not found: {cs_url}"
            )));
        }
    };

    match pattern {
        ImplicitVsPattern::AllConcepts => {
            let row = super::query_text_opt(
                client,
                "SELECT code, display FROM concepts \
                 WHERE system_id = $1 AND code = $2",
                &[&system_id, &code],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

            Ok(row.map(|r| ExpansionContains {
                system: cs_url.to_owned(),
                version: None,
                code: r.get::<_, String>(0),
                display: r.get::<_, Option<String>>(1),
                is_abstract: None,
                inactive: None,
                designations: vec![],
                properties: vec![],
                extensions: vec![],
                contains: vec![],
            }))
        }
        ImplicitVsPattern::IsA(root_code) | ImplicitVsPattern::DescendantOf(root_code) => {
            if matches!(pattern, ImplicitVsPattern::DescendantOf(_)) && code == root_code {
                return Ok(None);
            }
            // Closure-table fast path: a single PK lookup decides membership.
            // Same assumption as `pg_filter_is_a` — closure is built by the
            // time we serve requests.
            let is_member: bool = client
                .cq_one(
                    "SELECT EXISTS(
                         SELECT 1 FROM concept_closure
                          WHERE system_id = $1
                            AND ancestor_code = $2
                            AND descendant_code = $3
                     )",
                    &[&system_id, &root_code, &code],
                )
                .await
                .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                .get(0);

            if !is_member {
                return Ok(None);
            }

            let display: Option<String> = client
                .cq_opt(
                    "SELECT display FROM concepts WHERE system_id = $1 AND code = $2",
                    &[&system_id, &code],
                )
                .await
                .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                .and_then(|r| r.get::<_, Option<String>>(0));

            Ok(Some(ExpansionContains {
                system: cs_url.to_owned(),
                version: None,
                code: code.to_owned(),
                display,
                is_abstract: None,
                inactive: None,
                designations: vec![],
                properties: vec![],
                extensions: vec![],
                contains: vec![],
            }))
        }
        ImplicitVsPattern::Ecl(_) | ImplicitVsPattern::Refset(_) => {
            let expr = match pattern {
                ImplicitVsPattern::Ecl(e) => e.clone(),
                ImplicitVsPattern::Refset(id) => format!("^ {id}"),
                _ => unreachable!(),
            };
            // One membership test, not a full evaluation.
            let hit =
                crate::ecl::filter_candidates_pg(client, &system_id, &expr, &[code.to_owned()])
                    .await?;
            if hit.is_empty() {
                return Ok(None);
            }
            Box::pin(validate_fhir_vs(
                client,
                meta,
                cs_url,
                &ImplicitVsPattern::AllConcepts,
                code,
                system,
            ))
            .await
        }
    }
}

// ── CodeSystem / ValueSet metadata helpers ─────────────────────────────────────

/// Highest stored ValueSet version for a URL, used to format `url|version`
/// in IG-spec not-found messages.
async fn lookup_value_set_version(
    client: &super::PgClient,
    meta: &super::PgMeta,
    url: &str,
) -> Option<String> {
    super::memo(&meta.vs_version, url.to_owned(), async {
        let sql = format!(
            "SELECT version FROM value_sets WHERE url = $1 ORDER BY {} LIMIT 1",
            crate::backends::vs_precedence_order_by("value_sets")
        );
        client
            .cq_opt(&sql, &[&url])
            .await
            .ok()
            .flatten()
            .and_then(|r| r.get::<_, Option<String>>(0))
    })
    .await
}

/// Highest stored CodeSystem version for a URL.
/// Look up the display for a code in a CodeSystem, optionally pinned to a
/// specific version. When `version` is None, falls back to the highest
/// stored version. Returns None when the code isn't present in any version
/// of the system.
async fn pg_lookup_cs_display(
    client: &super::PgClient,
    system_url: &str,
    version: Option<&str>,
    code: &str,
) -> Option<String> {
    let row = match version {
        Some(v) => client
            .cq_opt(
                "SELECT c.display FROM concepts c
                   JOIN code_systems s ON s.id = c.system_id
                  WHERE s.url = $1 AND s.version = $2 AND c.code = $3",
                &[&system_url, &v, &code],
            )
            .await
            .ok()
            .flatten(),
        None => client
            .cq_opt(
                &format!(
                    "SELECT c.display FROM concepts c \
                     JOIN code_systems s ON s.id = c.system_id \
                     WHERE s.url = $1 AND c.code = $2 \
                     ORDER BY {} LIMIT 1",
                    crate::backends::cs_precedence_order_by("s")
                ),
                &[&system_url, &code],
            )
            .await
            .ok()
            .flatten(),
    }?;
    row.get::<_, Option<String>>(0)
}

pub(super) async fn cs_version_for_msg(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
) -> Option<String> {
    super::memo(&meta.cs_version, system_url.to_owned(), async {
        let sql = format!(
            "SELECT version FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        client
            .cq_opt(&sql, &[&system_url])
            .await
            .ok()
            .flatten()
            .and_then(|r| r.get::<_, Option<String>>(0))
    })
    .await
}

/// Look up the `content` column for a stored CodeSystem URL. `Some("fragment")`
/// drives the `UNKNOWN_CODE_IN_FRAGMENT` warning shape in
/// `finish_validate_code_response`.
pub(super) async fn cs_content_for_url(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
) -> Option<String> {
    super::memo(&meta.cs_content, system_url.to_owned(), async {
        let sql = format!(
            "SELECT content FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        client
            .cq_opt(&sql, &[&system_url])
            .await
            .ok()
            .flatten()
            .and_then(|r| r.get::<_, Option<String>>(0))
    })
    .await
}

/// Returns `true` when the CodeSystem at `system_url` has `caseSensitive: false`
/// explicitly set. The FHIR default (absent) is treated as case-sensitive.
pub(super) async fn cs_is_case_insensitive(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
) -> bool {
    super::memo(&meta.case_insensitive, system_url.to_owned(), async {
        cs_is_case_insensitive_uncached(client, system_url).await
    })
    .await
}

async fn cs_is_case_insensitive_uncached(client: &super::PgClient, system_url: &str) -> bool {
    let sql = format!(
        "SELECT (resource_json->>'caseSensitive') FROM code_systems \
         WHERE url = $1 ORDER BY {} LIMIT 1",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let row = match client.cq_opt(&sql, &[&system_url]).await {
        Ok(r) => r,
        Err(_) => return false,
    };
    matches!(
        row.and_then(|r| r.get::<_, Option<String>>(0)),
        Some(s) if s.eq_ignore_ascii_case("false")
    )
}

/// `true` when the code exists in the named CodeSystem (any version).
async fn is_code_in_cs(client: &super::PgClient, system_url: &str, code: &str) -> bool {
    super::query_text_opt(
        client,
        "SELECT EXISTS(
             SELECT 1 FROM concepts c
             JOIN code_systems s ON s.id = c.system_id
             WHERE s.url = $1 AND c.code = $2
         )",
        &[&system_url, &code],
    )
    .await
    .ok()
    .flatten()
    .is_some_and(|r| r.get::<_, bool>(0))
}

/// The code as `system_url` spells it when that code system declares
/// `caseSensitive: false` and holds `code` in another case.
async fn code_in_cs_any_case(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    code: &str,
) -> Option<String> {
    if !cs_is_case_insensitive(client, meta, system_url).await {
        return None;
    }
    super::query_text_opt(
        client,
        "SELECT c.code FROM concepts c
         JOIN code_systems s ON s.id = c.system_id
         WHERE s.url = $1 AND lower(c.code) = lower($2)
         LIMIT 1",
        &[&system_url, &code],
    )
    .await
    .ok()
    .flatten()
    .map(|r| r.get::<_, String>(0))
}

/// Like [`is_code_in_cs`] but scoped to a specific stored CS version.
async fn is_code_in_cs_at_version(
    client: &super::PgClient,
    system_url: &str,
    version: &str,
    code: &str,
) -> bool {
    client
        .cq_one(
            "SELECT EXISTS(
                 SELECT 1 FROM concepts c
                 JOIN code_systems s ON s.id = c.system_id
                 WHERE s.url = $1 AND s.version = $2 AND c.code = $3
             )",
            &[&system_url, &version, &code],
        )
        .await
        .map(|r| r.get::<_, bool>(0))
        .unwrap_or(false)
}

/// Returns true when the (system_url, version) pair is stored as a CS row.
async fn cs_version_exists(client: &super::PgClient, system_url: &str, version: &str) -> bool {
    client
        .cq_one(
            "SELECT EXISTS(SELECT 1 FROM code_systems WHERE url = $1 AND version = $2)",
            &[&system_url, &version],
        )
        .await
        .map(|r| r.get::<_, bool>(0))
        .unwrap_or(false)
}

/// Returns the local property codes that map to the FHIR-canonical
/// `<canonical>` URI for the given CodeSystem URL. Always includes
/// `<canonical>` itself plus any locally-renamed aliases declared on the
/// CodeSystem `property[]` array (e.g. `not-selectable` aliased to
/// `notSelectable` via `uri: http://hl7.org/fhir/concept-properties#notSelectable`).
///
/// Mirrors `sqlite/code_system.rs:1599`. Tx-ecosystem fixtures rename these
/// properties locally and the FHIR spec allows it — queries hardcoded to the
/// canonical name miss those concepts.
pub(super) async fn cs_property_local_codes(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    canonical: &str,
) -> Vec<String> {
    let key = (system_url.to_owned(), canonical.to_owned());
    let codes = super::memo(&meta.prop_codes, key, async {
        Arc::new(cs_property_local_codes_uncached(client, system_url, canonical, false).await)
    })
    .await;
    (*codes).clone()
}

/// The local codes of `notSelectable`: as [`cs_property_local_codes`], but
/// without the canonical code itself when the CodeSystem binds that code to
/// another property (`uri`), as one declared for `…#notSelectableX`.
pub(super) async fn cs_abstract_property_codes(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
) -> Vec<String> {
    let key = (system_url.to_owned(), "notSelectable#bound".to_owned());
    let codes = super::memo(&meta.prop_codes, key, async {
        Arc::new(cs_property_local_codes_uncached(client, system_url, "notSelectable", true).await)
    })
    .await;
    (*codes).clone()
}

async fn cs_property_local_codes_uncached(
    client: &super::PgClient,
    system_url: &str,
    canonical: &str,
    strict: bool,
) -> Vec<String> {
    let mut codes: Vec<String> = vec![canonical.to_string()];
    let sql = format!(
        "SELECT resource_json FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let row = match client.cq_opt(&sql, &[&system_url]).await {
        Ok(Some(r)) => r,
        _ => return codes,
    };
    let Some(v) = row.get::<_, Option<serde_json::Value>>(0) else {
        return codes;
    };
    let suffix = format!("#{canonical}");
    if let Some(props) = v.get("property").and_then(|p| p.as_array()) {
        for p in props {
            let uri = p.get("uri").and_then(|u| u.as_str()).unwrap_or("");
            // The code bound to another concept property (its `uri` names
            // something else) is not the canonical property.
            let code = p.get("code").and_then(|c| c.as_str());
            if strict
                && code == Some(canonical)
                && !uri.is_empty()
                && !uri.ends_with(&suffix)
                && uri != canonical
            {
                codes.retain(|c| c != canonical);
            }
            if uri.ends_with(&suffix) || uri == canonical {
                if let Some(local_code) = p.get("code").and_then(|c| c.as_str()) {
                    if !codes.iter().any(|c| c == local_code) {
                        codes.push(local_code.to_string());
                    }
                }
            }
        }
    }
    codes
}

/// `true` when the concept is flagged inactive in the underlying CodeSystem.
///
/// Honours both the canonical `status` property (value in {retired, inactive})
/// AND the FHIR `inactive` boolean property, including locally-renamed
/// aliases resolved via [`cs_property_local_codes`]. `deprecated` codes are
/// intentionally excluded: per the FHIR concept-properties IG, deprecated
/// codes are discouraged but still active (the `deprecated/` test group
/// relies on this — deprecated codes survive `activeOnly=true` filtering).
pub(super) async fn is_concept_inactive(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    code: &str,
) -> bool {
    let key = (0u8, system_url.to_owned(), code.to_owned());
    super::memo(&meta.concept_flags, key, async {
        is_concept_inactive_uncached(client, meta, system_url, code).await
    })
    .await
}

async fn is_concept_inactive_uncached(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    code: &str,
) -> bool {
    let inactive_codes = cs_property_local_codes(client, meta, system_url, "inactive").await;
    let placeholders = (3..=inactive_codes.len() + 2)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT EXISTS(
             SELECT 1 FROM concept_properties cp
             JOIN concepts c ON c.id = cp.concept_id
             JOIN code_systems s ON s.id = c.system_id
             WHERE s.url = $1 AND c.code = $2
               AND (
                   (cp.property = 'status' AND cp.value IN ('retired', 'inactive'))
                OR (cp.property IN ({placeholders}) AND cp.value = 'true')
               )
         )"
    );
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        Vec::with_capacity(inactive_codes.len() + 2);
    params.push(&system_url);
    params.push(&code);
    for c in inactive_codes.iter() {
        params.push(c as &(dyn tokio_postgres::types::ToSql + Sync));
    }
    client
        .query_one(&sql, params.as_slice())
        .await
        .map(|r| r.get::<_, bool>(0))
        .unwrap_or(false)
}

/// `true` when the concept is flagged abstract (`notSelectable`) in the
/// underlying CodeSystem. Resolves locally-renamed aliases via
/// [`cs_property_local_codes`] (e.g. `not-selectable` with a hyphen, as
/// several tx-ecosystem fixtures use).
pub(super) async fn is_concept_abstract(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    code: &str,
) -> bool {
    let key = (1u8, system_url.to_owned(), code.to_owned());
    super::memo(&meta.concept_flags, key, async {
        is_concept_abstract_uncached(client, meta, system_url, code).await
    })
    .await
}

async fn is_concept_abstract_uncached(
    client: &super::PgClient,
    meta: &super::PgMeta,
    system_url: &str,
    code: &str,
) -> bool {
    let abstract_codes = cs_abstract_property_codes(client, meta, system_url).await;
    let placeholders = (3..=abstract_codes.len() + 2)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT EXISTS(
             SELECT 1 FROM concept_properties cp
             JOIN concepts c ON c.id = cp.concept_id
             JOIN code_systems s ON s.id = c.system_id
             WHERE s.url = $1 AND c.code = $2
               AND cp.property IN ({placeholders})
               AND cp.value = 'true'
         )"
    );
    let mut params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        Vec::with_capacity(abstract_codes.len() + 2);
    params.push(&system_url);
    params.push(&code);
    for c in abstract_codes.iter() {
        params.push(c as &(dyn tokio_postgres::types::ToSql + Sync));
    }
    client
        .query_one(&sql, params.as_slice())
        .await
        .map(|r| r.get::<_, bool>(0))
        .unwrap_or(false)
}

// ── Version-mismatch detection ────────────────────────────────────────────────
//
// Ported from `crates/hts/src/backends/sqlite/value_set.rs` lines 6362–6896.
// The two entry points are [`detect_cs_version_mismatch`] (caller pinned a
// version) and [`detect_vs_pin_unknown`] (caller did not pin a version but the
// VS compose did). IG fixtures match the message text byte-for-byte, so the
// strings and message_ids here must stay aligned with the SQLite source.

/// Returns all non-null stored versions for a CS URL, sorted ascending for
/// display in "Valid versions: X or Y" messages.
async fn cs_all_stored_versions(client: &super::PgClient, system_url: &str) -> Vec<String> {
    let rows = match client
        .cq(
            "SELECT version FROM code_systems \
             WHERE url = $1 AND version IS NOT NULL \
             ORDER BY COALESCE(version, '') ASC",
            &[&system_url],
        )
        .await
    {
        Ok(r) => r,
        Err(_) => return vec![],
    };
    rows.into_iter()
        .filter_map(|r| r.get::<_, Option<String>>(0))
        .collect()
}

/// Format a list of versions as "X", "X or Y", or "X, Y or Z".
fn format_valid_versions_msg(versions: &[String]) -> String {
    match versions {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} or {second}"),
        _ => {
            let (last, rest) = versions.split_last().unwrap();
            format!("{} or {}", rest.join(", "), last)
        }
    }
}

/// Return `Some(pin)` where `pin` is the version string (or `None` for a
/// versionless include) when `system_url` appears in `compose.include[]`.
/// Returns `None` when the system is not found in any include.
fn vs_pinned_include_version(compose_json: &str, system_url: &str) -> Option<Option<String>> {
    let compose: serde_json::Value = serde_json::from_str(compose_json).ok()?;
    let includes = compose.get("include")?.as_array()?;
    for inc in includes {
        if inc.get("system").and_then(|v| v.as_str()) == Some(system_url) {
            let ver = inc
                .get("version")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            return Some(ver);
        }
    }
    None
}

/// Returns *all* `compose.include[].version` entries that target `system_url`.
/// Used to detect the "overload" pattern where one VS includes multiple
/// versions of the same CodeSystem — in that case a request whose version
/// matches *any* included pin is acceptable, not just the first one.
///
/// Returns `Some(vec)` with one entry per matching include (`Some(version)` for
/// pinned includes, `None` for versionless includes). Returns `None` when no
/// include targets the given system at all.
fn vs_all_pinned_include_versions(
    compose_json: &str,
    system_url: &str,
) -> Option<Vec<Option<String>>> {
    let compose: serde_json::Value = serde_json::from_str(compose_json).ok()?;
    let includes = compose.get("include")?.as_array()?;
    let mut hits: Vec<Option<String>> = Vec::new();
    for inc in includes {
        if inc.get("system").and_then(|v| v.as_str()) == Some(system_url) {
            let ver = inc
                .get("version")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            hits.push(ver);
        }
    }
    if hits.is_empty() { None } else { Some(hits) }
}

/// Resolve a version string against a set of `(id, version)` candidate pairs.
/// Returns the matched full version string, or `None` when no candidate matches.
///
/// Rules:
/// - Explicit `.x` wildcards or bare "x" → pattern matching.
/// - Dot-containing versions ("1.0", "1.0.0") → prefix/pattern matching so
///   "1.0" resolves to the best "1.0.x" stored version.
/// - Single-integer versions ("1", "2") with no dot → EXACT match only.
///   These are not resolved via prefix expansion because the IG test fixtures
///   treat bare "1" as a distinct unrecognised version (producing
///   UNKNOWN_CODESYSTEM_VERSION), not as an alias for "1.x.x".
fn resolve_ver_against_candidates(
    candidates: &[(String, Option<String>)],
    ver: &str,
) -> Option<String> {
    // A SNOMED CT edition URI names a stored release (see `snomed_version`).
    if crate::operations::snomed_version::parse_version_uri(ver).is_some() {
        let stored: Vec<String> = candidates.iter().filter_map(|(_, v)| v.clone()).collect();
        if let Some(mapped) = crate::operations::snomed_version::map_version(ver, &stored) {
            return Some(mapped);
        }
    }
    if ver.contains(".x") || ver == "x" || ver.contains('.') {
        // Pattern/prefix matching: "1.0" → highest "1.0.x", "1.x" → highest "1.y.z".
        // Reuses the same matcher the compose-resolution helper above uses.
        compose_select_version(candidates, ver).and_then(|(_, v)| v)
    } else {
        // Single-segment or non-semver: EXACT match only
        candidates
            .iter()
            .find(|(_, v)| v.as_deref() == Some(ver))
            .and_then(|(_, v)| v.clone())
    }
}

/// Returns true if `version` satisfies the wildcard `pattern`.
/// "1.x" matches "1.0.0", "1.2.0", etc. "1.0.x" matches "1.0.0", "1.0.1".
/// "1.x.x" matches "1.0.0", "1.2.3", etc. (segment-wise: each "x" is any segment).
fn version_satisfies_wildcard(version: &str, pattern: &str) -> bool {
    if pattern == "x" {
        return true;
    }
    // Segment-wise comparison: each pattern segment of "x" matches any version segment.
    // A trailing "x" segment also matches "any number of remaining segments" (greedy).
    let pat_segs: Vec<&str> = pattern.split('.').collect();
    let ver_segs: Vec<&str> = version.split('.').collect();

    // If the pattern ends in "x", it can absorb extra version segments.
    // Otherwise segment counts must match exactly.
    let ends_with_x = pat_segs.last().is_some_and(|s| *s == "x");
    if !ends_with_x && pat_segs.len() != ver_segs.len() {
        return false;
    }
    if ends_with_x && ver_segs.len() < pat_segs.len() - 1 {
        return false;
    }

    for (i, ps) in pat_segs.iter().enumerate() {
        if *ps == "x" {
            // matches any version segment (or "absorbs" trailing if last)
            continue;
        }
        match ver_segs.get(i) {
            Some(vs) if vs == ps => {}
            _ => return false,
        }
    }
    true
}

/// Check whether `req_ver` (caller-supplied CS version) conflicts with what is
/// stored in the DB or pinned in the VS compose.
///
/// Returns `Some((issues, caused_by, echo_version))` when a mismatch is detected:
/// - issues: validation issues to report
/// - caused_by: `Some(url|ver)` canonical for the `x-caused-by-unknown-system`
///   parameter (only when the requested version is missing from the DB).
/// - echo_version: the CS version to echo in the response `version` parameter.
///
/// Returns `None` when there is no mismatch (caller should proceed normally).
pub(super) async fn detect_cs_version_mismatch(
    client: &super::PgClient,
    system_url: &str,
    req_ver: &str,
    compose_json: Option<&str>,
    vs_version: Option<&str>,
    version_loc: &str,
    system_loc: &str,
) -> Option<(
    Vec<crate::types::ValidationIssue>,
    Option<String>,
    Option<String>,
)> {
    // Candidate (id, version) list in precedence order, so the first entry is the
    // row the server would RESOLVE — not merely the highest version string. The
    // reported version must name the row validation actually ran against.
    let sql = format!(
        "SELECT id, version FROM code_systems WHERE url = $1 ORDER BY {}",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let rows = client.cq(&sql, &[&system_url]).await.ok()?;
    let candidates: Vec<(String, Option<String>)> = rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect();

    if candidates.is_empty() {
        return None; // CS not in DB — handled by the not-found path elsewhere
    }

    // Resolve req_ver (handles short-forms like "1.0" → "1.0.0")
    let resolved_req = resolve_ver_against_candidates(&candidates, req_ver);

    // Parse compose to find include pin for this system. A VS may pin the
    // same system to multiple versions (the "overload" pattern). When the
    // requested version matches *any* of those pins, there is no mismatch.
    let all_include_pins: Option<Vec<Option<String>>> =
        compose_json.and_then(|cj| vs_all_pinned_include_versions(cj, system_url));
    let include_pin: Option<Option<String>> =
        compose_json.and_then(|cj| vs_pinned_include_version(cj, system_url));

    // Highest stored version (for use in warning text when req_ver is missing)
    let actual_ver: Option<String> = candidates.iter().find_map(|(_, v)| v.clone());

    if resolved_req.is_none() {
        // req_ver does not match any stored CS version → UNKNOWN_CODESYSTEM_VERSION
        let all_versions = cs_all_stored_versions(client, system_url).await;
        let valid_str = format_valid_versions_msg(&all_versions);
        let error_text = format!(
            "A definition for CodeSystem '{system_url}' version '{req_ver}' could not be found, \
             so the code cannot be validated. Valid versions: {valid_str}"
        );

        // Optionally supplement with a VALUESET_VALUE_MISMATCH when a VS include
        // provides context about which version was expected.
        // - VS pins a specific (known) version that differs → VALUESET_VALUE_MISMATCH (error)
        // - VS is versionless (effective = latest) and latest differs → VALUESET_VALUE_MISMATCH_DEFAULT (warning)
        // - No VS context → no supplement
        let extra: Option<(String, &str, &str)> = match include_pin.as_ref() {
            Some(Some(inc_ver)) => Some((
                format!(
                    "The code system '{system_url}' version '{inc_ver}' in the ValueSet include \
                     is different to the one in the value ('{req_ver}')"
                ),
                "VALUESET_VALUE_MISMATCH",
                "error",
            )),
            Some(None) => {
                let latest = actual_ver.as_deref().unwrap_or(req_ver);
                Some((
                    format!(
                        "The code system '{system_url}' version '{latest}' for the versionless \
                         include in the ValueSet include is different to the one in the value ('{req_ver}')"
                    ),
                    "VALUESET_VALUE_MISMATCH_DEFAULT",
                    "warning",
                ))
            }
            // No VS context — just UNKNOWN_CODESYSTEM_VERSION, no mismatch supplement.
            None => None,
        };

        // Echo version: use the VS-pinned resolved version when available,
        // otherwise use the highest stored version.
        let echo_version: Option<String> = match include_pin.as_ref() {
            Some(Some(inc_ver)) => {
                resolve_ver_against_candidates(&candidates, inc_ver).or_else(|| actual_ver.clone())
            }
            _ => actual_ver.clone(),
        };

        let unknown_issue = crate::types::ValidationIssue {
            severity: "error".into(),
            fhir_code: "not-found".into(),
            tx_code: "not-found".into(),
            text: error_text,
            expression: Some(system_loc.into()),
            location: Some(system_loc.into()),
            message_id: Some("UNKNOWN_CODESYSTEM_VERSION".into()),
        };
        // Order: VALUESET_VALUE_MISMATCH (error) before UNKNOWN when present as error;
        //        UNKNOWN before VALUESET_VALUE_MISMATCH_DEFAULT (warning).
        let issues = match extra {
            Some((mismatch_text, mismatch_id, "error")) => {
                vec![
                    crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "invalid".into(),
                        tx_code: "vs-invalid".into(),
                        text: mismatch_text,
                        expression: Some(version_loc.into()),
                        location: Some(version_loc.into()),
                        message_id: Some(mismatch_id.into()),
                    },
                    unknown_issue,
                ]
            }
            Some((warn_text, warn_id, warn_sev)) => {
                vec![
                    unknown_issue,
                    crate::types::ValidationIssue {
                        severity: warn_sev.into(),
                        fhir_code: "invalid".into(),
                        tx_code: "vs-invalid".into(),
                        text: warn_text,
                        expression: Some(version_loc.into()),
                        location: Some(version_loc.into()),
                        message_id: Some(warn_id.into()),
                    },
                ]
            }
            None => vec![unknown_issue],
        };
        let caused_by = Some(format!("{system_url}|{req_ver}"));
        return Some((issues, caused_by, echo_version));
    }

    let req_full = resolved_req.as_deref().unwrap_or(req_ver);

    // "Overload" pattern: when the VS pins the same system to multiple
    // versions, accept the request if it matches *any* of those pins. Without
    // this short-circuit, the legacy single-pin code below picks the first
    // include and emits a spurious VALUESET_VALUE_MISMATCH for callers whose
    // version matches a later include.
    if let Some(pins) = all_include_pins.as_ref() {
        if pins.len() > 1 {
            let any_match = pins.iter().any(|p| match p {
                Some(v) if v.contains(".x") || v == "x" => version_satisfies_wildcard(req_full, v),
                Some(v) => resolve_ver_against_candidates(&candidates, v)
                    .map(|rv| rv == req_full)
                    .unwrap_or_else(|| v == req_full),
                // Versionless include: the effective version is the latest
                // stored, which we'll have already accepted as `req_full`
                // when it matches; otherwise flag below.
                None => actual_ver.as_deref() == Some(req_full),
            });
            if any_match {
                return None;
            }
        }
    }

    // req_ver exists in the CS. Check if the VS include pins a conflicting version.
    match include_pin {
        Some(Some(ref inc_ver)) => {
            // When inc_ver is a wildcard pattern (e.g. "1.x"), check whether
            // req_full satisfies it. If so, no mismatch — "1.0.0" matches "1.x".
            if inc_ver.contains(".x") || inc_ver.as_str() == "x" {
                if version_satisfies_wildcard(req_full, inc_ver.as_str()) {
                    return None;
                }
            }

            let resolved_inc = resolve_ver_against_candidates(&candidates, inc_ver);
            let inc_full = resolved_inc.as_deref().unwrap_or(inc_ver.as_str());
            if inc_full != req_full {
                let mismatch_text = format!(
                    "The code system '{system_url}' version '{inc_full}' in the ValueSet include \
                     is different to the one in the value ('{req_full}')"
                );
                // When the VS pin itself doesn't exist in the DB, add UNKNOWN for
                // the pin version (e.g. VS include has version "1" but only "1.0.0"
                // and "1.2.0" are stored).
                if resolved_inc.is_none() {
                    let all_versions = cs_all_stored_versions(client, system_url).await;
                    let valid_str = format_valid_versions_msg(&all_versions);
                    let unknown_text = format!(
                        "A definition for CodeSystem '{system_url}' version '{inc_ver}' could not \
                         be found, so the code cannot be validated. Valid versions: {valid_str}"
                    );
                    let issues = vec![
                        crate::types::ValidationIssue {
                            severity: "error".into(),
                            fhir_code: "invalid".into(),
                            tx_code: "vs-invalid".into(),
                            text: mismatch_text,
                            expression: Some(version_loc.into()),
                            location: Some(version_loc.into()),
                            message_id: Some("VALUESET_VALUE_MISMATCH".into()),
                        },
                        crate::types::ValidationIssue {
                            severity: "error".into(),
                            fhir_code: "not-found".into(),
                            tx_code: "not-found".into(),
                            text: unknown_text,
                            expression: Some(system_loc.into()),
                            location: Some(system_loc.into()),
                            message_id: Some("UNKNOWN_CODESYSTEM_VERSION".into()),
                        },
                    ];
                    let caused_by = Some(format!("{system_url}|{inc_ver}"));
                    // Echo req_full (the code's existing version) when pin doesn't exist.
                    return Some((issues, caused_by, Some(req_full.to_string())));
                }
                // Both versions exist but differ → VALUESET_VALUE_MISMATCH only.
                let issues = vec![crate::types::ValidationIssue {
                    severity: "error".into(),
                    fhir_code: "invalid".into(),
                    tx_code: "vs-invalid".into(),
                    text: mismatch_text,
                    expression: Some(version_loc.into()),
                    location: Some(version_loc.into()),
                    message_id: Some("VALUESET_VALUE_MISMATCH".into()),
                }];
                // Echo inc_full (the VS-pinned version), not the requested version.
                return Some((issues, None, Some(inc_full.to_string())));
            }
        }
        Some(None) => {
            // Versionless VS include: the effective CS version is the latest stored.
            // When the caller requested a different (but existing) version, emit
            // VALUESET_VALUE_MISMATCH (error) — same form as a pinned-version conflict.
            //
            // Exception: when the VS itself carries a wildcard version (e.g. "1.x")
            // and req_full satisfies it (e.g. "1.0.0" satisfies "1.x"), no mismatch.
            if let Some(vs_ver) = vs_version {
                if (vs_ver.contains(".x") || vs_ver == "x")
                    && version_satisfies_wildcard(req_full, vs_ver)
                {
                    return None;
                }
            }
            let latest = actual_ver.as_deref().unwrap_or(req_ver);
            if latest != req_full {
                let mismatch_text = format!(
                    "The code system '{system_url}' version '{latest}' in the ValueSet include \
                     is different to the one in the value ('{req_full}')"
                );
                let issues = vec![crate::types::ValidationIssue {
                    severity: "error".into(),
                    fhir_code: "invalid".into(),
                    tx_code: "vs-invalid".into(),
                    text: mismatch_text,
                    expression: Some(version_loc.into()),
                    location: Some(version_loc.into()),
                    message_id: Some("VALUESET_VALUE_MISMATCH".into()),
                }];
                // Echo the stored version (latest), not the requested version.
                return Some((issues, None, actual_ver.clone()));
            }
        }
        None => {} // No VS context — req_ver was found, no mismatch to report.
    }

    None // No mismatch detected
}

/// When the caller provides **no** version, check whether the VS include pins
/// a version that doesn't exist in the DB.  Emits `UNKNOWN_CODESYSTEM_VERSION`
/// (with `x-caused-by-unknown-system`) when the pin can't be resolved.
///
/// Returns `None` when there is no issue (versionless include, pin resolves
/// OK, or no VS compose context).
async fn detect_vs_pin_unknown(
    client: &super::PgClient,
    system_url: &str,
    compose_json: Option<&str>,
    system_loc: &str,
) -> Option<(
    Vec<crate::types::ValidationIssue>,
    Option<String>,
    Option<String>,
)> {
    let inc_ver = compose_json
        .and_then(|cj| vs_pinned_include_version(cj, system_url))
        .and_then(|pin| pin)?; // only when the include has an explicit version

    // Build candidates for resolution
    let sql = format!(
        "SELECT id, version FROM code_systems WHERE url = $1 ORDER BY {}",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let rows = client.cq(&sql, &[&system_url]).await.ok()?;
    let candidates: Vec<(String, Option<String>)> = rows
        .into_iter()
        .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
        .collect();

    if candidates.is_empty() {
        return None;
    }

    // If the pin resolves to a stored version, there is no issue.
    if resolve_ver_against_candidates(&candidates, &inc_ver).is_some() {
        return None;
    }

    // Pin doesn't exist → report it as unknown.
    let all_versions = cs_all_stored_versions(client, system_url).await;
    let valid_str = format_valid_versions_msg(&all_versions);
    let error_text = format!(
        "A definition for CodeSystem '{system_url}' version '{inc_ver}' could not be found, \
         so the code cannot be validated. Valid versions: {valid_str}"
    );
    let issues = vec![crate::types::ValidationIssue {
        severity: "error".into(),
        fhir_code: "not-found".into(),
        tx_code: "not-found".into(),
        text: error_text,
        expression: Some(system_loc.into()),
        location: Some(system_loc.into()),
        message_id: Some("UNKNOWN_CODESYSTEM_VERSION".into()),
    }];
    let caused_by = Some(format!("{system_url}|{inc_ver}"));
    // Echo the highest stored version when pin doesn't exist.
    let echo_version = candidates.iter().find_map(|(_, v)| v.clone());
    Some((issues, caused_by, echo_version))
}

// ── Response builder ──────────────────────────────────────────────────────────

// Keep all message-format inputs explicit so the IG-fixture text strings are
// composed in one place — mirrors the SQLite helper at
// `sqlite/value_set.rs:6977`. Pure function, no I/O.
//
// `is_inactive_in_underlying_cs` is set when the code is NOT in the expansion
// (`found.is_none()`) but IS present in the underlying CodeSystem with an
// inactive status. The IG fixtures (e.g. `inactive/validate-inactive-2a`)
// expect three additional issues in that case: a business-rule "...is valid
// but is not active" error, the not-in-vs error, and a code-comment "...has a
// status of inactive..." warning.
//
// `code_unknown_in_cs` is the union signal: true when the code is unknown
// either anywhere in the underlying CS or only at the requested version.
// `code_unknown_at_version_only` is true when the code DOES exist in the CS
// (just not at the caller's pinned version) — in that case the IG fixtures
// still echo `system` and `version` (without `display`).
#[allow(clippy::too_many_arguments)]
fn finish_validate_code_response(
    found: Option<ExpansionContains>,
    code: &str,
    url: &str,
    expected_display: Option<&str>,
    system_for_msg: Option<&str>,
    is_abstract: bool,
    is_inactive: bool,
    vs_version: Option<&str>,
    is_inactive_in_underlying_cs: bool,
    inactive_excluded_by_vs: bool,
    code_unknown_in_cs: bool,
    code_unknown_at_version_only: bool,
    cs_version_for_msg: Option<&str>,
    req_version_hint: Option<&str>,
    lenient_display: bool,
    cs_content: Option<&str>,
    cs_display_lookup: Option<&str>,
    normalized_code: Option<&str>,
) -> Result<ValidateCodeResponse, HtsError> {
    let qualifier_version: Option<&str> = if found.is_none() {
        req_version_hint.filter(|v| !v.is_empty() && !v.contains(".x") && *v != "x")
    } else {
        None
    };
    let qualified = match (system_for_msg, qualifier_version) {
        (Some(s), Some(v)) => format!("{s}|{v}#{code}"),
        (Some(s), None) => format!("{s}#{code}"),
        (None, _) => code.to_string(),
    };
    let qualified_with_display = match (system_for_msg, expected_display, qualifier_version) {
        (Some(s), Some(d), Some(v)) => format!("{s}|{v}#{code} ('{d}')"),
        (Some(s), Some(d), None) => format!("{s}#{code} ('{d}')"),
        _ => qualified.clone(),
    };
    let url_with_version = match vs_version {
        Some(v) => format!("{url}|{v}"),
        None => url.to_string(),
    };
    let mut issues: Vec<crate::types::ValidationIssue> = Vec::new();
    match found {
        None => {
            // Fragment short-circuit: unknown code in a fragment CS becomes a
            // single warning (result=true) per IG `fragment/validation-*-bad-code`.
            if crate::types::may_hold_unlisted_codes(cs_content, system_for_msg)
                && code_unknown_in_cs
            {
                if let Some(sys) = system_for_msg {
                    let cs_text = match cs_version_for_msg {
                        Some(v) => format!(
                            "Unknown Code '{code}' in the CodeSystem '{sys}' version '{v}' - note that the code system is labeled as a fragment, so the code may be valid in some other fragment"
                        ),
                        None => format!(
                            "Unknown Code '{code}' in the CodeSystem '{sys}' - note that the code system is labeled as a fragment, so the code may be valid in some other fragment"
                        ),
                    };
                    return Ok(ValidateCodeResponse {
                        result: true,
                        message: None,
                        display: None,
                        system: Some(sys.to_string()),
                        cs_version: cs_version_for_msg.map(|s| s.to_string()),
                        inactive: None,
                        issues: vec![crate::types::ValidationIssue {
                            severity: "warning".into(),
                            fhir_code: "code-invalid".into(),
                            tx_code: "invalid-code".into(),
                            text: cs_text,
                            expression: Some("Coding.code".into()),
                            location: Some("Coding.code".into()),
                            message_id: Some("UNKNOWN_CODE_IN_FRAGMENT".into()),
                        }],
                        caused_by_unknown_system: None,
                        concept_status: None,
                        normalized_code: None,
                    });
                }
            }
            let not_in_vs_text = format!(
                "The provided code '{qualified_with_display}' is not in the value set '{url_with_version}'"
            );
            // Code is valid in underlying CS but inactive, and the VS filtered
            // it out — emit the business-rule "valid but not active" error.
            if is_inactive_in_underlying_cs && inactive_excluded_by_vs {
                issues.push(crate::types::ValidationIssue {
                    severity: "error".into(),
                    fhir_code: "business-rule".into(),
                    tx_code: "code-rule".into(),
                    text: format!("The concept '{code}' is valid but is not active"),
                    expression: Some("Coding.code".into()),
                    location: None,
                    message_id: Some("STATUS_CODE_WARNING_CODE".into()),
                });
            }
            issues.push(crate::types::ValidationIssue {
                severity: "error".into(),
                fhir_code: "code-invalid".into(),
                tx_code: "not-in-vs".into(),
                text: not_in_vs_text.clone(),
                expression: Some("Coding.code".into()),
                location: None,
                message_id: Some("None_of_the_provided_codes_are_in_the_value_set_one".into()),
            });
            // Companion issue when the code is not in the underlying CS at all
            // but the CS itself is loaded.
            // A versionless CodeSystem is still a loaded one: report the code
            // as unknown unless the CodeSystem is only a `not-present` stub.
            let cs_known = cs_content.is_some_and(|c| c != "not-present");
            if code_unknown_in_cs && (cs_version_for_msg.is_some() || cs_known) {
                if let Some(sys) = system_for_msg {
                    let cs_text = match cs_version_for_msg {
                        Some(v) => {
                            format!("Unknown code '{code}' in the CodeSystem '{sys}' version '{v}'")
                        }
                        None => format!("Unknown code '{code}' in the CodeSystem '{sys}'"),
                    };
                    issues.push(crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "code-invalid".into(),
                        tx_code: "invalid-code".into(),
                        text: cs_text,
                        expression: Some("Coding.code".into()),
                        location: None,
                        message_id: Some("Unknown_Code_in_Version".into()),
                    });
                }
            }
            if is_inactive_in_underlying_cs {
                issues.push(crate::types::ValidationIssue {
                    severity: "warning".into(),
                    fhir_code: "business-rule".into(),
                    tx_code: "code-comment".into(),
                    text: format!(
                        "The concept '{code}' has a status of inactive and its use should be reviewed"
                    ),
                    expression: Some("Coding".into()),
                    location: Some("Coding".into()),
                    message_id: Some("INACTIVE_CONCEPT_FOUND".into()),
                });
            }
            let mut texts: Vec<&str> = issues.iter().map(|i| i.text.as_str()).collect();
            texts.sort();
            let message = texts.join("; ");
            let (echo_display, echo_system) = if !code_unknown_in_cs {
                let disp = expected_display
                    .map(str::to_string)
                    .or_else(|| cs_display_lookup.map(str::to_string));
                (disp, system_for_msg.map(str::to_string))
            } else if code_unknown_at_version_only {
                (None, system_for_msg.map(str::to_string))
            } else {
                (None, None)
            };
            Ok(ValidateCodeResponse {
                result: false,
                message: Some(message),
                display: echo_display,
                system: echo_system,
                cs_version: if !code_unknown_in_cs || code_unknown_at_version_only {
                    cs_version_for_msg.map(|s| s.to_string())
                } else {
                    None
                },
                inactive: if is_inactive_in_underlying_cs {
                    Some(true)
                } else {
                    None
                },
                issues,
                caused_by_unknown_system: None,
                concept_status: None,
                normalized_code: None,
            })
        }
        Some(concept) => {
            // Abstract / notSelectable concepts: reject with the IG wording.
            if is_abstract {
                let abstract_text =
                    format!("Code '{qualified}' is abstract, and not allowed in this context");
                let not_in_vs_text = format!(
                    "The provided code '{qualified}' is not in the value set '{url_with_version}'"
                );
                issues.push(crate::types::ValidationIssue {
                    severity: "error".into(),
                    fhir_code: "business-rule".into(),
                    tx_code: "code-rule".into(),
                    text: abstract_text.clone(),
                    expression: Some("Coding.code".into()),
                    location: None,
                    message_id: Some("ABSTRACT_CODE_NOT_ALLOWED".into()),
                });
                issues.push(crate::types::ValidationIssue {
                    severity: "error".into(),
                    fhir_code: "code-invalid".into(),
                    tx_code: "not-in-vs".into(),
                    text: not_in_vs_text,
                    expression: Some("Coding.code".into()),
                    location: None,
                    message_id: Some("None_of_the_provided_codes_are_in_the_value_set_one".into()),
                });
                return Ok(ValidateCodeResponse {
                    result: false,
                    message: Some(abstract_text),
                    display: concept.display,
                    system: None,
                    cs_version: concept
                        .version
                        .or_else(|| cs_version_for_msg.map(|s| s.to_string())),
                    inactive: None,
                    issues,
                    caused_by_unknown_system: None,
                    concept_status: None,
                    normalized_code: None,
                });
            }
            if is_inactive {
                issues.push(crate::types::ValidationIssue {
                    severity: "warning".into(),
                    fhir_code: "business-rule".into(),
                    tx_code: "code-comment".into(),
                    text: format!(
                        "The concept '{code}' has a status of inactive and its use should be reviewed"
                    ),
                    expression: Some("Coding".into()),
                    location: Some("Coding".into()),
                    message_id: Some("INACTIVE_CONCEPT_FOUND".into()),
                });
            }
            // Case-insensitive normalisation note (IG `case/case-coding-insensitive-*`).
            if let Some(canonical) = normalized_code {
                let cs_qualifier: String = match (system_for_msg, cs_version_for_msg) {
                    (Some(s), Some(v)) => format!("{s}|{v}"),
                    (Some(s), None) => s.to_string(),
                    _ => String::new(),
                };
                let text = format!(
                    "The code '{code}' differs from the correct code '{canonical}' by case. Although the code system '{cs_qualifier}' is case insensitive, implementers are strongly encouraged to use the correct case anyway"
                );
                issues.push(crate::types::ValidationIssue {
                    severity: "information".into(),
                    fhir_code: "business-rule".into(),
                    tx_code: "code-rule".into(),
                    text,
                    expression: Some("Coding.code".into()),
                    location: Some("Coding.code".into()),
                    message_id: Some("CODE_CASE_DIFFERENCE".into()),
                });
            }
            let mut display_message: Option<String> = None;
            if let Some(expected) = expected_display {
                if let Some(actual) = concept.display.as_deref() {
                    if !actual.eq_ignore_ascii_case(expected) {
                        let qualified = match system_for_msg {
                            Some(s) => format!("{s}#{code}"),
                            None => code.to_string(),
                        };
                        let text = format!(
                            "Wrong Display Name '{expected}' for {qualified}. Valid display is '{actual}' (en) (for the language(s) '--')"
                        );
                        display_message = Some(text.clone());
                        issues.push(crate::types::ValidationIssue {
                            severity: if lenient_display { "warning" } else { "error" }.into(),
                            fhir_code: "invalid".into(),
                            tx_code: "invalid-display".into(),
                            text,
                            expression: Some("Coding.display".into()),
                            location: None,
                            message_id: Some(
                                "Display_Name_for__should_be_one_of__instead_of".into(),
                            ),
                        });
                    }
                }
            }
            let has_error = issues.iter().any(|i| i.severity == "error");
            let message = if !issues.is_empty() {
                let mut sorted: Vec<&str> = issues.iter().map(|i| i.text.as_str()).collect();
                sorted.sort();
                Some(sorted.join("; "))
            } else {
                display_message
            };
            let req_version_owned = req_version_hint
                .filter(|v| !v.is_empty() && !v.contains(".x") && *v != "x")
                .map(|s| s.to_string());
            let cs_version = req_version_owned
                .or_else(|| concept.version.clone())
                .or_else(|| cs_version_for_msg.map(|s| s.to_string()));
            Ok(ValidateCodeResponse {
                result: !has_error,
                message,
                display: concept.display,
                system: Some(concept.system),
                cs_version,
                inactive: if is_inactive { Some(true) } else { None },
                issues,
                caused_by_unknown_system: None,
                concept_status: None,
                normalized_code: normalized_code.map(|s| s.to_string()),
            })
        }
    }
}

// ── Inline-compose expansion cache helpers ───────────────────────────────────
//
// Mirrors backends/sqlite/value_set.rs:296+ (inline_compose_index). The cache
// stores the FULL unfiltered, unpaged code list for a canonicalised compose +
// version-pin set. Filter/count/offset are applied to the cached vec in Rust
// on each request, so repeated EX02/04/05/06/07/08 pool entries (which differ
// only in count/filter) reuse a single cold-miss expansion.

/// FNV-1a 64-bit hash. Matches `backends/sqlite/value_set.rs:fnv64`.
fn fnv64(data: &[u8]) -> u64 {
    const PRIME: u64 = 0x00000100000001B3;
    const OFFSET: u64 = 0xcbf29ce484222325;
    let mut h = OFFSET;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(PRIME);
    }
    h
}

/// Canonicalise a `HashMap<String, String>` to a stable key suffix.
fn canon_map(m: &std::collections::HashMap<String, String>) -> String {
    if m.is_empty() {
        return String::new();
    }
    let mut entries: Vec<(&String, &String)> = m.iter().collect();
    entries.sort();
    entries
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Build a cache key for an inline-compose expansion. Folds the compose body
/// and every request input that changes which codes are emitted (version
/// pins, contained VSes). Filter, count, offset, hierarchical are NOT folded
/// in — they are post-cache slicing knobs.
fn build_inline_cache_key(
    compose_str: &str,
    force_system_versions: &std::collections::HashMap<String, String>,
    system_version_defaults: &std::collections::HashMap<String, String>,
    default_value_set_versions: &std::collections::HashMap<String, String>,
    contained: &[serde_json::Value],
) -> u64 {
    let contained_str = if contained.is_empty() {
        String::new()
    } else {
        serde_json::to_string(contained).unwrap_or_default()
    };
    let canonical = format!(
        "inline|{compose_str}|{}|{}|{}|{contained_str}",
        canon_map(force_system_versions),
        canon_map(system_version_defaults),
        canon_map(default_value_set_versions),
    );
    fnv64(canonical.as_bytes())
}

/// Build a cache key for a stored / `?fhir_vs` ValueSet expansion. Same idea
/// as [`build_inline_cache_key`] but keyed by canonical URL (+ optional
/// version pin) instead of an inline compose body.
fn build_url_cache_key(
    url: &str,
    value_set_version: Option<&str>,
    date: Option<&str>,
    force_system_versions: &std::collections::HashMap<String, String>,
    system_version_defaults: &std::collections::HashMap<String, String>,
    default_value_set_versions: &std::collections::HashMap<String, String>,
) -> u64 {
    // `date` is part of the key: a point-in-time request must not be served
    // an expansion of a ValueSet version it predates.
    let canonical = format!(
        "url|{url}|{}|{}|{}|{}|{}",
        value_set_version.unwrap_or(""),
        date.unwrap_or(""),
        canon_map(force_system_versions),
        canon_map(system_version_defaults),
        canon_map(default_value_set_versions),
    );
    fnv64(canonical.as_bytes())
}

/// Build the synthetic compose value for an implicit ValueSet pattern.
/// Factored out so the `OnceCell` cold-miss closure can build it lazily
/// (only the winning VU does the work).
/// Implicit ValueSets expand in `(system, code)` byte order, the order
/// SQLite's implicit expansion cache is read in (`ORDER BY system_url, code`),
/// so paging an implicit URL returns the same codes on both backends.
fn sort_implicit_expansion(codes: &mut [ExpansionContains]) {
    codes.sort_by(|a, b| a.system.cmp(&b.system).then_with(|| a.code.cmp(&b.code)));
}

/// What the persistent expansion cache hands back for `codes`: one row per
/// `(system, code)` (the table's primary key keeps the first) in
/// `(system_url, code)` order — the shape of every SQLite answer read from
/// `value_set_expansions`.
fn db_cache_form(codes: &[ExpansionContains]) -> Vec<ExpansionContains> {
    let mut seen: HashSet<(&str, &str)> = HashSet::with_capacity(codes.len());
    let mut out: Vec<ExpansionContains> = codes
        .iter()
        .filter(|c| seen.insert((c.system.as_str(), c.code.as_str())))
        .cloned()
        .collect();
    sort_implicit_expansion(&mut out);
    out
}

/// Shape an implicit expansion like SQLite's implicit cache: byte order and
/// no per-code version (`used-codesystem` is then derived the same way).
fn normalize_implicit_expansion(codes: &mut [ExpansionContains]) {
    sort_implicit_expansion(codes);
    for c in codes.iter_mut() {
        c.version = None;
    }
}

fn build_implicit_compose_value(cs_url: &str, pattern: &ImplicitVsPattern) -> serde_json::Value {
    pattern.compose(cs_url)
}

/// Apply the `max_expansion_size` guardrail to a freshly-computed code list.
/// Cold-page fast path for purely extensional ValueSets.
///
/// When a `compose` only carries `include[].concept[]` lists (no `filter[]`,
/// no nested `valueSet[]` refs), the expansion is just a flat list of
/// (system, code, display) triples already present in the JSON. We parse the
/// compose body, apply optional `exclude[]` and the request `filter`, then
/// slice the requested page — all in memory, no DB I/O.
///
/// This is the EX04 hot path. VSAC ValueSets are extensional with ~5 000
/// codes plus embedded `display` per concept, and PG's `compute_expansion`
/// previously took 10-30 s to materialise the full list and a `populate_cache`
/// transaction on every cold-miss. The fast path is ~1 ms.
///
/// Mirrors `backends/sqlite/value_set.rs:compose_page_fast`. Returns `None`
/// (caller falls through to `compute_expansion`) when:
/// * any include has a non-empty `filter[]` (intensional — needs SQL filter),
/// * any include has a non-empty `valueSet[]` ref (needs recursive expand),
/// * any include has no `concept[]` (also intensional — implicit "all codes"),
/// * the compose JSON fails to parse.
///
/// `client` is used for the rare display fallback: when an extensional
/// `include[].concept` entry has no embedded `display` but the (system, code)
/// row exists in the local `concepts` table. VSAC URLs always embed display,
/// so the typical fast path makes zero DB calls.
async fn compose_page_fast_pg(
    client: &super::PgClient,
    meta: &super::PgMeta,
    compose_json: Option<&str>,
    offset: usize,
    limit: usize,
    filter: Option<&str>,
) -> Result<Option<(Vec<ExpansionContains>, u32)>, HtsError> {
    let compose: serde_json::Value = match compose_json {
        Some(s) => match serde_json::from_str(s) {
            Ok(v) => v,
            Err(_) => return Ok(None),
        },
        None => return Ok(None),
    };

    let includes = match compose["include"].as_array() {
        Some(a) if !a.is_empty() => a,
        _ => return Ok(None),
    };

    // Excludes are applied purely by (system, code) below, so anything that
    // is not an enumerated `concept[]` list (filter, valueSet, whole system)
    // needs the real expansion engine (upstream 5f5810c26).
    if let Some(excl) = compose["exclude"].as_array() {
        for exc in excl {
            let has_concepts = exc["concept"].as_array().is_some_and(|c| !c.is_empty());
            let has_filter = exc["filter"].as_array().is_some_and(|f| !f.is_empty());
            let has_vs = exc["valueSet"].as_array().is_some_and(|v| !v.is_empty());
            if !has_concepts || has_filter || has_vs {
                return Ok(None);
            }
        }
    }

    // Bail on anything that needs a real expansion engine.
    for inc in includes {
        if inc["concept"].as_array().is_none() {
            return Ok(None);
        }
        if inc["filter"].as_array().is_some_and(|f| !f.is_empty()) {
            return Ok(None);
        }
        if inc["valueSet"].as_array().is_some_and(|v| !v.is_empty()) {
            return Ok(None);
        }
    }

    // Collect (system_url, code, embedded_display) triples in compose order.
    let mut all_triples: Vec<(String, String, Option<String>)> = Vec::new();
    for inc in includes {
        let system_url = match inc["system"].as_str() {
            Some(s) if !s.is_empty() => s.to_owned(),
            _ => continue,
        };
        if let Some(concepts) = inc["concept"].as_array() {
            for c in concepts {
                if let Some(code) = c["code"].as_str() {
                    let display = c["display"].as_str().map(|s| s.to_owned());
                    all_triples.push((system_url.clone(), code.to_owned(), display));
                }
            }
        }
    }

    // A code listed twice is one member of the value set.
    let mut seen: HashSet<(String, String)> = HashSet::with_capacity(all_triples.len());
    all_triples.retain(|(sys, code, _)| seen.insert((sys.clone(), code.clone())));

    // Apply exclusions (pure code-based, no DB).
    if let Some(excl) = compose["exclude"].as_array() {
        if !excl.is_empty() {
            let mut exclude_set: HashSet<(String, String)> = HashSet::new();
            for exc in excl {
                let sys = exc["system"].as_str().unwrap_or("").to_owned();
                if let Some(concepts) = exc["concept"].as_array() {
                    for c in concepts {
                        if let Some(code) = c["code"].as_str() {
                            exclude_set.insert((sys.clone(), code.to_owned()));
                        }
                    }
                }
            }
            all_triples
                .retain(|(sys, code, _)| !exclude_set.contains(&(sys.clone(), code.clone())));
        }
    }

    // Apply text filter against compose-embedded code and display — pure
    // in-memory, no DB required. Mirrors the SQLite path's behaviour for
    // VSAC ValueSets that the local DB doesn't carry every code for.
    if let Some(f) = filter {
        let lower = f.to_lowercase();
        all_triples.retain(|(_, code, display)| {
            code.to_lowercase().contains(&lower)
                || display
                    .as_deref()
                    .map(|d| d.to_lowercase().contains(&lower))
                    .unwrap_or(false)
        });
    }

    let total = all_triples.len() as u32;

    // Paginate.
    let page_triples: Vec<(String, String, Option<String>)> =
        all_triples.into_iter().skip(offset).take(limit).collect();

    if page_triples.is_empty() {
        return Ok(Some((vec![], total)));
    }

    // Build result. Use the compose-embedded display when present; only fall
    // back to a DB lookup when the compose entry omitted it (rare for VSAC).
    let mut result = Vec::with_capacity(page_triples.len());
    let mut system_id_cache: HashMap<String, Option<String>> = HashMap::new();

    for (system_url, code, embedded_display) in &page_triples {
        let display = if embedded_display.is_some() {
            embedded_display.clone()
        } else {
            let system_id = if let Some(sid) = system_id_cache.get(system_url) {
                sid.clone()
            } else {
                let sid = resolve_system_id_pg(client, meta, system_url).await?;
                system_id_cache.insert(system_url.clone(), sid.clone());
                sid
            };
            if let Some(sid) = system_id {
                client
                    .cq_opt(
                        "SELECT display FROM concepts WHERE system_id = $1 AND code = $2",
                        &[&sid, &code],
                    )
                    .await
                    .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                    .and_then(|r| r.get::<_, Option<String>>(0))
            } else {
                None
            }
        };

        result.push(ExpansionContains {
            system: system_url.clone(),
            version: None,
            code: code.clone(),
            display,
            is_abstract: None,
            inactive: None,
            designations: vec![],
            properties: vec![],
            extensions: vec![],
            contains: vec![],
        });
    }

    Ok(Some((result, total)))
}

/// Fast-path cache read — looks up `key` under the HashMap's read lock and
/// returns the cached `Arc<Vec<…>>` only when the cell exists AND has been
/// fully initialized. Never creates a new cell. Used to skip pool
/// acquisition on warm hits.
///
/// **Why this matters:** the bench dispatches 50 VUs at vu=50 against a
/// 16-connection deadpool. Without this helper, `expand()` acquired a pool
/// connection at the top of the function regardless of whether the cache
/// would hit; 50 VUs would compete for 16 slots even when every request
/// was a sub-millisecond warm hit. The iter-4+5 PG log shows EX01 was at
/// 123 RPS even though the cache was fully populated — the bottleneck was
/// pool contention on warm-hit, not compute.
fn cache_get_initialized(
    cache: &super::ComposeExpansionCache,
    key: u64,
) -> Option<std::sync::Arc<CachedExpansion>> {
    let g = cache.read().ok()?;
    let cell = g.get(&key)?;
    cell.get().cloned()
}

/// Fetch (or create) the `OnceCell` for `key`. Returns `None` if the cache
/// is at [`super::PG_COMPOSE_CACHE_MAX`] capacity and the key isn't already
/// present — callers fall back to an unprotected compute in that branch.
///
/// Single-flight pattern: the cell is the shared rendezvous point. The first
/// caller to invoke `get_or_try_init` runs the compute closure; subsequent
/// callers race onto the same cell and `await` its result, then clone the
/// inner `Arc` in O(1).
fn cache_cell(
    cache: &super::ComposeExpansionCache,
    key: u64,
) -> Option<std::sync::Arc<tokio::sync::OnceCell<std::sync::Arc<CachedExpansion>>>> {
    // Fast path: read lock, look up; clone Arc on hit.
    if let Ok(g) = cache.read() {
        if let Some(cell) = g.get(&key) {
            return Some(std::sync::Arc::clone(cell));
        }
    }
    // Slow path: write lock, re-check then insert empty cell.
    let mut g = cache.write().ok()?;
    if let Some(cell) = g.get(&key) {
        return Some(std::sync::Arc::clone(cell));
    }
    if g.len() >= super::PG_COMPOSE_CACHE_MAX {
        // At cap: silently bypass single-flight (cold-miss VU runs unprotected).
        // Matches the prior cache_put behaviour — warm set wins.
        return None;
    }
    let cell = std::sync::Arc::new(tokio::sync::OnceCell::new());
    g.insert(key, std::sync::Arc::clone(&cell));
    Some(cell)
}

/// The text-filtered, ordered list (tree mode): substring match on code or
/// display, ranked unless the expansion is implicit.
fn filter_and_rank(
    codes: Vec<ExpansionContains>,
    filter: Option<&str>,
    implicit: bool,
) -> Vec<ExpansionContains> {
    let Some(f) = filter else { return codes };
    let lower = f.to_lowercase();
    let mut hits: Vec<ExpansionContains> = codes
        .into_iter()
        .filter(|c| {
            c.code.to_lowercase().contains(&lower)
                || c.display
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&lower))
        })
        .collect();
    if !implicit {
        crate::backends::sort_typeahead_candidates(&mut hits, &lower);
    }
    hits
}

/// An inline expansion SQLite caches (no warnings, no `contained[]`, no
/// `tx-resource`s) is served from its inline-compose index, whose entries
/// carry no per-code version; strip it the same way so `used-codesystem` is
/// derived identically.
fn strip_cacheable_inline_versions(
    codes: &mut [ExpansionContains],
    warnings: &[String],
    contained: &[serde_json::Value],
    tx_resources: &[serde_json::Value],
) {
    if warnings.is_empty() && contained.is_empty() && tx_resources.is_empty() {
        for c in codes.iter_mut() {
            c.version = None;
        }
    }
}

/// SQLite's total-miss guard for inline ValueSets: when every include failed
/// to resolve (each produced a warning) and nothing was expanded, the
/// request is a 404 rather than an empty expansion.
fn total_miss_guard(
    include_count: usize,
    codes: &[ExpansionContains],
    warnings: &[String],
) -> Result<(), HtsError> {
    if include_count > 0 && codes.is_empty() && warnings.len() >= include_count {
        return Err(HtsError::NotFound(
            "None of the systems in the inline ValueSet compose could be resolved".into(),
        ));
    }
    Ok(())
}
