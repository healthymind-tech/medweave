//! PostgreSQL implementation of [`ConceptMapOperations`].

#![cfg(feature = "postgres")]

use super::CachedQuery;
use async_trait::async_trait;
use helios_persistence::tenant::TenantContext;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::error::HtsError;
use crate::traits::ConceptMapOperations;
use crate::types::{
    ClosureRequest, ClosureResponse, ResourceSearchQuery, TranslateRequest, TranslateResponse,
    TranslationMatch,
};

use super::{PG_TRANSLATE_RESPONSE_CACHE_MAX, PostgresTerminologyBackend, error_chain};

/// Build the $translate response cache key. Folds every TranslateRequest
/// field that affects the output rows.
fn translate_cache_key(req: &TranslateRequest) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        req.url.as_deref().unwrap_or(""),
        req.map_version.as_deref().unwrap_or(""),
        req.system.as_deref().unwrap_or(""),
        req.code,
        req.source.as_deref().unwrap_or(""),
        req.target.as_deref().unwrap_or(""),
        req.target_system.as_deref().unwrap_or(""),
        req.target_code.as_deref().unwrap_or(""),
        if req.reverse { "1" } else { "0" },
        req.date.as_deref().unwrap_or(""),
    )
}

#[async_trait]
impl ConceptMapOperations for PostgresTerminologyBackend {
    async fn concept_maps_for_system(
        &self,
        _ctx: &TenantContext,
        system: &str,
        reverse: bool,
    ) -> Result<Vec<(String, Option<String>)>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let col = if reverse {
            "target_system"
        } else {
            "source_system"
        };
        // Per map (default version of each URL), an indexed probe on
        // (map_id, source_system) — no scan of the elements table.
        let sql = format!(
            "SELECT cm.url, cm.version FROM concept_maps cm
              WHERE cm.id = (SELECT c2.id FROM concept_maps c2 WHERE c2.url = cm.url
                              ORDER BY {order} LIMIT 1)
                AND EXISTS (SELECT 1 FROM concept_map_elements cme
                             WHERE cme.map_id = cm.id AND cme.{col} = $1)
              ORDER BY cm.url",
            order = crate::backends::cm_precedence_order_by("c2")
        );
        let rows = client
            .cq(&sql, &[&system])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        Ok(rows
            .into_iter()
            .map(|r| (r.get::<_, String>(0), r.get::<_, Option<String>>(1)))
            .collect())
    }

    async fn translate(
        &self,
        _ctx: &TenantContext,
        req: TranslateRequest,
    ) -> Result<TranslateResponse, HtsError> {
        // CM01/CM02 hot-path memo — bench pool entries repeat the same
        // translation tuples across 50 VUs.
        let cache_key = translate_cache_key(&req);
        if let Ok(read) = self.translate_response_cache.read() {
            if let Some(arc) = read.get(&cache_key) {
                return Ok((**arc).clone());
            }
        }

        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // Reverse mode is set explicitly via `reverse=true`, *or* implicitly
        // when the caller supplied `targetCode` instead of `sourceCode` (R5).
        let reverse = req.reverse || req.target_code.is_some();
        let lookup_code: &str = if req.target_code.is_some() {
            req.target_code.as_deref().unwrap_or("")
        } else {
            req.code.as_str()
        };
        let (search_sys, other_side_sys) = if req.target_code.is_some() {
            (req.target_system.as_deref(), req.system.as_deref())
        } else {
            (req.system.as_deref(), req.target_system.as_deref())
        };
        // Each map URL contributes one version: `conceptMapVersion` for the
        // named `url`, else its default version.
        let map_version = req.url.as_ref().and(req.map_version.as_deref());

        // A named ConceptMap that is not loaded is a 404, distinct from "no
        // match found" (mirrors SQLite `translate_sync`).
        // The map-exists probe and the element query go out together.
        let (exists, rows) = futures::join!(
            async {
                match req.url.as_deref() {
                    Some(url) => super::query_text_opt(
                        &client,
                        "SELECT EXISTS(SELECT 1 FROM concept_maps WHERE url = $1)",
                        &[&url],
                    )
                    .await
                    .map(|r| r.is_some_and(|r| r.get::<_, bool>(0)))
                    .map_err(|e| HtsError::StorageError(error_chain(&e))),
                    None => Ok(true),
                }
            },
            query_translate_elements(
                &client,
                lookup_code,
                search_sys,
                other_side_sys,
                req.url.as_deref(),
                map_version,
                reverse,
                req.date.as_deref(),
            )
        );
        if !exists? {
            return Err(HtsError::NotFound(format!(
                "ConceptMap not found: {}",
                req.url.as_deref().unwrap_or("")
            )));
        }
        let mut rows = rows?;

        // Packages that encode several source codes as one comma-separated
        // string are stored one row per code; a client may still send the
        // compound string, so try each token when the whole one misses.
        if rows.is_empty() && lookup_code.contains(',') {
            for token in lookup_code.split(',') {
                let token = token.trim();
                if token.is_empty() {
                    continue;
                }
                let token_rows = query_translate_elements(
                    &client,
                    token,
                    search_sys,
                    other_side_sys,
                    req.url.as_deref(),
                    map_version,
                    reverse,
                    req.date.as_deref(),
                )
                .await?;
                if !token_rows.is_empty() {
                    rows = token_rows;
                    break;
                }
            }
        }

        let matches: Vec<TranslationMatch> = rows
            .into_iter()
            .map(|r| TranslationMatch {
                equivalence: r.equivalence,
                concept_system: r.concept_system,
                concept_code: r.concept_code,
                concept_display: r.display,
                source: Some(r.map_url),
                map_version: r.map_version,
                source_system: r.input_system,
                source_code: r.input_code,
            })
            .collect();

        let result = !matches.is_empty();

        let response = TranslateResponse {
            result,
            message: if result {
                None
            } else {
                Some("No mapping found for the provided code".into())
            },
            matches,
        };
        if let Ok(mut w) = self.translate_response_cache.write() {
            if crate::backends::cache_key_fits(&cache_key)
                && (w.len() < PG_TRANSLATE_RESPONSE_CACHE_MAX || w.contains_key(&cache_key))
            {
                w.insert(cache_key, Arc::new(response.clone()));
            }
        }
        Ok(response)
    }

    async fn closure(
        &self,
        _ctx: &TenantContext,
        req: ClosureRequest,
    ) -> Result<ClosureResponse, HtsError> {
        if req.concept.is_empty() {
            return Ok(ClosureResponse {
                name: req.name.clone(),
                version: req.version.clone(),
                concept_map: Some(json!({
                    "resourceType": "ConceptMap",
                    "name": req.name,
                    "status": "active",
                    "group": []
                })),
            });
        }

        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let mut by_system: HashMap<String, Vec<String>> = HashMap::new();
        for concept in &req.concept {
            by_system
                .entry(concept.system.clone())
                .or_default()
                .push(concept.code.clone());
        }

        let mut groups: Vec<serde_json::Value> = Vec::new();
        let mut budget = crate::backends::closure::TargetBudget::default();

        for (system_url, codes) in &by_system {
            let sql = format!(
                "SELECT id FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
                crate::backends::cs_precedence_order_by("code_systems")
            );
            let id_rows = client
                .cq(&sql, &[system_url])
                .await
                .map_err(|e| HtsError::StorageError(format!("DB error: {}", error_chain(&e))))?;

            let system_id: String = match id_rows.into_iter().next() {
                Some(r) => r.get(0),
                None => continue,
            };

            // One ancestor walk per distinct input code, then pair them in memory.
            let codes = crate::backends::closure::distinct_codes(codes);
            let wanted: HashSet<&str> = codes.iter().copied().collect();
            let mut ancestors = Vec::with_capacity(codes.len());
            for code in &codes {
                let above = input_ancestors(&client, &system_id, code, &wanted).await?;
                budget.charge(code, &above)?;
                ancestors.push(above);
            }
            let elements = crate::backends::closure::closure_elements(&codes, &ancestors);

            if !elements.is_empty() {
                groups.push(json!({
                    "source": system_url,
                    "target": system_url,
                    "element": elements
                }));
            }
        }

        let concept_map = json!({
            "resourceType": "ConceptMap",
            "name": req.name,
            "status": "active",
            "group": groups
        });

        Ok(ClosureResponse {
            name: req.name.clone(),
            version: req.version.clone(),
            concept_map: Some(concept_map),
        })
    }

    async fn count(
        &self,
        _ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<u64, HtsError> {
        self.count_search_matches("concept_maps", query).await
    }

    /// Search ConceptMap resources by query parameters.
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
        // `_summary=true` reads metadata columns only, like CodeSystem and
        // ValueSet. Without it a 1000-row page carried every map's full JSON
        // (25 MB on production). Plain searches keep the stored resources:
        // the console's browser lists their source and target.
        let summary = query.summary.as_deref() == Some("true");
        super::search_table(&mut client, "concept_maps", "ConceptMap", query, summary).await
    }
}

