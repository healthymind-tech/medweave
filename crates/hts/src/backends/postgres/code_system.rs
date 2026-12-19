//! PostgreSQL implementation of [`CodeSystemOperations`].

#![cfg(feature = "postgres")]

use super::CachedQuery;
use async_trait::async_trait;
use helios_persistence::tenant::TenantContext;
use std::sync::Arc;

use crate::error::HtsError;
use crate::traits::{
    CodeSystemOperations, ConceptDesignation, ConceptExpansionFlags, SupplementInfo,
};
use crate::types::{
    DesignationValue, LookupRequest, LookupResponse, PropertyValue, ResourceSearchQuery,
    SubsumesRequest, SubsumesResponse, SubsumptionOutcome, ValidateCodeRequest,
    ValidateCodeResponse,
};

use super::value_set::{cs_abstract_property_codes, cs_property_local_codes};
use super::{
    PG_LOOKUP_RESPONSE_CACHE_MAX, PG_SUBSUMES_RESPONSE_CACHE_MAX, PostgresTerminologyBackend,
    ResolvedMetaCache, error_chain,
};

/// Cache wrapper around [`resolve_code_system`]. The free function is
/// preserved for tests and ad-hoc callers; impl blocks on
/// [`PostgresTerminologyBackend`] go through this method so resolved
/// `(system_id, name, version)` triples are memoised across requests.
///
/// Bypassed when `date.is_some()` — a point-in-time filter makes the
/// cacheable result conditional on metadata the cache key doesn't carry.
/// Mirrors backends/sqlite/code_system.rs:1683-1700.
async fn resolve_code_system_cached(
    cache: &ResolvedMetaCache,
    client: &super::PgClient,
    url: &str,
    version: Option<&str>,
    date: Option<&str>,
) -> Result<(String, String, Option<String>), HtsError> {
    if date.is_none() {
        let key = (url.to_string(), version.map(str::to_string));
        if let Ok(read) = cache.read() {
            if let Some(v) = read.get(&key) {
                return Ok(v.clone());
            }
        }
        let resolved = resolve_code_system(client, url, version, date).await?;
        if crate::backends::cache_key_fits(&key) {
            if let Ok(mut w) = cache.write() {
                w.insert(key, resolved.clone());
            }
        }
        Ok(resolved)
    } else {
        resolve_code_system(client, url, version, date).await
    }
}

/// Build the `$lookup` response cache key. `None` signals "skip caching"
/// (currently when `useSupplement` is set, since merged responses depend on
/// per-request supplement resolution).
fn lookup_cache_key(req: &LookupRequest) -> Option<String> {
    if !req.use_supplements.is_empty() {
        return None;
    }
    let mut props = req.properties.clone();
    props.sort();
    Some(format!(
        "{}|{}|{}|{}|{}|{}",
        req.system,
        req.code,
        req.version.as_deref().unwrap_or(""),
        req.display_language.as_deref().unwrap_or(""),
        req.date.as_deref().unwrap_or(""),
        props.join(","),
    ))
}

impl PostgresTerminologyBackend {
    /// Storage id of the SNOMED CT edition `url` (and `version`) names.
    async fn snomed_system_id(
        &self,
        client: &super::PgClient,
        url: &str,
        version: Option<&str>,
    ) -> Result<Option<String>, HtsError> {
        let key = (url.to_owned(), version.map(str::to_owned));
        let map = &self.meta.snomed_system_id;
        if let Some(hit) = map.read().ok().and_then(|g| g.get(&key).cloned()) {
            return Ok(hit);
        }
        let id = crate::snomed::store::system_id_pg(client, url, version).await?;
        if let Ok(mut w) = map.write() {
            crate::backends::bounded_cache_insert(&mut *w, key, id.clone(), 1_000);
        }
        Ok(id)
    }
}

#[async_trait]
impl CodeSystemOperations for PostgresTerminologyBackend {
    async fn find_stored(
        &self,
        ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError> {
        let generation = match self.meta.resources.get("CodeSystem", &query) {
            Ok(hit) => return Ok(hit),
            Err(generation) => generation,
        };
        let found = self.search(ctx, query.clone()).await?;
        self.meta
            .resources
            .insert(generation, "CodeSystem", &query, &found);
        Ok(found)
    }

    async fn snomed_model(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
    ) -> Result<Option<std::sync::Arc<crate::snomed::SnomedModel>>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        match self.snomed_system_id(&client, url, version).await? {
            Some(id) => crate::snomed::store::load_pg(&client, &id).await,
            None => Ok(None),
        }
    }

    async fn snomed_concepts(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, crate::snomed::ConceptInfo>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        match self.snomed_system_id(&client, url, version).await? {
            Some(id) => crate::snomed::store::concepts_pg(&client, &id, codes).await,
            None => Ok(std::collections::HashMap::new()),
        }
    }

    async fn ndc_query(
        &self,
        _ctx: &TenantContext,
        q: crate::ndc::NdcQuery,
    ) -> Result<crate::ndc::NdcAnswer, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        crate::ndc::store::pg::query(&client, &q).await
    }

    async fn lookup(
        &self,
        ctx: &TenantContext,
        req: LookupRequest,
    ) -> Result<LookupResponse, HtsError> {
        if req.expression.is_some() {
            return Err(HtsError::NotSupported(
                "SNOMED post-coordination expressions are not supported in the PostgreSQL backend"
                    .into(),
            ));
        }

        // Cache check — LK01-04 hot path. The same `(system, code, version,
        // lang)` tuple is replayed across 50 VUs for a 30s run; the warm-hit
        // path skips the connection acquire and 4 DB roundtrips entirely.
        let cache_key = lookup_cache_key(&req);
        if let Some(ref k) = cache_key {
            if let Ok(read) = self.lookup_response_cache.read() {
                if let Some(arc) = read.get(k) {
                    return Ok((**arc).clone());
                }
            }
        }

        let own_language = match req.display_language {
            Some(_) => self.code_system_language(ctx, &req.system).await?,
            None => None,
        };
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let (system_id, cs_name, cs_version) = resolve_code_system_cached(
            &self.cs_resolved_meta_cache,
            &client,
            &req.system,
            req.version.as_deref(),
            req.date.as_deref(),
        )
        .await?;

        // Per FHIR spec, property="*" is the wildcard meaning "include
        // every property the concept has". The synthesised parent / child /
        // inactive properties are skipped when an explicit list names none
        // of them (as SQLite does).
        let want_all = req.properties.is_empty() || req.properties.iter().any(|p| p == "*");
        let needs_synth = want_all
            || req
                .properties
                .iter()
                .any(|p| p == "parent" || p == "child" || p == "inactive");
        // The independent reads go out together: tokio-postgres pipelines
        // concurrent queries on one connection, so this is one round trip
        // instead of five.
        // The concept row itself goes out in the same batch; its NotFound
        // takes precedence over the (then empty) other results.
        let ((_, display, definition), stored_props, designations_first, synth_rows) = futures::try_join!(
            find_concept(&client, &system_id, &req.code),
            fetch_properties(&client, &system_id, &req.code),
            fetch_designations(&client, &system_id, &req.code),
            async {
                if needs_synth {
                    fetch_synthesised_rows(&client, &system_id, &req.code)
                        .await
                        .map(Some)
                } else {
                    Ok(None)
                }
            }
        )?;
        let synth_props = match synth_rows {
            Some(rows) => build_synthesised_properties(rows, &stored_props),
            None => Vec::new(),
        };
        let properties = if want_all {
            let mut out = stored_props;
            out.extend(synth_props);
            out
        } else {
            let mut out: Vec<PropertyValue> = stored_props
                .into_iter()
                .filter(|p| req.properties.contains(&p.code))
                .collect();
            out.extend(
                synth_props
                    .into_iter()
                    .filter(|p| req.properties.contains(&p.code)),
            );
            out
        };

        let mut all_designations = designations_first;

        // Cross-version designation fallback: when the caller pinned no
        // version and the resolved (newest) version has no designation in the
        // requested language, pull matching designations from the newest
        // *other* stored version of the same canonical URL. This covers e.g.
        // a national SNOMED edition whose translations would otherwise be
        // shadowed by a newer international release ($expand and
        // $validate-code already match designations URL-wide via
        // `concept_designations`).
        if let Some(lang) = req.display_language.as_deref() {
            if req.version.is_none()
                && !all_designations.iter().any(|d| {
                    d.language
                        .as_deref()
                        .is_some_and(|l| crate::language::lang_matches(lang, l))
                })
            {
                all_designations.extend(
                    fetch_designations_cross_version(
                        &client,
                        &req.system,
                        &req.code,
                        &system_id,
                        lang,
                    )
                    .await?,
                );
            }
        }
        let all_designations = all_designations;

        // Matching is BCP-47-aware (RFC 4647 Lookup): an exact tag wins,
        // then a stored dialect of the requested tag (`de` → `de-CH`), then
        // truncations of the requested tag (`de-DE` → `de`).
        let display = if let Some(lang) = req.display_language.as_deref() {
            crate::language::translation_index(
                lang,
                own_language.as_deref(),
                all_designations.iter().map(|d| d.language.as_deref()),
            )
            .map(|idx| all_designations[idx].value.clone())
            .or(display)
        } else {
            display
        };

        let designations = if let Some(lang) = req.display_language.as_deref() {
            all_designations
                .into_iter()
                .filter(|d| {
                    d.language
                        .as_deref()
                        .is_some_and(|l| crate::language::lang_matches(lang, l))
                })
                .collect()
        } else {
            all_designations
        };

        let response = LookupResponse {
            name: cs_name,
            version: cs_version,
            display,
            definition,
            properties,
            designations,
        };
        // Populate the response cache so the warm path can return it directly.
        if let Some(k) = cache_key {
            if let Ok(mut w) = self.lookup_response_cache.write() {
                if crate::backends::cache_key_fits(&k)
                    && (w.len() < PG_LOOKUP_RESPONSE_CACHE_MAX || w.contains_key(&k))
                {
                    w.insert(k, Arc::new(response.clone()));
                }
            }
        }
        Ok(response)
    }

    /// `CodeSystem/$validate-code`, the SQLite backend's checks verbatim: an
    /// unresolvable system (or version) is UNKNOWN_CODESYSTEM, an unknown code
    /// `Unknown_Code_in_Version` (a warning for a fragment CodeSystem;
    /// composed UCUM units validate structurally), and a display mismatch is
    /// an error unless `lenient-display-validation`. The operations layer adds
    /// the rest (status, language, supplements) for both backends alike.
    async fn validate_code(
        &self,
        _ctx: &TenantContext,
        req: ValidateCodeRequest,
    ) -> Result<ValidateCodeResponse, HtsError> {
        let system = req.system.clone().ok_or_else(|| {
            HtsError::InvalidRequest(
                "CodeSystem/$validate-code requires 'system' (or 'url') parameter".into(),
            )
        })?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let (system_id, resolved_cs_version) = match resolve_code_system_cached(
            &self.cs_resolved_meta_cache,
            &client,
            &system,
            req.version.as_deref(),
            req.date.as_deref(),
        )
        .await
        {
            Ok((id, _, version)) => (id, version),
            Err(HtsError::NotFound(_)) => {
                let text = format!(
                    "A definition for CodeSystem '{system}' could not be found, so the code cannot be validated"
                );
                return Ok(ValidateCodeResponse {
                    result: false,
                    message: Some(text.clone()),
                    display: None,
                    system: None,
                    cs_version: None,
                    inactive: None,
                    issues: vec![crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "not-found".into(),
                        tx_code: "not-found".into(),
                        text,
                        expression: Some("Coding.system".into()),
                        location: None,
                        message_id: Some("UNKNOWN_CODESYSTEM".into()),
                    }],
                    caused_by_unknown_system: None,
                    concept_status: None,
                    normalized_code: None,
                });
            }
            Err(e) => return Err(e),
        };

        let display = match find_concept(&client, &system_id, &req.code).await {
            Ok((_, display, _)) => display,
            Err(HtsError::NotFound(_)) => {
                let cs_version_str = resolved_cs_version.clone();
                let cs_content: Option<String> =
                    cs_content_for_system_id(&client, &system_id).await;
                // A fragment — or, as tx.fhir.org treats it, a code system whose
                // content is not present — may hold the code elsewhere.
                if crate::types::may_hold_unlisted_codes(cs_content.as_deref(), Some(&*system)) {
                    let text = match cs_version_str.as_deref() {
                        Some(v) => format!(
                            "Unknown Code '{}' in the CodeSystem '{}' version '{}' - note that the code system is labeled as a fragment, so the code may be valid in some other fragment",
                            req.code, system, v
                        ),
                        None => format!(
                            "Unknown Code '{}' in the CodeSystem '{}' - note that the code system is labeled as a fragment, so the code may be valid in some other fragment",
                            req.code, system
                        ),
                    };
                    return Ok(ValidateCodeResponse {
                        result: true,
                        message: None,
                        display: None,
                        system: Some(system.clone()),
                        cs_version: cs_version_str,
                        inactive: None,
                        issues: vec![crate::types::ValidationIssue {
                            severity: "warning".into(),
                            fhir_code: "code-invalid".into(),
                            tx_code: "invalid-code".into(),
                            text,
                            expression: Some("Coding.code".into()),
                            location: Some("Coding.code".into()),
                            message_id: Some("UNKNOWN_CODE_IN_FRAGMENT".into()),
                        }],
                        caused_by_unknown_system: None,
                        concept_status: None,
                        normalized_code: None,
                    });
                }
                if crate::ucum_validate::is_ucum_url(&system)
                    && crate::ucum_validate::is_valid_ucum_code(&req.code)
                {
                    return Ok(crate::ucum_validate::composed_code_success(
                        &req.code,
                        cs_version_str,
                    ));
                }
                let text = match cs_version_str.as_deref() {
                    Some(v) => format!(
                        "Unknown code '{}' in the CodeSystem '{}' version '{}'",
                        req.code, system, v
                    ),
                    None => format!("Unknown code '{}' in the CodeSystem '{}'", req.code, system),
                };
                return Ok(ValidateCodeResponse {
                    result: false,
                    message: Some(text.clone()),
                    display: None,
                    system: None,
                    cs_version: cs_version_str,
                    inactive: None,
                    issues: vec![crate::types::ValidationIssue {
                        severity: "error".into(),
                        fhir_code: "code-invalid".into(),
                        tx_code: "invalid-code".into(),
                        text,
                        expression: Some("Coding.code".into()),
                        location: None,
                        message_id: Some("Unknown_Code_in_Version".into()),
                    }],
                    caused_by_unknown_system: None,
                    concept_status: None,
                    normalized_code: None,
                });
            }
            Err(e) => return Err(e),
        };

        let lenient = req.lenient_display_validation == Some(true);
        let mut issues: Vec<crate::types::ValidationIssue> = Vec::new();
        let message = req.display.as_ref().and_then(|expected| {
            let actual = display.as_deref().unwrap_or("");
            if actual != expected.as_str() {
                let text = format!("Display mismatch: expected '{expected}', found '{actual}'");
                issues.push(crate::types::ValidationIssue {
                    severity: if lenient { "warning" } else { "error" }.into(),
                    fhir_code: "invalid".into(),
                    tx_code: "invalid-display".into(),
                    text: text.clone(),
                    expression: Some("Coding.display".into()),
                    location: None,
                    message_id: Some("Display_Name_for__should_be_one_of__instead_of".into()),
                });
                Some(text)
            } else {
                None
            }
        });

        Ok(ValidateCodeResponse {
            result: message.is_none() || lenient,
            message,
            display,
            system: None,
            cs_version: resolved_cs_version,
            inactive: None,
            issues,
            caused_by_unknown_system: None,
            concept_status: None,
            normalized_code: None,
        })
    }

    async fn subsumes(
        &self,
        _ctx: &TenantContext,
        req: SubsumesRequest,
    ) -> Result<SubsumesResponse, HtsError> {
        // SS01 hot-path memo. Both ancestor-check directions are folded into
        // the cached outcome; the key includes version so different versions
        // of the same system don't collide.
        let cache_key = format!(
            "{}|{}|{}|{}",
            req.system,
            req.version.as_deref().unwrap_or(""),
            req.code_a,
            req.code_b,
        );
        if let Ok(read) = self.subsumes_response_cache.read() {
            if let Some(arc) = read.get(&cache_key) {
                return Ok((**arc).clone());
            }
        }

        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let (system_id, _, _) = resolve_code_system_cached(
            &self.cs_resolved_meta_cache,
            &client,
            &req.system,
            req.version.as_deref(),
            None,
        )
        .await?;

        // Both concept checks and both closure directions go out together
        // (pipelined on the one connection); the errors keep SQLite's order
        // (code A reported first).
        let (found_a, found_b, (a_over_b, b_over_a)) = futures::join!(
            find_concept(&client, &system_id, &req.code_a),
            find_concept(&client, &system_id, &req.code_b),
            closure_relation(&client, &system_id, &req.code_a, &req.code_b),
        );
        found_a?;
        found_b?;

        let outcome = if req.code_a == req.code_b {
            SubsumptionOutcome::Equivalent
        } else if a_over_b? {
            SubsumptionOutcome::Subsumes
        } else if b_over_a? {
            SubsumptionOutcome::SubsumedBy
        } else {
            SubsumptionOutcome::NotSubsumed
        };

        let response = SubsumesResponse { outcome };
        if let Ok(mut w) = self.subsumes_response_cache.write() {
            if crate::backends::cache_key_fits(&cache_key)
                && (w.len() < PG_SUBSUMES_RESPONSE_CACHE_MAX || w.contains_key(&cache_key))
            {
                w.insert(cache_key, Arc::new(response.clone()));
            }
        }
        Ok(response)
    }

    async fn code_system_version_for_url(
        &self,
        _ctx: &TenantContext,
        url: &str,
    ) -> Result<Option<String>, HtsError> {
        // Highest-stored version wins. Without ORDER BY, PostgreSQL returned
        // an arbitrary row (typically insertion order — for multi-version
        // CSes like overload, that's 1.0.0 instead of 2.0.0). The IG
        // `overload/validate-bad-unknown` fixture pins the latest version
        // in the response — sort DESC and LIMIT 1. Mirrors
        // sqlite/code_system.rs:651-655.
        if let Some(v) = self
            .meta
            .latest_version
            .read()
            .ok()
            .and_then(|g| g.get(url).cloned())
        {
            return Ok(v);
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let sql = format!(
            "SELECT version FROM code_systems WHERE url = $1 ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let row = client
            .cq_opt(&sql, &[&url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let v = row.and_then(|r| r.get::<_, Option<String>>(0));
        if let Ok(mut w) = self.meta.latest_version.write() {
            crate::backends::bounded_cache_insert(
                &mut *w,
                url.to_owned(),
                v.clone(),
                super::PG_META_CACHE_MAX,
            );
        }
        Ok(v)
    }

    /// Existence-only check that skips reading the row's `resource_json`
    /// blob — the trait default falls back to `search(url=…, count=1)`
    /// which pulls multi-MB CodeSystem bodies just to drop them. Mirrors
    /// the SQLite override at `sqlite/code_system.rs:679`; the SQLite
    /// version also memoises across calls via `cs_exists_cache()` and
    /// the PG impl will gain the same cache once the PG backend grows a
    /// per-instance cache map (tracked under the Phase 2 work).
    async fn code_system_exists(&self, _ctx: &TenantContext, url: &str) -> Result<bool, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let row = client
            .cq_one(
                "SELECT EXISTS(SELECT 1 FROM code_systems WHERE url = $1)",
                &[&url],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        Ok(row.get::<_, bool>(0))
    }

    async fn code_system_language(
        &self,
        _ctx: &TenantContext,
        url: &str,
    ) -> Result<Option<String>, HtsError> {
        if let Some(v) = self
            .meta
            .cs_language
            .read()
            .ok()
            .and_then(|g| g.get(url).cloned())
        {
            return Ok(v);
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let sql = format!(
            "SELECT resource_json->>'language' FROM code_systems \
             WHERE url = $1 ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let row = client
            .cq_opt(&sql, &[&url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let lang =
            crate::language::own_language(url, row.and_then(|r| r.get::<_, Option<String>>(0)));
        if let Ok(mut w) = self.meta.cs_language.write() {
            crate::backends::bounded_cache_insert(
                &mut *w,
                url.to_owned(),
                lang.clone(),
                super::PG_META_CACHE_MAX,
            );
        }
        Ok(lang)
    }

    async fn explore(
        &self,
        _ctx: &TenantContext,
        req: &crate::explore::ExploreRequest,
    ) -> Result<serde_json::Value, HtsError> {
        self.explore_impl(req).await
    }

    async fn stored_spelling(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        code: &str,
    ) -> Result<Option<String>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        super::value_set::stored_spelling(&client, &self.meta, url, version, code).await
    }

    async fn code_system_is_hierarchical(
        &self,
        _ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
    ) -> Result<bool, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        // Mirror the SQLite implementation: hierarchyMeaning='is-a' AND at least
        // one materialised parent/child edge. `$2 IS NULL` lets an unpinned
        // request match any version of the URL.
        let row = client
            .cq_opt(
                "SELECT 1 FROM code_systems s \
                 JOIN concept_hierarchy h ON h.system_id = s.id \
                 WHERE s.url = $1 \
                   AND ($2::text IS NULL OR s.version = $2) \
                   AND s.resource_json->>'hierarchyMeaning' = 'is-a' \
                 LIMIT 1",
                &[&url, &version],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        Ok(row.is_some())
    }

    async fn concept_designations(
        &self,
        _ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<ConceptDesignation>>, HtsError> {
        if codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let ids = self.system_ids_for_url(&client, system_url).await?;
        let rows = client
            .cq(
                "SELECT c.code, cd.language, cd.use_system, cd.use_code, cd.value
                 FROM concepts c
                 JOIN concept_designations cd ON cd.concept_id = c.id
                 WHERE c.system_id = ANY($1::text[])
                   AND c.code = ANY($2::text[])
                 ORDER BY cd.id",
                &[&ids, &codes],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let mut out: std::collections::HashMap<String, Vec<ConceptDesignation>> =
            std::collections::HashMap::new();
        for row in rows {
            let code: String = row.get(0);
            out.entry(code).or_default().push(ConceptDesignation {
                language: row.get(1),
                use_system: row.get(2),
                use_code: row.get(3),
                value: row.get(4),
                source: None,
            });
        }
        Ok(out)
    }

    async fn concept_property_values(
        &self,
        _ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
        properties: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<PropertyValue>>, HtsError> {
        if codes.is_empty() || properties.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        let ids = self.system_ids_for_url(&client, system_url).await?;
        let rows = client
            .cq(
                "SELECT c.code, cp.property, cp.value, cp.value_type
                 FROM concepts c
                 JOIN concept_properties cp ON cp.concept_id = c.id
                 WHERE c.system_id = ANY($1::text[])
                   AND c.code = ANY($2::text[])
                   AND cp.property = ANY($3::text[])
                 ORDER BY cp.id",
                &[&ids, &codes, &properties],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let mut out: std::collections::HashMap<String, Vec<PropertyValue>> =
            std::collections::HashMap::new();
        for row in rows {
            let code: String = row.get(0);
            out.entry(code).or_default().push(PropertyValue {
                code: row.get(1),
                value: row.get(2),
                value_type: row.get(3),
                description: None,
            });
        }

        // FHIR `definition` is stored as a column on `concepts` rather than
        // in concept_properties (it ships in a dedicated CodeSystem field).
        // When the caller asks for `property=definition`, surface the column
        // value so $expand emits it as a synthesised property — matches the
        // IG `parameters/parameters-expand-*-definitions*` fixtures. Mirrors
        // sqlite/code_system.rs:899-942.
        if properties.iter().any(|p| p == "definition") {
            let def_rows = client
                .cq(
                    "SELECT c.code, c.definition
                       FROM concepts c
                      WHERE c.system_id = ANY($1::text[])
                        AND c.code = ANY($2::text[])
                        AND c.definition IS NOT NULL",
                    &[&ids, &codes],
                )
                .await
                .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
            for row in def_rows {
                let code: String = row.get(0);
                let definition: String = row.get(1);
                let entry = out.entry(code).or_default();
                if !entry.iter().any(|property| property.code == "definition") {
                    entry.push(PropertyValue {
                        code: "definition".into(),
                        value_type: "string".into(),
                        value: definition,
                        description: None,
                    });
                }
            }
        }

        Ok(out)
    }

    async fn concept_expansion_flags(
        &self,
        _ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, ConceptExpansionFlags>, HtsError> {
        if codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // Per FHIR concept-properties IG, the standard `notSelectable` and
        // `inactive` properties' local CodeSystem.property.code can be ANY
        // local name (e.g. `not-selectable` with a hyphen in the
        // tx-ecosystem `notSelectable/` fixtures). Resolve via property[].uri
        // → local-code mapping when available; always fall back to the
        // canonical name so a CS that never declares property[] still
        // reports correctly. Mirrors sqlite/code_system.rs:980-1012.
        let abstract_codes = cs_abstract_property_codes(&client, &self.meta, system_url).await;
        let inactive_codes =
            cs_property_local_codes(&client, &self.meta, system_url, "inactive").await;

        // By system id and property name only, so that PostgreSQL has two
        // tables to plan; the values are checked below.
        let ids = self.system_ids_for_url(&client, system_url).await?;
        let mut names: Vec<&str> = abstract_codes
            .iter()
            .chain(&inactive_codes)
            .map(String::as_str)
            .collect();
        names.push("status");
        let rows = client
            .cq(
                "SELECT c.code, cp.property, cp.value
                 FROM concepts c
                 JOIN concept_properties cp ON cp.concept_id = c.id
                 WHERE c.system_id = ANY($1::text[])
                   AND c.code = ANY($2::text[])
                   AND cp.property = ANY($3::text[])",
                &[&ids, &codes, &names],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

        let mut out: std::collections::HashMap<String, ConceptExpansionFlags> =
            std::collections::HashMap::new();
        for row in rows {
            let code: String = row.get(0);
            let property: String = row.get(1);
            let value: Option<String> = row.get(2);
            let set = match (property.as_str(), value.as_deref()) {
                (p, Some("true")) => abstract_codes.iter().chain(&inactive_codes).any(|c| c == p),
                ("status", Some("retired" | "inactive")) => true,
                _ => false,
            };
            if !set {
                continue;
            }
            // `deprecated` is intentionally excluded: per the FHIR
            // concept-properties IG, deprecated codes are discouraged but
            // still active (act-class expansion fixtures rely on this —
            // deprecated codes survive `activeOnly=true` filtering).
            let flags = out.entry(code).or_default();
            if property == "status" || inactive_codes.iter().any(|c| c == &property) {
                flags.inactive = true;
            } else if abstract_codes.iter().any(|c| c == &property) {
                flags.is_abstract = true;
            }
        }
        Ok(out)
    }

    async fn count(
        &self,
        _ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<u64, HtsError> {
        self.count_search_matches("code_systems", query).await
    }

    /// Search CodeSystem resources by query parameters.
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
        super::search_table(&mut client, "code_systems", "CodeSystem", query, true).await
    }

    async fn concept_resource_entries(
        &self,
        _ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, serde_json::Value>, HtsError> {
        if codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // The codes the stored JSON carries are memoised per URL: most
        // large systems are stored without an inline concept[] tree, and a
        // request for a code the tree lacks needs no read at all.
        let known = self
            .meta
            .json_concept_codes
            .read()
            .ok()
            .and_then(|g| g.get(system_url).cloned());
        if let Some(known) = &known
            && !codes.iter().any(|c| known.contains(c))
        {
            return Ok(std::collections::HashMap::new());
        }

        // Read the base CodeSystem's resource_json (highest version), then
        // walk concept[] picking entries whose code is in the requested set.
        // Mirrors sqlite/code_system.rs:1436-1475.
        let sql = format!(
            "SELECT resource_json FROM code_systems \
             WHERE url = $1 AND content != 'supplement' \
             ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let row = client
            .cq_opt(&sql, &[&system_url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

        let mut out: std::collections::HashMap<String, serde_json::Value> =
            std::collections::HashMap::new();
        let json = row.and_then(|r| r.get::<_, Option<serde_json::Value>>(0));
        if let Some(v) = &json {
            walk_concepts(v, codes, &mut out);
        }
        if known.is_none() {
            let mut all = std::collections::HashSet::new();
            if let Some(v) = &json {
                collect_concept_codes(v, &mut all);
            }
            if let Ok(mut w) = self.meta.json_concept_codes.write() {
                crate::backends::bounded_cache_insert(
                    &mut *w,
                    system_url.to_owned(),
                    Arc::new(all),
                    super::PG_META_CACHE_MAX,
                );
            }
        }
        Ok(out)
    }

    async fn supplement_concept_entries(
        &self,
        _ctx: &TenantContext,
        supplement_urls: &[String],
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<serde_json::Value>>, HtsError> {
        if supplement_urls.is_empty() || codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // Mirrors sqlite/code_system.rs:1477-1532.
        let rows = client
            .cq(
                "SELECT resource_json FROM code_systems
                 WHERE url = ANY($1) AND content = 'supplement'",
                &[&supplement_urls],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

        let mut out: std::collections::HashMap<String, Vec<serde_json::Value>> =
            std::collections::HashMap::new();
        for row in rows {
            let Some(v) = row.get::<_, Option<serde_json::Value>>(0) else {
                continue;
            };
            let mut local: std::collections::HashMap<String, serde_json::Value> =
                std::collections::HashMap::new();
            walk_concepts(&v, codes, &mut local);
            for (code, entry) in local {
                out.entry(code).or_default().push(entry);
            }
        }
        Ok(out)
    }

    async fn supplement_target(
        &self,
        _ctx: &TenantContext,
        supplement_url: &str,
    ) -> Result<Option<SupplementInfo>, HtsError> {
        // Supplements live in the same code_systems table as any other CS;
        // distinguishing field is `content='supplement'` and a `supplements`
        // pointer in resource_json. Mirrors sqlite/code_system.rs:1208-1259.
        if let Some(v) = self
            .meta
            .supplement_target
            .read()
            .ok()
            .and_then(|g| g.get(supplement_url).cloned())
        {
            return Ok(v);
        }
        let v = self.supplement_target_uncached(supplement_url).await?;
        if let Ok(mut w) = self.meta.supplement_target.write() {
            crate::backends::bounded_cache_insert(
                &mut *w,
                supplement_url.to_owned(),
                v.clone(),
                super::PG_META_CACHE_MAX,
            );
        }
        Ok(v)
    }

    async fn supplements_for_system(
        &self,
        _ctx: &TenantContext,
        system_url: &str,
    ) -> Result<Vec<SupplementInfo>, HtsError> {
        if let Some(hit) = self
            .meta
            .supplements
            .read()
            .ok()
            .and_then(|g| g.get(system_url).cloned())
        {
            return Ok(hit);
        }
        let found = self.supplements_for_system_uncached(system_url).await?;
        if let Ok(mut w) = self.meta.supplements.write() {
            crate::backends::bounded_cache_insert(
                &mut *w,
                system_url.to_owned(),
                found.clone(),
                super::PG_META_CACHE_MAX,
            );
        }
        Ok(found)
    }

    async fn supplement_designations(
        &self,
        _ctx: &TenantContext,
        supplement_urls: &[String],
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<ConceptDesignation>>, HtsError> {
        if supplement_urls.is_empty() || codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // Mirrors sqlite/code_system.rs:1261-1345. The supplement rows are
        // resolved once (memo), so the per-request query is a two-table
        // point lookup.
        let systems = self
            .supplement_systems_with_codes(&client, supplement_urls, codes)
            .await?;
        if systems.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let ids: Vec<&str> = systems.iter().map(|(id, _)| id.as_str()).collect();
        let rows = client
            .cq(
                "SELECT c.system_id, c.code, cd.language, cd.use_system, cd.use_code, cd.value
                   FROM concepts c
                   JOIN concept_designations cd ON cd.concept_id = c.id
                  WHERE c.system_id = ANY($1::text[]) AND c.code = ANY($2::text[])
                  ORDER BY cd.id",
                &[&ids, &codes],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let source_of = |sid: &str| {
            systems
                .iter()
                .find(|(id, _)| id == sid)
                .map(|(_, src)| src.clone())
        };

        let mut out: std::collections::HashMap<String, Vec<ConceptDesignation>> =
            std::collections::HashMap::new();
        for row in rows {
            let sid: String = row.get(0);
            let code: String = row.get(1);
            out.entry(code).or_default().push(ConceptDesignation {
                language: row.get(2),
                use_system: row.get(3),
                use_code: row.get(4),
                value: row.get(5),
                source: source_of(&sid),
            });
        }
        Ok(out)
    }

    async fn supplement_property_values(
        &self,
        _ctx: &TenantContext,
        supplement_urls: &[String],
        codes: &[String],
        properties: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<PropertyValue>>, HtsError> {
        if supplement_urls.is_empty() || codes.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        // Empty `properties` slice = "every property" (lookup wildcard mode).
        // Mirrors sqlite/code_system.rs:1347-1434.
        let systems = self
            .supplement_systems_with_codes(&client, supplement_urls, codes)
            .await?;
        if systems.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let ids: Vec<&str> = systems.iter().map(|(id, _)| id.as_str()).collect();
        let rows = client
            .cq(
                "SELECT c.code, cp.property, cp.value, cp.value_type
                   FROM concepts c
                   JOIN concept_properties cp ON cp.concept_id = c.id
                  WHERE c.system_id = ANY($1::text[]) AND c.code = ANY($2::text[])
                    AND (cardinality($3::text[]) = 0 OR cp.property = ANY($3::text[]))
                  ORDER BY cp.id",
                &[&ids, &codes, &properties],
            )
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

        let mut out: std::collections::HashMap<String, Vec<PropertyValue>> =
            std::collections::HashMap::new();
        for row in rows {
            let code: String = row.get(0);
            out.entry(code).or_default().push(PropertyValue {
                code: row.get(1),
                value: row.get(2),
                value_type: row.get(3),
                description: None,
            });
        }
        Ok(out)
    }
}

/// Recursively walk `concept[]` arrays in a CodeSystem JSON value, accumulating
/// each concept whose `code` matches one of `codes` into `out`. Used to pull
/// the original concept JSON (with extensions, designations, properties) from
/// `resource_json` when that data isn't broken out into the SQL schema.
///
/// Mirrors `sqlite/code_system.rs:walk_concepts`.
fn walk_concepts(
    resource: &serde_json::Value,
    codes: &[String],
    out: &mut std::collections::HashMap<String, serde_json::Value>,
) {
    let Some(concepts) = resource.get("concept").and_then(|c| c.as_array()) else {
        return;
    };
    for c in concepts {
        if let Some(code) = c.get("code").and_then(|v| v.as_str())
            && codes.iter().any(|x| x == code)
            && !out.contains_key(code)
        {
            out.insert(code.to_string(), c.clone());
        }
        walk_concepts(c, codes, out);
    }
}

/// Every `code` in a CodeSystem JSON's (nested) `concept[]` tree.
fn collect_concept_codes(
    resource: &serde_json::Value,
    out: &mut std::collections::HashSet<String>,
) {
    let Some(concepts) = resource.get("concept").and_then(|c| c.as_array()) else {
        return;
    };
    for c in concepts {
        if let Some(code) = c.get("code").and_then(|v| v.as_str()) {
            out.insert(code.to_string());
        }
        collect_concept_codes(c, out);
    }
}

// ── Private DB helpers ─────────────────────────────────────────────────────────

/// Resolve a code system by URL, optional version, and optional date.
///
/// Returns `(id, name_or_url, version)`.
///
/// Mirrors the SQLite implementation: an unspecified version defaults to the
/// most recent (textual COALESCE-DESC), an explicit version with `.x` segments
/// (or a bare numeric prefix like `"1"`) matches the highest version that
/// shares the literal segments, and an exact version requires an exact match.
/// Read `content` for the row we actually resolved, keyed on its storage id.
///
/// Keyed on `id`, never on `url`: a canonical URL can have several rows, and the
/// caller has already chosen one. Re-deriving it from the URL is how the two
/// backends drifted apart.
async fn cs_content_for_system_id(client: &super::PgClient, system_id: &str) -> Option<String> {
    client
        .cq_opt(
            "SELECT content FROM code_systems WHERE id = $1",
            &[&system_id],
        )
        .await
        .ok()
        .flatten()
        .and_then(|r| r.get::<_, Option<String>>(0))
}

async fn resolve_code_system(
    client: &super::PgClient,
    url: &str,
    version: Option<&str>,
    date: Option<&str>,
) -> Result<(String, String, Option<String>), HtsError> {
    // Ordering is the shared `cs_precedence_order_by` — identical text to the
    // SQLite resolver, so the two backends cannot disagree about which row wins.
    let sql = format!(
        "SELECT id, COALESCE(name, url), version
         FROM code_systems
         WHERE url = $1
           AND ($2::text IS NULL OR (resource_json->>'date') <= $2)
         ORDER BY {}",
        crate::backends::cs_precedence_order_by("code_systems")
    );
    let rows = client
        .cq(&sql, &[&url, &date])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    if rows.is_empty() {
        return Err(HtsError::NotFound(format!("CodeSystem not found: {url}")));
    }
    let candidates: Vec<(String, String, Option<String>)> = rows
        .into_iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();

    match version {
        Some(ver) if ver.contains(".x") || ver == "x" || is_short_version(ver) => {
            select_best_version_match(&candidates, ver).ok_or_else(|| {
                HtsError::NotFound(format!("CodeSystem not found: {url} (version {ver})"))
            })
        }
        Some(ver) if crate::backends::code_system_version_is_current(ver) => {
            Ok(candidates.into_iter().next().expect("non-empty checked"))
        }
        Some(ver) => candidates
            .into_iter()
            .find(|(_, _, v)| v.as_deref() == Some(ver))
            .ok_or_else(|| {
                HtsError::NotFound(format!("CodeSystem not found: {url} (version {ver})"))
            }),
        None => Ok(candidates.into_iter().next().expect("non-empty checked")),
    }
}

fn is_short_version(ver: &str) -> bool {
    !ver.contains('.') && ver.chars().all(|c| c.is_ascii_digit())
}

fn select_best_version_match(
    candidates: &[(String, String, Option<String>)],
    pattern: &str,
) -> Option<(String, String, Option<String>)> {
    let pattern_segments: Vec<&str> = pattern.split('.').collect();
    candidates
        .iter()
        .filter(|(_, _, v)| match v {
            Some(actual) => version_matches(actual, &pattern_segments),
            None => false,
        })
        .max_by(|a, b| a.2.cmp(&b.2))
        .cloned()
}

fn version_matches(actual: &str, pattern_segments: &[&str]) -> bool {
    let actual_segments: Vec<&str> = actual.split('.').collect();
    if pattern_segments.len() > actual_segments.len() {
        return false;
    }
    pattern_segments
        .iter()
        .zip(actual_segments.iter())
        .all(|(p, a)| *p == "x" || *p == *a)
}

/// Look up a concept row by `(system_id, code)`.
///
/// Returns `(concept_id, display, definition)`.
async fn find_concept(
    client: &super::PgClient,
    system_id: &str,
    code: &str,
) -> Result<(i64, Option<String>, Option<String>), HtsError> {
    let row = super::query_text_opt(
        client,
        "SELECT id, display, definition FROM concepts
         WHERE system_id = $1 AND code = $2",
        &[&system_id, &code],
    )
    .await
    .map_err(|e| HtsError::StorageError(error_chain(&e)))?
    .ok_or_else(|| HtsError::NotFound(format!("Concept not found: {code}")))?;

    Ok((row.get(0), row.get(1), row.get(2)))
}

/// Fetch all properties for a concept.
async fn fetch_properties(
    client: &super::PgClient,
    system_id: &str,
    code: &str,
) -> Result<Vec<PropertyValue>, HtsError> {
    let rows = super::query_text(
        client,
        "SELECT p.property, p.value_type, p.value
           FROM concepts c JOIN concept_properties p ON p.concept_id = c.id
          WHERE c.system_id = $1 AND c.code = $2
          ORDER BY p.property, p.id",
        &[&system_id, &code],
    )
    .await
    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|row| PropertyValue {
            code: row.get(0),
            value_type: row.get(1),
            value: row.get(2),
            description: None,
        })
        .collect())
}

/// Raw rows behind the synthesised `$lookup` properties: parent edges, child
/// edges (each with the related concept's display) and whether a `status`
/// property marks the concept inactive — three queries issued concurrently.
async fn fetch_synthesised_rows(
    client: &super::PgClient,
    system_id: &str,
    code: &str,
) -> Result<SynthRows, HtsError> {
    let db = |e: tokio_postgres::Error| HtsError::StorageError(error_chain(&e));
    let (parents, children, inactive) = futures::try_join!(
        async {
            super::query_text(
                client,
                "SELECT h.parent_code, c.display
                     FROM concept_hierarchy h
                     LEFT JOIN concepts c
                            ON c.system_id = h.system_id AND c.code = h.parent_code
                     WHERE h.system_id = $1 AND h.child_code = $2
                     ORDER BY h.parent_code",
                &[&system_id, &code],
            )
            .await
            .map_err(db)
        },
        async {
            super::query_text(
                client,
                "SELECT h.child_code, c.display
                     FROM concept_hierarchy h
                     LEFT JOIN concepts c
                            ON c.system_id = h.system_id AND c.code = h.child_code
                     WHERE h.system_id = $1 AND h.parent_code = $2
                     ORDER BY h.child_code",
                &[&system_id, &code],
            )
            .await
            .map_err(db)
        },
        async {
            super::query_text(
                client,
                "SELECT EXISTS (
                     SELECT 1 FROM concept_properties cp
                     JOIN concepts c ON c.id = cp.concept_id
                     WHERE c.system_id = $1
                       AND c.code = $2
                       AND cp.property = 'status'
                       AND cp.value IN ('retired', 'deprecated', 'withdrawn', 'inactive')
                 )",
                &[&system_id, &code],
            )
            .await
            .map(|rows| rows.first().is_some_and(|r| r.get::<_, bool>(0)))
            .map_err(db)
        }
    )?;
    Ok(SynthRows {
        parents: parents.into_iter().map(|r| (r.get(0), r.get(1))).collect(),
        children: children.into_iter().map(|r| (r.get(0), r.get(1))).collect(),
        inactive,
    })
}

struct SynthRows {
    parents: Vec<(String, Option<String>)>,
    children: Vec<(String, Option<String>)>,
    inactive: bool,
}

/// Synthesise hierarchy- and status-derived properties for `$lookup` from
/// [`fetch_synthesised_rows`]: parents not already stored as explicit
/// `parent` properties, children, and `inactive` unless stored explicitly.
/// Mirrors the SQLite backend.
fn build_synthesised_properties(rows: SynthRows, stored: &[PropertyValue]) -> Vec<PropertyValue> {
    let stored_parent_codes: std::collections::HashSet<&str> = stored
        .iter()
        .filter(|p| p.code == "parent")
        .map(|p| p.value.as_str())
        .collect();
    let mut out = Vec::new();
    for (parent_code, display) in rows.parents {
        if stored_parent_codes.contains(parent_code.as_str()) {
            continue;
        }
        out.push(PropertyValue {
            code: "parent".into(),
            value_type: "code".into(),
            value: parent_code,
            description: display,
        });
    }
    for (child_code, display) in rows.children {
        out.push(PropertyValue {
            code: "child".into(),
            value_type: "code".into(),
            value: child_code,
            description: display,
        });
    }
    if !stored.iter().any(|p| p.code == "inactive") {
        out.push(PropertyValue {
            code: "inactive".into(),
            value_type: "boolean".into(),
            value: rows.inactive.to_string(),
            description: None,
        });
    }
    out
}

/// Fetch all designations for a concept.
async fn fetch_designations(
    client: &super::PgClient,
    system_id: &str,
    code: &str,
) -> Result<Vec<DesignationValue>, HtsError> {
    let rows = super::query_text(
        client,
        "SELECT d.language, d.use_system, d.use_code, d.value
           FROM concepts c JOIN concept_designations d ON d.concept_id = c.id
          WHERE c.system_id = $1 AND c.code = $2
          ORDER BY d.id",
        &[&system_id, &code],
    )
    .await
    .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    Ok(rows
        .into_iter()
        .map(|row| DesignationValue {
            language: row.get(0),
            use_system: row.get(1),
            use_code: row.get(2),
            value: row.get(3),
            source: None,
        })
        .collect())
}

/// Designations for `code` matching `lang` (BCP-47-aware, see
/// [`crate::language::lang_matches`]) from stored versions of the canonical
/// `url` *other than* `exclude_system_id`, taken from the newest such version
/// that has any (insertion order within that version is preserved so
/// preferred terms stay first).
async fn fetch_designations_cross_version(
    client: &super::PgClient,
    url: &str,
    code: &str,
    exclude_system_id: &str,
    lang: &str,
) -> Result<Vec<DesignationValue>, HtsError> {
    let sql = format!(
        "SELECT cd.language, cd.use_system, cd.use_code, cd.value, COALESCE(s.version, '') \
         FROM concept_designations cd \
         JOIN concepts c ON c.id = cd.concept_id \
         JOIN code_systems s ON s.id = c.system_id \
         WHERE s.url = $1 AND c.code = $2 AND s.id <> $3 \
         ORDER BY {}, cd.id",
        crate::backends::cs_precedence_order_by("s")
    );
    let rows = client
        .cq(&sql, &[&url, &code, &exclude_system_id])
        .await
        .map_err(|e| HtsError::StorageError(error_chain(&e)))?;

    // Language matching happens here rather than in SQL so the RFC 4647
    // fallback rules (`de-DE` → `de`, `de` → `de-CH`) apply.
    let lang_ok = |row: &tokio_postgres::Row| {
        row.get::<_, Option<String>>(0)
            .is_some_and(|l| crate::language::lang_matches(lang, &l))
    };
    let newest: String = match rows.iter().find(|r| lang_ok(r)) {
        Some(row) => row.get(4),
        None => return Ok(Vec::new()),
    };
    Ok(rows
        .into_iter()
        .filter(|row| row.get::<_, String>(4) == newest && lang_ok(row))
        .map(|row| DesignationValue {
            language: row.get(0),
            use_system: row.get(1),
            use_code: row.get(2),
            value: row.get(3),
            source: None,
        })
        .collect())
}

/// `(a is an ancestor of b, b is an ancestor of a)` from one closure query —
/// primary-key probes, as SQLite answers `$subsumes`. Only for a concept whose
/// closure is not built yet (no self-link) is the hierarchy walked instead.
async fn closure_relation(
    client: &super::PgClient,
    system_id: &str,
    code_a: &str,
    code_b: &str,
) -> (Result<bool, HtsError>, Result<bool, HtsError>) {
    let db = |e: tokio_postgres::Error| HtsError::StorageError(error_chain(&e));
    let row = match super::query_text_opt(
        client,
        "SELECT EXISTS(SELECT 1 FROM concept_closure
                        WHERE system_id = $1 AND ancestor_code = $2 AND descendant_code = $3),
                EXISTS(SELECT 1 FROM concept_closure
                        WHERE system_id = $1 AND ancestor_code = $3 AND descendant_code = $2),
                EXISTS(SELECT 1 FROM concept_closure
                        WHERE system_id = $1 AND ancestor_code = $3 AND descendant_code = $3),
                EXISTS(SELECT 1 FROM concept_closure
                        WHERE system_id = $1 AND ancestor_code = $2 AND descendant_code = $2)",
        &[&system_id, &code_a, &code_b],
    )
    .await
    {
        Ok(Some(r)) => r,
        Ok(None) => return (Ok(false), Ok(false)),
        Err(e) => {
            let msg = error_chain(&e);
            return (
                Err(HtsError::StorageError(msg.clone())),
                Err(HtsError::StorageError(msg)),
            );
        }
    };
    let (a_b, b_a, b_built, a_built): (bool, bool, bool, bool) =
        (row.get(0), row.get(1), row.get(2), row.get(3));
    let a_over_b = if a_b || b_built {
        Ok(a_b)
    } else {
        hierarchy_ancestor(client, system_id, code_a, code_b)
            .await
            .map_err(db)
    };
    let b_over_a = if b_a || a_built {
        Ok(b_a)
    } else {
        hierarchy_ancestor(client, system_id, code_b, code_a)
            .await
            .map_err(db)
    };
    (a_over_b, b_over_a)
}

/// Recursive walk of `concept_hierarchy` (closure not built yet).
async fn hierarchy_ancestor(
    client: &super::PgClient,
    system_id: &str,
    ancestor_code: &str,
    descendant_code: &str,
) -> Result<bool, tokio_postgres::Error> {
    let rows = super::query_text(
        client,
        "WITH RECURSIVE ancestors(code) AS (
             SELECT parent_code
             FROM   concept_hierarchy
             WHERE  system_id = $1 AND child_code = $3
             UNION
             SELECT h.parent_code
             FROM   concept_hierarchy h
             INNER JOIN ancestors a ON a.code = h.child_code
             WHERE  h.system_id = $1
         )
         SELECT 1 FROM ancestors WHERE code = $2 LIMIT 1",
        &[&system_id, &ancestor_code, &descendant_code],
    )
    .await?;
    Ok(!rows.is_empty())
}

/// Build a minimal synthetic FHIR resource JSON when `resource_json` is absent.
pub(super) fn build_synthetic_resource(
    resource_type: &str,
    id: &str,
    url: &str,
    version: Option<&str>,
    name: Option<&str>,
    title: Option<&str>,
    status: &str,
) -> serde_json::Value {
    let mut obj = serde_json::json!({
        "resourceType": resource_type,
        "id": id,
        "url": url,
        "status": status,
    });
    if let Some(v) = version {
        obj["version"] = v.into();
    }
    if let Some(n) = name {
        obj["name"] = n.into();
    }
    if let Some(t) = title {
        obj["title"] = t.into();
    }
    obj
}

impl PostgresTerminologyBackend {
    /// `supplements_for_system` without the memo.
    async fn supplements_for_system_uncached(
        &self,
        system_url: &str,
    ) -> Result<Vec<SupplementInfo>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;
        // Mirrors the SQLite twin: bare or `|version`-qualified target match,
        // one row per supplement URL in precedence order.
        let sql = format!(
            "SELECT url, version, resource_json->>'supplements', \
                    (resource_json->'extension')::text, \
                    (resource_json->>'caseSensitive')::boolean \
             FROM code_systems \
             WHERE content = 'supplement' \
               AND ((resource_json->>'supplements') = $1 \
                    OR (resource_json->>'supplements') LIKE $1 || '|%') \
             ORDER BY url, {}",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let rows = client
            .cq(&sql, &[&system_url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let mut out: Vec<SupplementInfo> = Vec::new();
        for r in rows {
            let url: String = r.get(0);
            let version: Option<String> = r.get(1);
            let supplements: Option<String> = r.get(2);
            let extension: Option<String> = r.get(3);
            let case_sensitive: Option<bool> = r.get(4);
            if out
                .iter()
                .any(|s| s.supplement_canonical.split('|').next() == Some(url.as_str()))
            {
                continue;
            }
            out.push(
                SupplementInfo {
                    target_url: system_url.to_owned(),
                    supplement_canonical: match version {
                        Some(v) => format!("{url}|{v}"),
                        None => url,
                    },
                    ..Default::default()
                }
                .with_meta(
                    supplements.as_deref(),
                    extension.as_deref(),
                    case_sensitive,
                ),
            );
        }
        Ok(out)
    }
}

impl PostgresTerminologyBackend {
    /// Storage ids of every `code_systems` row with this canonical URL
    /// (memoised; cleared with the other metadata).
    async fn system_ids_for_url(
        &self,
        client: &super::PgClient,
        url: &str,
    ) -> Result<Vec<String>, HtsError> {
        if let Some(v) = self
            .meta
            .url_system_ids
            .read()
            .ok()
            .and_then(|g| g.get(url).cloned())
        {
            return Ok(v);
        }
        let ids: Vec<String> = client
            .cq("SELECT id FROM code_systems WHERE url = $1", &[&url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?
            .into_iter()
            .map(|r| r.get(0))
            .collect();
        if let Ok(mut w) = self.meta.url_system_ids.write() {
            crate::backends::bounded_cache_insert(
                &mut *w,
                url.to_owned(),
                ids.clone(),
                super::PG_META_CACHE_MAX,
            );
        }
        Ok(ids)
    }

    /// [`Self::supplement_systems`] restricted to the supplements that define
    /// at least one of `codes`. Each supplement's code set is loaded once
    /// (memo), so a lookup of a code no supplement covers — the common case —
    /// needs no supplement query at all.
    async fn supplement_systems_with_codes(
        &self,
        client: &super::PgClient,
        urls: &[String],
        codes: &[String],
    ) -> Result<Vec<(String, String)>, HtsError> {
        let mut out = Vec::new();
        for (id, src) in self.supplement_systems(client, urls).await? {
            let cached = self
                .meta
                .supplement_codes
                .read()
                .ok()
                .and_then(|g| g.get(&id).cloned());
            let set = match cached {
                Some(set) => set,
                None => {
                    let set: Arc<std::collections::HashSet<String>> = Arc::new(
                        client
                            .cq("SELECT code FROM concepts WHERE system_id = $1", &[&id])
                            .await
                            .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                            .into_iter()
                            .map(|r| r.get(0))
                            .collect(),
                    );
                    if let Ok(mut w) = self.meta.supplement_codes.write() {
                        crate::backends::bounded_cache_insert(
                            &mut *w,
                            id.clone(),
                            set.clone(),
                            super::PG_META_CACHE_MAX,
                        );
                    }
                    set
                }
            };
            if codes.iter().any(|c| set.contains(c)) {
                out.push((id, src));
            }
        }
        Ok(out)
    }

    /// `(storage id, "url|version")` of the stored supplement CodeSystems
    /// with the given URLs (memoised; cleared with the other metadata).
    async fn supplement_systems(
        &self,
        client: &super::PgClient,
        urls: &[String],
    ) -> Result<Vec<(String, String)>, HtsError> {
        let mut out = Vec::new();
        for url in urls {
            let cached = self
                .meta
                .supplement_rows
                .read()
                .ok()
                .and_then(|g| g.get(url).cloned());
            let rows = match cached {
                Some(r) => r,
                None => {
                    let rows: Vec<(String, String)> = client
                        .cq(
                            "SELECT id, url, version FROM code_systems
                              WHERE url = $1 AND content = 'supplement'",
                            &[url],
                        )
                        .await
                        .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                        .into_iter()
                        .map(|r| {
                            let id: String = r.get(0);
                            let u: String = r.get(1);
                            let v: Option<String> = r.get(2);
                            let src = match v {
                                Some(v) => format!("{u}|{v}"),
                                None => u,
                            };
                            (id, src)
                        })
                        .collect();
                    if let Ok(mut w) = self.meta.supplement_rows.write() {
                        crate::backends::bounded_cache_insert(
                            &mut *w,
                            url.clone(),
                            rows.clone(),
                            super::PG_META_CACHE_MAX,
                        );
                    }
                    rows
                }
            };
            out.extend(rows);
        }
        Ok(out)
    }
}

impl PostgresTerminologyBackend {
    async fn supplement_target_uncached(
        &self,
        supplement_url: &str,
    ) -> Result<Option<SupplementInfo>, HtsError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|e| HtsError::StorageError(format!("Pool error: {}", error_chain(&e))))?;

        let sql = format!(
            "SELECT content, version, resource_json->>'supplements', \
                    (resource_json->'extension')::text, \
                    (resource_json->>'caseSensitive')::boolean \
             FROM code_systems \
             WHERE url = $1 \
             ORDER BY {} LIMIT 1",
            crate::backends::cs_precedence_order_by("code_systems")
        );
        let row = client
            .cq_opt(&sql, &[&supplement_url])
            .await
            .map_err(|e| HtsError::StorageError(error_chain(&e)))?;
        let Some(r) = row else { return Ok(None) };
        let content: String = r.get(0);
        if content != "supplement" {
            return Ok(None);
        }
        let version: Option<String> = r.get(1);
        let target: Option<String> = r.get(2);
        let extension: Option<String> = r.get(3);
        let case_sensitive: Option<bool> = r.get(4);
        let Some(target) = target else {
            return Ok(None);
        };
        // A supplement of `url|version` does not apply to a code system that
        // is only stored at other versions.
        let target_url = crate::tx_resources::bare(&target).to_owned();
        if let Some((_, pinned)) = target.split_once('|') {
            let applies: bool = client
                .cq_one(
                    "SELECT EXISTS(SELECT 1 FROM code_systems WHERE url = $1 AND version = $2)
                         OR NOT EXISTS(SELECT 1 FROM code_systems WHERE url = $1)",
                    &[&target_url, &pinned],
                )
                .await
                .map_err(|e| HtsError::StorageError(error_chain(&e)))?
                .get(0);
            if !applies {
                return Ok(None);
            }
        }
        let supplement_canonical = match version {
            Some(v) => format!("{supplement_url}|{v}"),
            None => supplement_url.to_owned(),
        };
        Ok(Some(
            SupplementInfo {
                target_url,
                supplement_canonical,
                ..Default::default()
            }
            .with_meta(Some(&target), extension.as_deref(), case_sensitive),
        ))
    }
}