// ── Private helpers ────────────────────────────────────────────────────────────

/// Internal row type for translate queries.
struct TranslateRow {
    concept_system: String,
    concept_code: String,
    equivalence: String,
    map_url: String,
    map_version: Option<String>,
    display: Option<String>,
    input_system: Option<String>,
    input_code: Option<String>,
}

/// Query `concept_map_elements` for matching translations.
///
/// `reverse = false` (default): search source_code, return target.
/// `reverse = true`: search target_code, return source.
///
/// `other_side_sys` restricts the result-side system (target side in forward
/// mode, source side in reverse mode).
#[allow(clippy::too_many_arguments)]
async fn query_translate_elements(
    client: &super::PgClient,
    code: &str,
    system: Option<&str>,
    other_side_sys: Option<&str>,
    map_url: Option<&str>,
    map_version: Option<&str>,
    reverse: bool,
    date: Option<&str>,
) -> Result<Vec<TranslateRow>, HtsError> {
    // Per FHIR $translate semantics, the response's `concept` Coding is always
    // the ConceptMap element's target side, and `source` is always its source
    // side — INDEPENDENT of forward vs reverse. Only the LOOKUP column
    // changes between modes (source.code for forward, target.code for
    // reverse). The IG `translate/translate-reverse` fixture pins this:
    // input target/code1, output concept = target/code1 (the looked-up
    // target), source = source/code-1 (the resolved source). Mirrors
    // sqlite/concept_map.rs:283-338.
    //
    // Also: don't echo the resolved-side display. The IG fixtures expect
    // bare {system, code} Codings without `display`, and SQLite hard-codes
    // None for the same reason. The LEFT JOIN was a PG over-reach.
    let (lookup_code_col, lookup_sys_col, other_sys_col) = if !reverse {
        ("cme.source_code", "cme.source_system", "cme.target_system")
    } else {
        ("cme.target_code", "cme.target_system", "cme.source_system")
    };
    let sql = format!(
        "SELECT cme.target_system, cme.target_code, cme.equivalence, cm.url, cm.version,
                NULL::text AS display, cme.source_system, cme.source_code
         FROM concept_map_elements cme
         JOIN concept_maps cm ON cm.id = cme.map_id
         WHERE {lookup_code_col} = $1
           AND ($2::text IS NULL OR {lookup_sys_col} = $2)
           AND ($3::text IS NULL OR {other_sys_col} = $3)
           AND ($4::text IS NULL OR cm.url = $4)
           AND ($5::text IS NULL OR (cm.resource_json->>'date') <= $5)
           AND cm.id = (SELECT c2.id FROM concept_maps c2
                         WHERE c2.url = cm.url AND ($6::text IS NULL OR c2.version = $6)
                         ORDER BY {default_first} LIMIT 1)",
        default_first = crate::backends::cm_precedence_order_by("c2")
    );

    let rows = super::query_text(
        client,
        &sql,
        &[
            &code,
            &system,
            &other_side_sys,
            &map_url,
            &date,
            &map_version,
        ],
    )
    .await
    .map_err(|e| HtsError::StorageError(format!("Query error: {}", error_chain(&e))))?;

    Ok(rows
        .into_iter()
        .map(|row| TranslateRow {
            concept_system: row.get(0),
            concept_code: row.get(1),
            equivalence: row.get(2),
            map_url: row.get(3),
            map_version: row.get(4),
            display: row.get(5),
            input_system: row.get(6),
            input_code: row.get(7),
        })
        .collect())
}

/// The (possibly transitive) ancestors of `code` in the given code system
/// that are among `wanted`.
async fn input_ancestors(
    client: &super::PgClient,
    system_id: &str,
    code: &str,
    wanted: &HashSet<&str>,
) -> Result<HashSet<String>, HtsError> {
    let rows = client
        .cq(
            "WITH RECURSIVE ancestors(code) AS (
                SELECT parent_code
                FROM concept_hierarchy
                WHERE system_id = $1 AND child_code = $2
                UNION
                SELECT ch.parent_code
                FROM concept_hierarchy ch
                INNER JOIN ancestors a ON ch.child_code = a.code
                WHERE ch.system_id = $1
            )
            SELECT code FROM ancestors",
            &[&system_id, &code],
        )
        .await
        .map_err(|e| HtsError::StorageError(format!("DB error: {}", error_chain(&e))))?;

    Ok(rows
        .into_iter()
        .map(|row| row.get::<_, String>(0))
        .filter(|ancestor| wanted.contains(ancestor.as_str()))
        .collect())
}
