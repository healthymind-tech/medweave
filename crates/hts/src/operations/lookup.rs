//! Handlers for `CodeSystem/$lookup` — both type-level and instance-level.
//!
//! The lookup operation returns display name, designations, and arbitrary
//! concept properties for a single code in a given code system.  Two
//! addressing styles are supported:
//!
//! * **Type-level** — `GET /CodeSystem/$lookup?system=<url>&code=<code>` /
//!   `POST /CodeSystem/$lookup` with a FHIR `Parameters` body.
//! * **Instance-level** — `GET /CodeSystem/{id}/$lookup?code=<code>` /
//!   `POST /CodeSystem/{id}/$lookup` — resolves the canonical URL from the
//!   resource `id`, then delegates to the same logic as the type-level endpoint.
//!
//! ## Response shape
//!
//! All variants return a FHIR `Parameters` resource.  The mandatory `name`
//! parameter carries the CodeSystem's human name; optional parameters include
//! `version`, `display`, `property` (multi-valued), and `designation`
//! (multi-valued with language/use/value parts).
//!
//! ## FHIR specification
//!
//! <https://hl7.org/fhir/codesystem-operation-lookup.html>

use axum::{
    Json,
    extract::{Path, RawQuery, State},
    http::{HeaderMap, header},
    response::Response,
};
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use std::sync::Arc;

use crate::error::HtsError;
use crate::state::{
    AppState, LOOKUP_HANDLER_CACHE_MAX, LookupHandlerCache, NOT_FOUND_CACHE_MAX, NotFoundCache,
};
use crate::traits::{SupplementInfo, TerminologyBackend};
use crate::types::{DesignationValue, LookupRequest, PropertyValue};

use super::format::{fhir_respond, negotiate_format};
use super::params::{
    collect_str_params, extract_parameter_array, find_str_param, normalize_canonical_params,
    parse_query_string, property_value_part, query_params_to_fhir_params,
};

/// Parameters `$lookup` reads. A request carrying any other name is answered
/// without the handler caches, so a parameter the operation ignores cannot
/// mint a cache entry per value.
const LOOKUP_CACHE_PARAMS: &[&str] = &[
    "system",
    "code",
    "version",
    "displayLanguage",
    "expression",
    "property",
    "date",
    "useSupplement",
];

/// Build a canonical cache key for a `$lookup` request from its normalised
/// FHIR Parameters array.  Returns `None` when caching MUST be skipped:
///
/// * Any param carries a `resource` field — `$lookup` doesn't normally accept
///   inline resources, but defensively bail to keep the key compact.
/// * A param is missing its `name` (malformed input — slow path will reject).
/// * A param is not one of [`LOOKUP_CACHE_PARAMS`].
///
/// `_format` is left out of the key: it arrives here from a GET query string,
/// and the response format is applied after the cached value is produced.
///
/// Otherwise produces a string of compact-JSON fragments sorted by `name`,
/// pipe-separated.  Identical canonical inputs always collide on the same
/// key; semantically equivalent inputs that differ only in field order would
/// miss (worst case = a cold miss, never a wrong response).  Mirrors
/// `build_validate_code_cache_key` / `build_expand_cache_key`.
fn build_lookup_cache_key(params: &[Value]) -> Option<String> {
    let mut frags: Vec<(String, String)> = Vec::with_capacity(params.len());
    for p in params {
        let name = match p.get("name").and_then(|v| v.as_str()) {
            Some(n) => n,
            None => return None,
        };
        if p.get("resource").is_some() {
            return None;
        }
        if name == "_format" {
            continue;
        }
        if !LOOKUP_CACHE_PARAMS.contains(&name) {
            return None;
        }
        let frag = match serde_json::to_string(p) {
            Ok(s) => s,
            Err(_) => return None,
        };
        frags.push((name.to_string(), frag));
    }
    frags.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::with_capacity(frags.iter().map(|(_, f)| f.len() + 1).sum());
    for (i, (_, f)) in frags.iter().enumerate() {
        if i > 0 {
            out.push('|');
        }
        out.push_str(f);
    }
    Some(out)
}

/// Fetch a cached `$lookup` response by canonical key.
fn lookup_cache_get(cache: &LookupHandlerCache, key: &str) -> Option<Arc<Value>> {
    cache.read().ok()?.get(key).cloned()
}

/// Insert a successfully-built `$lookup` response into the per-AppState cache.
/// Drops new entries silently once the cache reaches
/// [`LOOKUP_HANDLER_CACHE_MAX`].
fn lookup_cache_put(cache: &LookupHandlerCache, key: String, value: Arc<Value>) {
    if let Ok(mut guard) = cache.write() {
        if guard.len() >= LOOKUP_HANDLER_CACHE_MAX {
            return;
        }
        guard.insert(key, value);
    }
}

/// Iter 7i — The message of the `NotFound` this canonical request key was
/// last answered with, when it is in the negative cache.
fn lookup_not_found_get(cache: &NotFoundCache, key: &str) -> Option<String> {
    cache.read().ok()?.get(key).cloned()
}

/// Iter 7i — Mark this canonical request key as definitively unknown until
/// the next bundle import wipes the cache. Bounded to
/// [`NOT_FOUND_CACHE_MAX`] entries so an adversary probing many unique
/// codes cannot grow the cache without bound.
fn lookup_not_found_put(cache: &NotFoundCache, key: String, message: String) {
    if let Ok(mut guard) = cache.write() {
        if guard.len() >= NOT_FOUND_CACHE_MAX {
            return;
        }
        guard.insert(key, message);
    }
}

/// Core lookup logic shared by all four public handlers.
///
/// Extracts `system`, `code`, and optional parameters (`version`,
/// `displayLanguage`, `expression`, `property`, `date`) from the normalised
/// `params` list, delegates to [`TerminologyBackend::lookup`], and assembles
/// the FHIR `Parameters` response.
///
/// ## Parameters
/// - `state` — application state holding the terminology backend.
/// - `params` — normalised FHIR parameter list (name/value pairs as JSON
///   objects).  Both POST body and GET query string params flow through this
///   function after normalisation by their respective callers.
///
/// ## Returns
/// A `serde_json::Value` representing a FHIR `Parameters` resource, or an
/// [`HtsError`] (400 when `system`/`code` are missing, 404 when the code is
/// not found, 501 when `expression` is supplied).
pub(crate) async fn process_lookup<B: TerminologyBackend>(
    state: &AppState<B>,
    params: Vec<Value>,
) -> Result<Value, HtsError> {
    super::params::ensure_scalar_params_within_limit(&params)?;
    // `system=X|V` is folded into `system=X` + `version=V` so the cache key and
    // the backend lookup agree on which CodeSystem version is meant.
    let mut params = params;
    normalize_canonical_params(&mut params, "system", Some("version"))?;
    // `version=http://snomed.info/sct/<module>[/version/<date>]` → the stored
    // SNOMED CT release it names.
    crate::operations::snomed_version::normalize_snomed_versions(
        state.backend(),
        &helios_persistence::tenant::TenantContext::system(),
        &mut params,
    )
    .await;
    // ── Handler-level response cache ─────────────────────────────────────────
    // Skips supplement resolution, the backend `lookup` call, the
    // `code_system_language` lookup, and FHIR Parameters assembly when the
    // same canonical params have produced a response earlier in this
    // AppState's lifetime.  Cleared on every bundle import / CRUD write via
    // `clear_expand_cache`. LK01-04 hot path: each of 2 000 distinct codes is
    // hit ~hundreds of times by 50 VUs over a 30 s run, so the warm-hit ratio
    // is overwhelmingly favourable.
    let cache_key = build_lookup_cache_key(&params);
    if let Some(ref key) = cache_key {
        // ── Iter 7i: positive cache first, then negative cache ──────────
        // LK05's pool of nonexistent codes hits the same ~200 keys
        // repeatedly across 50 VUs over 30 s. The positive cache always
        // misses on these. Without the negative cache, each request paid
        // for supplement resolution + backend lookup + the synthesized
        // designation assembly. With it, a warm-hit on the negative cache
        // returns NotFound in a few μs.
        if let Some(cached) = lookup_cache_get(&state.lookup_handler_cache, key) {
            return Ok((*cached).clone());
        }
        if let Some(message) = lookup_not_found_get(&state.lookup_not_found_cache, key) {
            // The message of the miss that filled the entry, so the cached
            // answer reads like the fresh one: an unknown CodeSystem is not
            // reported as an unknown code (upstream #2787).
            return Err(HtsError::NotFound(message));
        }
    }
    let result = snomed_lookup(state, params).await;
    match (&result, cache_key) {
        (Ok(value), Some(key)) => {
            lookup_cache_put(&state.lookup_handler_cache, key, Arc::new(value.clone()));
        }
        (Err(HtsError::NotFound(message)), Some(key)) => {
            lookup_not_found_put(&state.lookup_not_found_cache, key, message.clone());
        }
        _ => {}
    }
    result
}

/// `$lookup` with the SNOMED CT specifics: a post-coordinated expression is
/// looked up as its focus concept, then described as itself (see
/// [`crate::snomed::ops::lookup_response`]); every SNOMED CT response names
/// the description types, the attribute and value terms, and the concept's
/// effective time and module, and leaves the preferred-for-language
/// designations to the display.
async fn snomed_lookup<B: TerminologyBackend>(
    state: &AppState<B>,
    params: Vec<Value>,
) -> Result<Value, HtsError> {
    use crate::snomed::{SNOMED_URL, ops};
    if find_str_param(&params, "system").as_deref() != Some(SNOMED_URL) {
        return process_lookup_inner(state, params).await;
    }
    let code = find_str_param(&params, "code").unwrap_or_default();
    let version = find_str_param(&params, "version");
    let ctx = helios_persistence::tenant::TenantContext::system();
    let is_expression = code
        .contains(|c: char| matches!(c, ':' | '+' | '|' | '{' | '(' | '=') || c.is_whitespace());
    if is_expression {
        if let Some(model) = state
            .backend()
            .snomed_model(&ctx, SNOMED_URL, version.as_deref())
            .await?
        {
            return match ops::check(&model, &code) {
                ops::Checked::Invalid(reason) => {
                    Err(HtsError::Coded(Box::new(crate::error::CodedIssue {
                        code: "code-invalid",
                        tx_code: "invalid-code",
                        text: format!(
                            "Unknown code '{code}' in the CodeSystem '{SNOMED_URL}' version '{}': {reason}",
                            model.version.as_deref().unwrap_or_default()
                        ),
                        expression: Some("code".into()),
                    })))
                }
                ops::Checked::Valid { expr, display, .. } => {
                    let focus = expr.body.focus[0].id.clone();
                    let mut focus_params = params.clone();
                    focus_params.retain(|p| p.get("name").and_then(|v| v.as_str()) != Some("code"));
                    focus_params.push(json!({"name": "code", "valueCode": focus}));
                    let looked_up = process_lookup_inner(state, focus_params.clone()).await?;
                    let looked_up = snomed_lookup_details(state, &focus_params, looked_up).await;
                    Ok(ops::lookup_response(
                        &model, &code, &display, &expr, looked_up,
                    ))
                }
            };
        }
    }
    let looked_up = process_lookup_inner(state, params.clone()).await?;
    Ok(snomed_lookup_details(state, &params, looked_up).await)
}

/// The SNOMED CT details of a `$lookup` response (see [`snomed_lookup`]).
async fn snomed_lookup_details<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    mut value: Value,
) -> Value {
    use crate::snomed::SNOMED_URL;
    let ctx = helios_persistence::tenant::TenantContext::system();
    let code = find_str_param(params, "code").unwrap_or_default();
    let version = find_str_param(params, "version");
    let requested = collect_str_params(params, "property");
    let wanted = |p: &str| requested.is_empty() || requested.iter().any(|r| r == p || r == "*");
    let Some(list) = value.get_mut("parameter").and_then(|v| v.as_array_mut()) else {
        return value;
    };
    // Codes whose terms the properties need.
    let mut codes: Vec<String> = vec![code.clone()];
    let part_str = |parts: &[Value], name: &str| -> Option<String> {
        parts
            .iter()
            .find(|p| p.get("name").and_then(|v| v.as_str()) == Some(name))
            .and_then(|p| {
                ["valueCode", "valueString", "valueCoding"]
                    .iter()
                    .find_map(|k| p.get(*k))
                    .and_then(|v| {
                        v.as_str()
                            .map(str::to_string)
                            .or_else(|| v.get("code").and_then(|c| c.as_str()).map(str::to_string))
                    })
            })
    };
    for p in list.iter() {
        if p.get("name").and_then(|v| v.as_str()) != Some("property") {
            continue;
        }
        let Some(parts) = p.get("part").and_then(|v| v.as_array()) else {
            continue;
        };
        if let Some(c) = part_str(parts, "code") {
            if c.bytes().all(|b| b.is_ascii_digit()) {
                codes.push(c);
            }
        }
        if let Some(v) = part_str(parts, "value") {
            codes.push(v);
        }
    }
    let rows = state
        .backend()
        .snomed_concepts(&ctx, SNOMED_URL, version.as_deref(), &codes)
        .await
        .unwrap_or_default();
    let module = rows.get(&code).and_then(|info| info.row.module.clone());
    let module_display = match &module {
        Some(m) => state
            .backend()
            .snomed_concepts(
                &ctx,
                SNOMED_URL,
                version.as_deref(),
                std::slice::from_ref(m),
            )
            .await
            .ok()
            .and_then(|r| r.get(m).and_then(|i| i.display.clone())),
        None => None,
    };
    let display_of = |c: &str| rows.get(c).and_then(|i| i.display.clone());
    list.retain(|p| {
        p.get("name").and_then(|v| v.as_str()) != Some("designation")
            || !p
                .get("part")
                .and_then(|v| v.as_array())
                .is_some_and(|parts| {
                    parts.iter().any(|x| {
                        x.get("valueCoding")
                            .and_then(|c| c.get("code"))
                            .and_then(|c| c.as_str())
                            == Some("preferredForLanguage")
                    })
                })
    });
    // Designations in description id order.
    if let Some(info) = rows.get(&code) {
        let first = list
            .iter()
            .position(|p| p.get("name").and_then(|v| v.as_str()) == Some("designation"));
        if let Some(first) = first {
            let mut designations: Vec<Value> = Vec::new();
            list.retain(|p| {
                if p.get("name").and_then(|v| v.as_str()) == Some("designation") {
                    designations.push(p.clone());
                    false
                } else {
                    true
                }
            });
            let rank = |d: &Value| {
                let value = d
                    .get("part")
                    .and_then(|v| v.as_array())
                    .and_then(|parts| {
                        parts
                            .iter()
                            .find(|x| x.get("name").and_then(|v| v.as_str()) == Some("value"))
                    })
                    .and_then(|x| x.get("valueString"))
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                info.row
                    .terms
                    .iter()
                    .position(|t| t == value)
                    .unwrap_or(usize::MAX)
            };
            designations.sort_by_key(|d| rank(d));
            for (i, d) in designations.into_iter().enumerate() {
                list.insert(first + i, d);
            }
        }
    }
    for p in list.iter_mut() {
        let name = p
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let Some(parts) = p.get_mut("part").and_then(|v| v.as_array_mut()) else {
            continue;
        };
        if name == "designation" {
            for x in parts.iter_mut() {
                if let Some(coding) = x.get_mut("valueCoding") {
                    let use_code = coding
                        .get("code")
                        .and_then(|c| c.as_str())
                        .unwrap_or_default();
                    if let Some(n) = crate::snomed::description_type_name(use_code) {
                        coding["display"] = json!(n);
                    }
                }
            }
            continue;
        }
        if name != "property" {
            continue;
        }
        let prop = part_str(parts, "code").unwrap_or_default();
        let has = |parts: &Vec<Value>, n: &str| {
            parts
                .iter()
                .any(|x| x.get("name").and_then(|v| v.as_str()) == Some(n))
        };
        let attribute = prop.bytes().all(|b| b.is_ascii_digit()) && !prop.is_empty();
        if attribute && !has(parts, "code-display") {
            if let Some(d) = display_of(&prop) {
                parts.push(json!({"name": "code-display", "valueString": d}));
            }
        }
        if (attribute || prop == "parent" || prop == "child") && !has(parts, "description") {
            if let Some(d) = part_str(parts, "value").and_then(|v| display_of(&v)) {
                parts.push(json!({"name": "description", "valueString": d}));
            }
        }
    }
    if let Some(info) = rows.get(&code) {
        if wanted("effectiveTime") {
            if let Some(t) = info.row.effective_time.as_deref().filter(|t| t.len() == 8) {
                list.push(json!({"name": "property", "part": [
                    {"name": "code", "valueCode": "effectiveTime"},
                    {"name": "value", "valueDateTime": format!("{}-{}-{}", &t[..4], &t[4..6], &t[6..])},
                ]}));
            }
        }
        if wanted("module") || wanted("moduleId") {
            if let Some(m) = &module {
                let mut parts = vec![json!({"name": "code", "valueCode": "moduleId"})];
                if let Some(d) = &module_display {
                    parts.push(json!({"name": "description", "valueString": d}));
                }
                parts.push(json!({"name": "value", "valueCode": m}));
                list.push(json!({"name": "property", "part": parts}));
            }
        }
    }
    if let Ok(Some(model)) = state
        .backend()
        .snomed_model(&ctx, SNOMED_URL, version.as_deref())
        .await
    {
        crate::snomed::lookup::extend(&model, &code, &requested, list);
    }
    value
}

async fn process_lookup_inner<B: TerminologyBackend>(
    state: &AppState<B>,
    params: Vec<Value>,
) -> Result<Value, HtsError> {
    let system = find_str_param(&params, "system")
        .ok_or_else(|| HtsError::InvalidRequest("Missing required parameter: system".into()))?;

    let mut code = find_str_param(&params, "code")
        .ok_or_else(|| HtsError::InvalidRequest("Missing required parameter: code".into()))?;

    // UCUM: any well-formed unit expression, described from its atoms.
    if system == crate::ucum_validate::UCUM_URL {
        return ucum_lookup(state, &code).await;
    }
    // Language tags: described from the IANA subtag registry.
    if system == crate::bcp47::SYSTEM {
        return crate::bcp47::lookup(&code);
    }

    // NDC: answered from the NDC tables (see `crate::ndc`).
    if let Some(result) = crate::ndc::ops::lookup(state, &params).await {
        return result;
    }

    // `property` names what to return; `*` (or nothing) means everything.
    // `abstract` is reported whatever was asked for, so the backend is also
    // asked for `notSelectable`.
    let requested_properties = collect_str_params(&params, "property");
    let want_all_properties = requested_properties.iter().any(|p| p == "*");
    let property_filter: Option<Vec<String>> =
        if requested_properties.is_empty() || want_all_properties {
            None
        } else {
            Some(requested_properties.clone())
        };
    let mut backend_properties = requested_properties.clone();
    if property_filter.is_some() && !backend_properties.iter().any(|p| p == "notSelectable") {
        backend_properties.push("notSelectable".into());
    }
    let req = LookupRequest {
        system: system.clone(),
        code: code.clone(),
        version: find_str_param(&params, "version"),
        display_language: find_str_param(&params, "displayLanguage"),
        expression: find_str_param(&params, "expression"),
        properties: backend_properties,
        date: find_str_param(&params, "date"),
        use_supplements: collect_str_params(&params, "useSupplement"),
    };

    let ctx = TenantContext::system();

    // ── Resolve supplements ──────────────────────────────────────────────────
    // Accept any canonical-ish value type on `useSupplement`. For each,
    // verify it points at a stored CodeSystem with `content=supplement` whose
    // `supplements` URL matches the lookup `system`. Mismatches and unknown
    // supplements both reject with NotFound (issue.code=not-found) per the
    // IG fixtures.
    let mut supplement_inputs: Vec<String> =
        crate::operations::params::collect_use_supplements(&params);
    let mut applied_supplements: Vec<SupplementInfo> = Vec::new();
    // Supplements read from the request's `tx-resource`s (see
    // `crate::tx_supplements`), not from the store.
    let mut supplied_only: Vec<String> = Vec::new();
    for raw in &supplement_inputs {
        let bare = raw.split('|').next().unwrap_or(raw).to_string();
        let found = match crate::supplements::target_pinned(state.backend(), &ctx, raw).await? {
            None if !state.is_tx_overlay => {
                let info = crate::tx_supplements::target(&params, &bare);
                if info.is_some() {
                    supplied_only.push(bare.clone());
                }
                info
            }
            other => other,
        };
        match found {
            Some(info) if info.target_url == system => applied_supplements.push(info),
            _ => {
                return Err(HtsError::NotFound(format!(
                    "Required supplement not found: {bare}"
                )));
            }
        }
    }

    // Auto-apply every stored supplement of this CodeSystem (e.g. a zh-Hant
    // translation supplement) unless the operator turned that off
    // (`HTS_AUTO_SUPPLEMENTS=false`). Explicitly named supplements keep
    // precedence; discovered ones are appended once.
    {
        let cs_version = match req.version.clone() {
            Some(v) => Some(v),
            None => state
                .backend()
                .code_system_version_for_url(&ctx, &system)
                .await
                .unwrap_or_default(),
        };
        for info in crate::supplements::for_system(state.backend(), &ctx, &system)
            .await
            .unwrap_or_default()
        {
            let bare = info.url().to_string();
            if supplement_inputs
                .iter()
                .any(|s| s.split('|').next() == Some(bare.as_str()))
                || !crate::supplements::applies_unreferenced(state, &info, cs_version.as_deref())
            {
                continue;
            }
            supplement_inputs.push(info.supplement_canonical.clone());
            applied_supplements.push(info);
        }
        if !state.is_tx_overlay {
            // Reported ahead of the named ones (tx.fhir.org's order).
            let mut at = 0;
            for info in crate::tx_supplements::globals_for(&params, &system) {
                let bare = crate::tx_resources::bare(&info.supplement_canonical).to_string();
                if !supplement_inputs
                    .iter()
                    .any(|s| crate::tx_resources::bare(s) == bare)
                {
                    supplement_inputs.push(info.supplement_canonical.clone());
                    supplied_only.push(bare);
                    applied_supplements.insert(at, info);
                    at += 1;
                }
            }
        }
    }

    let display_language = find_str_param(&params, "displayLanguage");
    // A code users define (see crate::extension_codes).
    let mut ext_code: Option<crate::extension_codes::ExtCode> = None;
    let mut resp = match state.backend().lookup(&ctx, req.clone()).await {
        // Another case of a code of a case-insensitive CodeSystem.
        Err(HtsError::NotFound(msg)) => {
            match state
                .backend()
                .stored_spelling(&ctx, &system, req.version.as_deref(), &code)
                .await?
            {
                Some(stored) => {
                    code = stored.clone();
                    let req = LookupRequest {
                        code: stored,
                        ..req
                    };
                    state.backend().lookup(&ctx, req).await?
                }
                None => match crate::extension_codes::resolve(
                    state.backend(),
                    &ctx,
                    &system,
                    req.version.as_deref(),
                    &code,
                    None,
                    &applied_supplements,
                )
                .await
                {
                    Some(ext) => {
                        let resp = crate::types::LookupResponse {
                            name: ext.cs_name.clone().unwrap_or_else(|| system.clone()),
                            version: ext.cs_version.clone(),
                            display: Some(ext.display.clone()),
                            definition: None,
                            properties: vec![PropertyValue {
                                code: "inactive".into(),
                                value_type: "boolean".into(),
                                value: "false".into(),
                                description: None,
                            }],
                            designations: Vec::new(),
                        };
                        ext_code = Some(ext);
                        resp
                    }
                    None => return Err(HtsError::NotFound(msg)),
                },
            }
        }
        other => other?,
    };
    if system == crate::extension_codes::ISO_3166
        && resp.display.as_deref() == Some(crate::extension_codes::USER_ASSIGNED)
        && let Some(ext) = crate::extension_codes::resolve(
            state.backend(),
            &ctx,
            &system,
            resp.version.as_deref(),
            &code,
            resp.display.as_deref(),
            &applied_supplements,
        )
        .await
    {
        resp.display = Some(ext.display.clone());
        ext_code = Some(ext);
    }
    // The display an extension-codes supplement gives is that supplement's
    // designation, not the code system's own.
    let display_from_supplement = ext_code
        .as_ref()
        .is_some_and(|e| e.source != crate::extension_codes::Source::Placeholder);
    // Did the base CodeSystem already satisfy `displayLanguage`? (The backend
    // keeps only matching designations when the parameter is set.) Decides
    // whether a supplement designation may take over `display` below.
    let base_lang_matched = display_language.as_deref().is_some_and(|lang| {
        resp.designations.iter().any(|d| {
            d.language
                .as_deref()
                .is_some_and(|l| crate::language::lang_matches(lang, l))
        })
    });

    // Surface the default display as a synthesised "preferredForLanguage"
    // designation tagged with the CodeSystem's primary language. The IG
    // `parameters/parameters-lookup-supplement-*` fixtures expect this row,
    // and `simple/simple-lookup*` accepts it as optional.
    //
    // This used to call `CodeSystemOperations::search(...)` which selected
    // and parsed the entire `resource_json` blob just to read `.language` —
    // the dominant cost on the LK01-04 hot path under 50-VU load. The
    // dedicated trait method runs ONE `json_extract` query and is memoised
    // in a process-wide cache.
    let cs_language: Option<String> = state
        .backend()
        .code_system_language(&ctx, &system)
        .await
        .ok()
        .flatten();
    // A designation that names no language is in the CodeSystem's.
    if let Some(lang) = cs_language.as_deref() {
        for d in resp.designations.iter_mut() {
            if d.language.is_none() && d.source.is_none() {
                d.language = Some(lang.to_string());
            }
        }
    }
    // When `display` was translated it is no term in that language: the
    // code system's own display is.
    let own_display = if base_lang_matched {
        state
            .backend()
            .lookup(
                &ctx,
                LookupRequest {
                    system: system.clone(),
                    code: code.clone(),
                    version: resp.version.clone(),
                    display_language: None,
                    expression: None,
                    properties: Vec::new(),
                    date: None,
                    use_supplements: Vec::new(),
                },
            )
            .await
            .ok()
            .and_then(|r| r.display)
    } else {
        resp.display.clone()
    };
    let own_display = own_display.filter(|_| !display_from_supplement);
    if let (Some(lang), Some(disp)) = (cs_language.as_deref(), own_display) {
        let already = resp
            .designations
            .iter()
            .any(|d| d.language.as_deref() == Some(lang) && d.value == disp);
        if !already {
            resp.designations.push(DesignationValue {
                language: Some(lang.to_string()),
                use_system: None,
                use_code: None,
                value: disp,
                source: None,
            });
        }
    }

    // Merge supplement designations and properties (matched on concept code).
    if !applied_supplements.is_empty() {
        // The lookup keys for the supplement queries are the supplement CS
        // URLs themselves (not their `supplements` targets).
        let bare_supp_urls: Vec<String> = supplement_inputs
            .iter()
            .map(|s| s.split('|').next().unwrap_or(s).to_string())
            .collect();
        let codes = vec![code.clone()];

        // Designations: tag with `source = "url|version"` (set by the
        // backend). Append AFTER base designations so the IG fixture order
        // (base first, supplement last) is preserved.
        crate::supplements::check_case_sensitivity(
            state.backend(),
            &ctx,
            &system,
            resp.version.as_deref(),
            &applied_supplements,
        )
        .await?;
        let mut supp_desigs = crate::supplements::designations(
            state.backend(),
            &ctx,
            &system,
            resp.version.as_deref(),
            &bare_supp_urls,
            &codes,
        )
        .await
        .unwrap_or_default();
        for (k, list) in crate::tx_supplements::designations(&params, &supplied_only, &codes) {
            supp_desigs.entry(k).or_default().extend(list);
        }
        if let Some(list) = supp_desigs.get(&code) {
            for d in list {
                // Every designation a supplement in scope gives (FHIRsmith:
                // `displayLanguage` picks the display, it filters nothing).
                resp.designations.push(DesignationValue {
                    language: d.language.clone(),
                    use_system: d.use_system.clone(),
                    use_code: d.use_code.clone(),
                    value: d.value.clone(),
                    source: d.source.clone(),
                });
            }
            // When the base CodeSystem has no designation in the requested
            // language but a supplement does, that translation becomes the
            // display — the whole point of a translation supplement.
            if let Some(lang) = display_language.as_deref()
                && !base_lang_matched
                && let Some(idx) = crate::language::best_lang_match_index(
                    lang,
                    list.iter().map(|d| d.language.as_deref()),
                )
            {
                resp.display = Some(list[idx].value.clone());
            }
        }

        // Properties: when the caller asks for specific properties, scope
        // the supplement query to those names. Otherwise (no filter or
        // wildcard `*`) pass an empty list to mean "all properties".
        let requested_props_raw = collect_str_params(&params, "property");
        let want_all =
            requested_props_raw.is_empty() || requested_props_raw.iter().any(|p| p == "*");
        let prop_filter: Vec<String> = if want_all {
            Vec::new()
        } else {
            requested_props_raw
        };
        let supp_props = crate::supplements::property_values(
            state.backend(),
            &ctx,
            &system,
            resp.version.as_deref(),
            &bare_supp_urls,
            &codes,
            &prop_filter,
        )
        .await
        .unwrap_or_default();
        if let Some(list) = supp_props.get(&code) {
            for property in list {
                resp.properties.push(PropertyValue {
                    code: property.code.clone(),
                    // Reported with the type the supplement gives it.
                    value_type: property.value_type.clone(),
                    value: property.value.clone(),
                    description: None,
                });
            }
        }
        if let Some(list) =
            crate::tx_supplements::property_values(&params, &supplied_only, &codes, &prop_filter)
                .remove(&code)
        {
            resp.properties.extend(list);
        }
    }

    // The display of a parent or child is in the requested language as well.
    if let Some(lang) = display_language.as_deref() {
        let related: Vec<String> = resp
            .properties
            .iter()
            .filter(|p| matches!(p.code.as_str(), "parent" | "child"))
            .map(|p| p.value.clone())
            .collect();
        if !related.is_empty() {
            let backend = state.backend();
            let mut named = backend
                .concept_designations(&ctx, &system, &related)
                .await?;
            let supplements: Vec<String> = applied_supplements
                .iter()
                .map(|s| crate::tx_resources::bare(&s.supplement_canonical).to_owned())
                .collect();
            for (code, list) in backend
                .supplement_designations(&ctx, &supplements, &related)
                .await?
            {
                named.entry(code).or_default().extend(list);
            }
            for p in &mut resp.properties {
                if matches!(p.code.as_str(), "parent" | "child")
                    && let Some(list) = named.get(&p.value)
                    && let Some(i) = crate::language::translation_index(
                        lang,
                        cs_language.as_deref(),
                        list.iter().map(|d| d.language.as_deref()),
                    )
                {
                    p.description = Some(list[i].value.clone());
                }
            }
        }
    }

    // ── Build FHIR Parameters response ─────────────────────────────────────────
    let mut parameter: Vec<Value> = vec![json!({"name": "name", "valueString": resp.name})];

    let cs_label = match resp.version.as_deref() {
        Some(v) => format!("{system}|{v}"),
        None => system.to_string(),
    };
    if let Some(ver) = resp.version {
        parameter.push(json!({"name": "version", "valueString": ver}));
    }

    if let Some(display) = resp.display {
        parameter.push(json!({"name": "display", "valueString": display}));
    }

    // Top-level concept definition (free-form text from concepts.definition).
    // `definition` is a property too: only when asked for, if any were.
    let definition_wanted = property_filter
        .as_ref()
        .is_none_or(|f| f.iter().any(|p| p == "definition"));
    if let Some(def) = resp.definition.filter(|_| definition_wanted) {
        parameter.push(json!({"name": "definition", "valueString": def}));
    }

    // Echo back the system + code so the IG fixtures can confirm what we
    // looked up; also surface `abstract` from the notSelectable property
    // when set.
    parameter.push(json!({"name": "system", "valueUri": system}));
    parameter.push(json!({"name": "code", "valueCode": code}));
    let is_abstract = resp
        .properties
        .iter()
        .any(|p| p.code == "notSelectable" && p.value == "true");
    // `abstract` when the concept is abstract, or when every property was
    // asked for — then also as the `notSelectable` property (IG
    // `simple/simple-lookup-1`, `simple-lookup-zxx`).
    if is_abstract || want_all_properties {
        parameter.push(json!({"name": "abstract", "valueBoolean": is_abstract}));
    }
    if want_all_properties && !resp.properties.iter().any(|p| p.code == "notSelectable") {
        resp.properties.push(PropertyValue {
            code: "notSelectable".into(),
            value_type: "boolean".into(),
            value: "false".into(),
            description: None,
        });
    }
    if let Some(filter) = property_filter.as_ref() {
        // Only what was asked for, plus the notSelectable flag of an
        // abstract concept; designations are a property too.
        resp.properties.retain(|p| {
            filter.contains(&p.code) || (p.code == "notSelectable" && p.value == "true")
        });
        if !filter.iter().any(|p| p == "designation") {
            resp.designations.clear();
        }
    }
    // A single requested display language the code system has nothing in
    // (only for an explicit displayLanguage: Accept-Language is a standing
    // preference, not a request about this code).
    let from_header = crate::operations::params::find_bool_param(
        &params,
        crate::operations::expand::DISPLAY_LANGUAGE_FROM_HEADER,
    )
    .unwrap_or(false);
    if let Some(lang) = display_language
        .as_deref()
        .filter(|_| !from_header)
        .filter(|l| {
            !l.contains(',')
                && l.split('-').next().is_some_and(|p| {
                    (2..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic())
                })
        })
    {
        let has_lang = base_lang_matched
            || cs_language
                .as_deref()
                .is_some_and(|cl| crate::language::lang_matches(lang, cl))
            || resp.designations.iter().any(|d| {
                d.language
                    .as_deref()
                    .is_some_and(|dl| crate::language::lang_matches(lang, dl))
            });
        if !has_lang {
            parameter.push(json!({
                "name": "warning",
                "valueString": format!(
                    "There is no display in the language '{lang}' for the code '{code}' in \
                     {cs_label}, so the display is in the default language '{}'",
                    cs_language.as_deref().unwrap_or("en")
                ),
            }));
        }
    }

    crate::loinc_shape::lookup_properties(&system, &mut resp.properties);
    // A global extension-codes supplement nobody asked for is only reported
    // as used when it described the code (a global language pack always is).
    let contributed: Vec<String> = resp
        .designations
        .iter()
        .filter_map(|d| d.source.as_deref())
        .chain(ext_code.as_ref().and_then(|e| e.supplement.as_deref()))
        .map(|s| crate::tx_resources::bare(s).to_owned())
        .collect();
    let stated_supplements: Vec<String> =
        crate::operations::params::collect_use_supplements(&params)
            .iter()
            .map(|s| crate::tx_resources::bare(s).to_owned())
            .collect();
    applied_supplements.retain(|info| {
        !info.global
            || info.kind.as_deref() != Some("extension-codes")
            || stated_supplements.iter().any(|s| s == info.url())
            || contributed.iter().any(|s| s == info.url())
    });
    // Global supplements nobody asked for are reported first.
    applied_supplements
        .sort_by_key(|info| !info.global || stated_supplements.iter().any(|s| s == info.url()));

    for prop in resp.properties {
        // A Coding property is stored as the code of a concept of this
        // same system (LOINC part links: `SCALE_TYP` → `LP32888-7`).
        let value_part = if prop.value_type == "coding" {
            json!({"name": "value", "valueCoding": {"system": system, "code": prop.value}})
        } else {
            property_value_part(&prop.value_type, &prop.value)?
        };
        // code, description, value: the order the IG fixtures give them in
        let mut parts = vec![json!({"name": "code", "valueCode": prop.code})];
        if let Some(desc) = prop.description {
            parts.push(json!({"name": "description", "valueString": desc}));
        }
        parts.push(value_part);
        parameter.push(json!({"name": "property", "part": parts}));
    }

    for desig in resp.designations {
        let mut parts: Vec<Value> = vec![];

        if let Some(lang) = desig.language {
            parts.push(json!({"name": "language", "valueCode": lang}));
        }

        if desig.use_system.is_some() || desig.use_code.is_some() {
            parts.push(json!({
                "name": "use",
                "valueCoding": {
                    "system": desig.use_system,
                    "code": desig.use_code
                }
            }));
        }

        // FHIR `designation.source` part — points at the supplement CS
        // (`url|version`) that contributed this designation. Only present
        // for supplement-derived rows; base CS designations carry no source.
        if let Some(src) = desig.source {
            parts.push(json!({"name": "source", "valueCanonical": src}));
        }

        parts.push(json!({"name": "value", "valueString": desig.value}));
        parameter.push(json!({"name": "designation", "part": parts}));
    }

    // ── used-supplement parameters ───────────────────────────────────────────
    // Echo each applied supplement as a `used-supplement` parameter so the
    // caller can see which supplements actually contributed to the response
    // (matches IG fixture `parameters-lookup-supplement-good-response`).
    for info in &applied_supplements {
        parameter.push(json!({
            "name": "used-supplement",
            "valueCanonical": info.supplement_canonical,
        }));
    }

    Ok(json!({
        "resourceType": "Parameters",
        "parameter": parameter
    }))
}

/// `$lookup` of a UCUM unit expression (see [`crate::ucum`]): the code is its
/// own display, with its description (`(milligram) / (deciliter)`) and the
/// common units value set's name for it as designations.
async fn ucum_lookup<B: TerminologyBackend>(
    state: &AppState<B>,
    code: &str,
) -> Result<Value, HtsError> {
    use crate::ucum_validate::{UCUM_URL, is_valid_ucum_code};
    if !is_valid_ucum_code(code) {
        return Err(HtsError::coded(
            "code-invalid",
            "invalid-code",
            format!(
                "Unknown code '{code}' in the CodeSystem '{UCUM_URL}': {}",
                crate::ucum::error_message(code)
            ),
            Some("code"),
        ));
    }
    let version = crate::ucum::stored_version(state.backend()).await;
    let (common, _) = crate::ucum::common_units(state.backend()).await;
    let mut parameter = vec![
        json!({"name": "name", "valueString": "UCUM"}),
        json!({"name": "version", "valueString": version}),
        json!({"name": "display", "valueString": code}),
        json!({"name": "system", "valueUri": UCUM_URL}),
        json!({"name": "code", "valueCode": code}),
        json!({"name": "property", "part": [
            {"name": "code", "valueCode": "inactive"},
            {"name": "value", "valueBoolean": false}]}),
        json!({"name": "designation", "part": [
            {"name": "language", "valueCode": "en"},
            {"name": "value", "valueString": code}]}),
        json!({"name": "designation", "part": [
            {"name": "language", "valueCode": "en"},
            {"name": "value", "valueString": crate::ucum::description(code)}]}),
    ];
    if let Some(name) = common
        .iter()
        .find(|(c, _)| c == code)
        .and_then(|(_, d)| d.as_deref())
    {
        parameter.push(json!({"name": "designation", "part": [
            {"name": "language", "valueCode": "en"},
            {"name": "use", "valueCoding": {"system": "http://snomed.info/sct", "code": "900000000000013009"}},
            {"name": "value", "valueString": name}]}));
    }
    Ok(json!({"resourceType": "Parameters", "parameter": parameter}))
}

/// `POST /CodeSystem/$lookup`
///
/// Accepts a FHIR `Parameters` body.  The `system` (CodeSystem URL) and `code`
/// parameters are required; `version`, `displayLanguage`, `property`, and
/// `date` are optional.  Content negotiation via `Accept` header or `_format`
/// query parameter selects JSON or XML output.
pub async fn lookup_handler<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let mut params = extract_parameter_array(&body)?;
    crate::operations::expand::inject_accept_language(&headers, &mut params);
    Ok(fhir_respond(
        dispatch_tx!(state, params, process_lookup)?,
        format,
    ))
}

/// `GET /CodeSystem/$lookup?system=<url>&code=<code>`
///
/// URL query parameters are mapped to FHIR `Parameters` name/value pairs and
/// then processed identically to the POST form.  `system`, `version`,
/// `displayLanguage`, `property`, and `date` are all accepted.
pub async fn get_lookup_handler<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let pairs = parse_query_string(raw.as_deref().unwrap_or(""));
    let mut params = query_params_to_fhir_params(pairs);
    crate::operations::expand::inject_accept_language(&headers, &mut params);
    Ok(fhir_respond(process_lookup(&state, params).await?, format))
}

/// Inject (or replace) the `system` parameter in a FHIR params list.
///
/// Used by the instance-level handlers (`/CodeSystem/{id}/$lookup`) to ensure
/// the canonical URL resolved from the resource `id` always takes precedence
/// over any `system` value the caller may have supplied.
///
/// ## Parameters
/// - `params` — existing parameter list (may contain a `system` entry).
/// - `system` — canonical URL resolved from the CodeSystem's logical `id`.
///
/// ## Returns
/// A new params list with the resolved `system` prepended and any prior
/// `system` entry removed.
fn inject_system(mut params: Vec<Value>, system: String) -> Vec<Value> {
    params.retain(|p| p.get("name").and_then(|v| v.as_str()) != Some("system"));
    let mut with_system = vec![json!({"name": "system", "valueUri": system})];
    with_system.append(&mut params);
    with_system
}

/// `POST /CodeSystem/{id}/$lookup`
///
/// Instance-level variant of `$lookup`.  Resolves the CodeSystem canonical URL
/// from its FHIR logical `id`, injects it as the `system` parameter (overriding
/// any caller-supplied value), and delegates to the same processing pipeline as
/// the type-level endpoint.
///
/// Returns 404 when no CodeSystem with the given `id` is found.
pub async fn lookup_by_id_post<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let system = state
        .backend()
        .resource_url_by_id("CodeSystem", &id)
        .ok_or_else(|| HtsError::NotFound(format!("CodeSystem/{id}")))?;

    let raw_params = body
        .and_then(|Json(v)| extract_parameter_array(&v).ok())
        .unwrap_or_default();
    let mut params = inject_system(raw_params, system);
    crate::operations::expand::inject_accept_language(&headers, &mut params);
    Ok(fhir_respond(
        dispatch_tx!(state, params, process_lookup)?,
        format,
    ))
}

/// `GET /CodeSystem/{id}/$lookup?code=<code>`
///
/// Instance-level GET variant.  Resolves the CodeSystem canonical URL from its
/// FHIR logical `id` and merges it with the query-string parameters before
/// dispatching to the shared lookup pipeline.
///
/// Returns 404 when no CodeSystem with the given `id` is found.
pub async fn get_lookup_by_id<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let system = state
        .backend()
        .resource_url_by_id("CodeSystem", &id)
        .ok_or_else(|| HtsError::NotFound(format!("CodeSystem/{id}")))?;

    let pairs = parse_query_string(raw.as_deref().unwrap_or(""));
    let params = query_params_to_fhir_params(pairs);
    let mut params = inject_system(params, system);
    crate::operations::expand::inject_accept_language(&headers, &mut params);
    Ok(fhir_respond(process_lookup(&state, params).await?, format))
}

// ── Tests ──────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Body, http::Request, routing::post};
    use tower::ServiceExt;

    use crate::backends::sqlite::SqliteTerminologyBackend;
    use crate::state::AppState;

    #[test]
    fn cache_key_is_refused_for_a_parameter_lookup_does_not_read() {
        let recognised = vec![
            json!({"name": "system", "valueUri": "http://example.org/cs"}),
            json!({"name": "code", "valueCode": "ABC"}),
            json!({"name": "version", "valueString": "1.0"}),
            json!({"name": "displayLanguage", "valueCode": "fr"}),
            json!({"name": "property", "valueCode": "inactive"}),
            json!({"name": "date", "valueDateTime": "2024-01-01"}),
            json!({"name": "useSupplement", "valueCanonical": "http://example.org/supp"}),
        ];
        assert!(build_lookup_cache_key(&recognised).is_some());

        let mut with_junk = recognised.clone();
        with_junk.push(json!({"name": "junk", "valueString": "1"}));
        assert!(build_lookup_cache_key(&with_junk).is_none());
    }

    #[test]
    fn cache_key_does_not_depend_on_the_format_parameter() {
        let plain = vec![
            json!({"name": "system", "valueString": "http://example.org/cs"}),
            json!({"name": "code", "valueString": "ABC"}),
        ];
        let mut with_format = plain.clone();
        with_format.push(json!({"name": "_format", "valueString": "xml"}));
        assert_eq!(
            build_lookup_cache_key(&plain),
            build_lookup_cache_key(&with_format)
        );
    }

    /// Requests that differ only in a parameter `$lookup` ignores are answered
    /// but occupy no slot in the positive or the negative handler cache.
    #[tokio::test]
    async fn throwaway_parameters_do_not_fill_the_handler_caches() {
        let state = make_state();
        for n in 0..5 {
            let found = vec![
                json!({"name": "system", "valueUri": "http://example.org/cs"}),
                json!({"name": "code", "valueCode": "ABC"}),
                json!({"name": "junk", "valueString": n.to_string()}),
            ];
            assert!(process_lookup(&state, found).await.is_ok());
            let missing = vec![
                json!({"name": "system", "valueUri": "http://example.org/cs"}),
                json!({"name": "code", "valueCode": "NOPE"}),
                json!({"name": "junk", "valueString": n.to_string()}),
            ];
            assert!(matches!(
                process_lookup(&state, missing).await,
                Err(HtsError::NotFound(_))
            ));
        }
        assert!(state.lookup_handler_cache.read().unwrap().is_empty());
        assert!(state.lookup_not_found_cache.read().unwrap().is_empty());

        for format in ["json", "xml"] {
            let found = vec![
                json!({"name": "system", "valueUri": "http://example.org/cs"}),
                json!({"name": "code", "valueCode": "ABC"}),
                json!({"name": "_format", "valueString": format}),
            ];
            assert!(process_lookup(&state, found).await.is_ok());
            let missing = vec![
                json!({"name": "system", "valueUri": "http://example.org/cs"}),
                json!({"name": "code", "valueCode": "NOPE"}),
                json!({"name": "_format", "valueString": format}),
            ];
            assert!(process_lookup(&state, missing).await.is_err());
        }
        assert_eq!(state.lookup_handler_cache.read().unwrap().len(), 1);
        assert_eq!(state.lookup_not_found_cache.read().unwrap().len(), 1);
    }

    fn make_state() -> AppState<SqliteTerminologyBackend> {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        {
            let conn = backend.pool().get().unwrap();
            conn.execute_batch(
                "INSERT INTO code_systems
                     (id, url, version, name, status, content, created_at, updated_at)
                 VALUES ('cs1', 'http://example.org/cs', '1.0', 'Example CS',
                         'active', 'complete', '2024-01-01', '2024-01-01');

                 INSERT INTO concepts (id, system_id, code, display)
                 VALUES (1, 'cs1', 'ABC', 'Alpha Beta Charlie');

                 INSERT INTO concept_properties (concept_id, property, value_type, value)
                 VALUES (1, 'inactive', 'boolean', 'false');

                 INSERT INTO concept_designations (concept_id, language, use_system, use_code, value)
                 VALUES (1, 'fr', NULL, NULL, 'Alpha Bêta Charlie');",
            )
            .unwrap();
        }
        AppState::new(backend)
    }

    fn make_app() -> Router {
        Router::new()
            .route(
                "/CodeSystem/$lookup",
                post(lookup_handler::<SqliteTerminologyBackend>)
                    .get(get_lookup_handler::<SqliteTerminologyBackend>),
            )
            .with_state(make_state())
    }

    async fn post_json(app: Router, uri: &str, body: Value) -> axum::response::Response {
        app.oneshot(
            Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap()
    }

    async fn body_json(response: axum::response::Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn lookup_valid_code_returns_200_and_display() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 200);

        let json = body_json(resp).await;
        assert_eq!(json["resourceType"], "Parameters");

        let params = json["parameter"].as_array().unwrap();
        let display_param = params.iter().find(|p| p["name"] == "display").unwrap();
        assert_eq!(display_param["valueString"], "Alpha Beta Charlie");
    }

    #[tokio::test]
    async fn lookup_accept_language_header_selects_designation_display() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/CodeSystem/$lookup")
                    .header("content-type", "application/json")
                    .header("accept-language", "fr, en;q=0.8")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);

        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let display_param = params.iter().find(|p| p["name"] == "display").unwrap();
        assert_eq!(display_param["valueString"], "Alpha Bêta Charlie");
    }

    /// A realistic browser header carries a region-qualified primary tag
    /// (`fr-FR`); the stored designation is tagged bare `fr`. RFC 4647
    /// truncation must bridge the two.
    #[tokio::test]
    async fn lookup_accept_language_regional_tag_falls_back_to_base_language() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/CodeSystem/$lookup")
                    .header("content-type", "application/json")
                    .header("accept-language", "fr-FR,fr;q=0.9,en;q=0.8")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);

        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let display_param = params.iter().find(|p| p["name"] == "display").unwrap();
        assert_eq!(display_param["valueString"], "Alpha Bêta Charlie");
    }

    #[tokio::test]
    async fn lookup_explicit_display_language_wins_over_accept_language_header() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"},
                {"name": "displayLanguage", "valueCode": "en"}
            ]
        });

        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/CodeSystem/$lookup")
                    .header("content-type", "application/json")
                    .header("accept-language", "fr")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let display_param = params.iter().find(|p| p["name"] == "display").unwrap();
        // No `en` designation exists, so the default display is kept — the
        // injected header must NOT have overridden the explicit parameter.
        assert_eq!(display_param["valueString"], "Alpha Beta Charlie");
    }

    #[tokio::test]
    async fn get_lookup_accept_language_header_selects_designation_display() {
        let app = make_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/CodeSystem/$lookup?system=http%3A%2F%2Fexample.org%2Fcs&code=ABC")
                    .header("accept-language", "fr")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);

        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let display_param = params.iter().find(|p| p["name"] == "display").unwrap();
        assert_eq!(display_param["valueString"], "Alpha Bêta Charlie");
    }

    #[tokio::test]
    async fn lookup_returns_cs_name() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        let json = body_json(resp).await;

        let params = json["parameter"].as_array().unwrap();
        let name_param = params.iter().find(|p| p["name"] == "name").unwrap();
        assert_eq!(name_param["valueString"], "Example CS");
    }

    #[tokio::test]
    async fn lookup_returns_properties() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        let json = body_json(resp).await;

        let params = json["parameter"].as_array().unwrap();
        let prop_param = params.iter().find(|p| p["name"] == "property").unwrap();
        let parts = prop_param["part"].as_array().unwrap();
        let code_part = parts.iter().find(|p| p["name"] == "code").unwrap();
        assert_eq!(code_part["valueCode"], "inactive");
    }

    #[tokio::test]
    async fn lookup_returns_designation() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        let json = body_json(resp).await;

        let params = json["parameter"].as_array().unwrap();
        let desig_param = params.iter().find(|p| p["name"] == "designation").unwrap();
        let parts = desig_param["part"].as_array().unwrap();
        let lang_part = parts.iter().find(|p| p["name"] == "language").unwrap();
        assert_eq!(lang_part["valueCode"], "fr");
    }

    #[tokio::test]
    async fn lookup_unknown_code_returns_404() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"},
                {"name": "code", "valueCode": "UNKNOWN"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn lookup_missing_system_returns_400() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "code", "valueCode": "ABC"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 400);
    }

    #[tokio::test]
    async fn lookup_missing_code_returns_400() {
        let app = make_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/cs"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 400);
    }

    #[tokio::test]
    async fn lookup_wrong_resource_type_returns_400() {
        let app = make_app();
        let body = json!({
            "resourceType": "Patient",
            "parameter": []
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 400);
    }

    // ── useSupplement ─────────────────────────────────────────────────────────
    //
    // Mirror the IG `parameters/parameters-lookup-supplement-good` fixture: a
    // supplement defines an alternate display ("ectenoot") for code1 in the
    // base CS; the lookup response must include that designation tagged with
    // `source = supplement_url|version` plus a `used-supplement` parameter
    // echoing the applied supplement.
    fn make_supplement_app() -> Router {
        make_supplement_app_with(supplement_backend(), true)
    }

    fn make_supplement_app_strict() -> Router {
        make_supplement_app_with(supplement_backend(), false)
    }

    /// Base CodeSystem `extensions` + supplement `supplement` contributing a
    /// Dutch designation for `code1`.
    fn supplement_backend() -> SqliteTerminologyBackend {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        {
            let conn = backend.pool().get().unwrap();
            conn.execute_batch(
                "INSERT INTO code_systems
                     (id, url, version, name, status, content, created_at, updated_at, resource_json)
                 VALUES ('base', 'http://hl7.org/fhir/test/CodeSystem/extensions', '5.0.0',
                         'ExtensionsTestCodeSystem', 'active', 'complete',
                         '2024-01-01', '2024-01-01',
                         '{\"resourceType\":\"CodeSystem\",\"url\":\"http://hl7.org/fhir/test/CodeSystem/extensions\"}');

                 INSERT INTO code_systems
                     (id, url, version, name, status, content, created_at, updated_at, resource_json)
                 VALUES ('supp', 'http://hl7.org/fhir/test/CodeSystem/supplement', '0.1.1',
                         'SupplementToExtensionsTestCodeSystem', 'active', 'supplement',
                         '2024-01-01', '2024-01-01',
                         '{\"resourceType\":\"CodeSystem\",\"url\":\"http://hl7.org/fhir/test/CodeSystem/supplement\",\"supplements\":\"http://hl7.org/fhir/test/CodeSystem/extensions\"}');

                 INSERT INTO concepts (id, system_id, code, display)
                 VALUES (1, 'base', 'code1', 'Display 1'),
                        (2, 'supp', 'code1', NULL);

                 INSERT INTO concept_designations (concept_id, language, use_system, use_code, value)
                 VALUES (2, 'nl', NULL, NULL, 'ectenoot');",
            )
            .unwrap();
        }
        backend
    }

    /// `auto_supplements=false` restores the strict FHIR behaviour where a
    /// supplement applies only when named (`useSupplement`).
    fn make_supplement_app_with(
        backend: SqliteTerminologyBackend,
        auto_supplements: bool,
    ) -> Router {
        let state = AppState::new(backend).with_auto_supplements(auto_supplements);
        Router::new()
            .route(
                "/CodeSystem/$lookup",
                post(lookup_handler::<SqliteTerminologyBackend>)
                    .get(get_lookup_handler::<SqliteTerminologyBackend>),
            )
            .with_state(state)
    }

    async fn get(app: Router, uri: &str) -> axum::response::Response {
        app.oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn has_designation(json: &Value, value: &str) -> bool {
        json["parameter"].as_array().unwrap().iter().any(|p| {
            p["name"] == "designation"
                && p["part"]
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|q| q["valueString"] == value))
        })
    }

    /// GET turns every query parameter into a `valueString`; `useSupplement`
    /// must still be honoured (it was read from valueCanonical/valueUri only,
    /// so GET silently dropped it).
    #[tokio::test]
    async fn get_lookup_honours_use_supplement() {
        let app = make_supplement_app_strict();
        let base =
            "/CodeSystem/$lookup?system=http://hl7.org/fhir/test/CodeSystem/extensions&code=code1";
        let without = body_json(get(app.clone(), base).await).await;
        assert!(!has_designation(&without, "ectenoot"), "{without}");

        let resp = get(
            app.clone(),
            &format!("{base}&useSupplement=http://hl7.org/fhir/test/CodeSystem/supplement"),
        )
        .await;
        assert_eq!(resp.status(), 200);
        let json = body_json(resp).await;
        assert!(has_designation(&json, "ectenoot"), "{json}");
        assert!(
            json["parameter"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["name"] == "used-supplement"),
            "{json}"
        );

        let resp = get(
            app,
            &format!("{base}&useSupplement=http://does-not-exist/cs"),
        )
        .await;
        assert_eq!(
            resp.status(),
            404,
            "unknown supplement must be rejected on GET too"
        );
    }

    /// Build an app with a small hierarchy so we can exercise the synthesised
    /// `parent` / `child` properties and the top-level `definition` parameter
    /// emitted by `process_lookup` for `property=*` requests (mirroring the
    /// IG simple-lookup fixture shape).
    fn make_hierarchical_app() -> Router {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        {
            let conn = backend.pool().get().unwrap();
            conn.execute_batch(
                "INSERT INTO code_systems
                     (id, url, version, name, status, content, created_at, updated_at)
                 VALUES ('cs-h', 'http://example.org/h', '0.1.0', 'HierCS',
                         'active', 'complete', '2024-01-01', '2024-01-01');

                 INSERT INTO concepts (id, system_id, code, display, definition)
                 VALUES (10, 'cs-h', 'top',  'Top display',  NULL),
                        (11, 'cs-h', 'mid',  'Middle display', 'Middle definition'),
                        (12, 'cs-h', 'leaf', 'Leaf display', NULL);

                 INSERT INTO concept_hierarchy (system_id, parent_code, child_code)
                 VALUES ('cs-h', 'top', 'mid'),
                        ('cs-h', 'mid', 'leaf');",
            )
            .unwrap();
        }
        let state = AppState::new(backend);
        Router::new()
            .route(
                "/CodeSystem/$lookup",
                post(lookup_handler::<SqliteTerminologyBackend>),
            )
            .with_state(state)
    }

    #[tokio::test]
    async fn lookup_with_use_supplement_includes_designation_with_source() {
        let app = make_supplement_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://hl7.org/fhir/test/CodeSystem/extensions"},
                {"name": "code", "valueCode": "code1"},
                {"name": "useSupplement", "valueCanonical": "http://hl7.org/fhir/test/CodeSystem/supplement"}
            ]
        });
        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 200);
        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();

        // Designation with value "ectenoot" and a source pointing back at
        // the supplement canonical (with version).
        let supp_desig = params
            .iter()
            .filter(|p| p["name"] == "designation")
            .find(|p| {
                p["part"]
                    .as_array()
                    .map(|parts| parts.iter().any(|q| q["valueString"] == "ectenoot"))
                    .unwrap_or(false)
            })
            .expect("supplement designation should appear");
        let parts = supp_desig["part"].as_array().unwrap();
        let source = parts
            .iter()
            .find(|p| p["name"] == "source")
            .expect("designation.source part required for supplement-derived rows");
        assert_eq!(
            source["valueCanonical"],
            "http://hl7.org/fhir/test/CodeSystem/supplement|0.1.1",
        );

        // used-supplement parameter at top level.
        let used = params
            .iter()
            .find(|p| p["name"] == "used-supplement")
            .expect("used-supplement parameter expected");
        assert_eq!(
            used["valueCanonical"],
            "http://hl7.org/fhir/test/CodeSystem/supplement|0.1.1",
        );
    }

    #[tokio::test]
    async fn lookup_auto_applies_stored_supplement_by_default() {
        let app = make_supplement_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://hl7.org/fhir/test/CodeSystem/extensions"},
                {"name": "code", "valueCode": "code1"}
            ]
        });
        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let has_ectenoot = params.iter().any(|p| {
            p["name"] == "designation"
                && p["part"]
                    .as_array()
                    .map(|parts| parts.iter().any(|q| q["valueString"] == "ectenoot"))
                    .unwrap_or(false)
        });
        assert!(
            has_ectenoot,
            "stored supplement must be auto-applied: {json}"
        );
        assert!(
            params.iter().any(|p| p["name"] == "used-supplement"
                && p["valueCanonical"] == "http://hl7.org/fhir/test/CodeSystem/supplement|0.1.1"),
            "{json}"
        );
    }

    #[tokio::test]
    async fn lookup_without_use_supplement_omits_supplement_designation() {
        // Strict mode (`HTS_AUTO_SUPPLEMENTS=false`): supplements apply only
        // when named explicitly.
        let app = make_supplement_app_strict();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://hl7.org/fhir/test/CodeSystem/extensions"},
                {"name": "code", "valueCode": "code1"}
            ]
        });
        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();
        let has_ectenoot = params.iter().any(|p| {
            p["name"] == "designation"
                && p["part"]
                    .as_array()
                    .map(|parts| parts.iter().any(|q| q["valueString"] == "ectenoot"))
                    .unwrap_or(false)
        });
        assert!(
            !has_ectenoot,
            "supplement designation must NOT appear without useSupplement"
        );
        let has_used_supplement = params.iter().any(|p| p["name"] == "used-supplement");
        assert!(!has_used_supplement);
    }

    #[tokio::test]
    async fn lookup_unknown_supplement_returns_404() {
        let app = make_supplement_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://hl7.org/fhir/test/CodeSystem/extensions"},
                {"name": "code", "valueCode": "code1"},
                {"name": "useSupplement", "valueCanonical": "http://does-not-exist/cs"}
            ]
        });
        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn lookup_supplement_targeting_other_cs_returns_404() {
        // The supplement points at .../extensions, but the lookup is against
        // a different CS — the rejection is the same as not-found.
        let app = make_supplement_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://other.org/cs"},
                {"name": "code", "valueCode": "code1"},
                {"name": "useSupplement", "valueCanonical": "http://hl7.org/fhir/test/CodeSystem/supplement"}
            ]
        });
        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 404);
    }

    #[tokio::test]
    async fn lookup_wildcard_emits_definition_parent_child_inactive() {
        let app = make_hierarchical_app();
        let body = json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "system", "valueUri": "http://example.org/h"},
                {"name": "code",   "valueCode": "mid"},
                {"name": "property", "valueCode": "*"}
            ]
        });

        let resp = post_json(app, "/CodeSystem/$lookup", body).await;
        assert_eq!(resp.status(), 200);

        let json = body_json(resp).await;
        let params = json["parameter"].as_array().unwrap();

        // Top-level `definition` from concepts.definition.
        let def = params.iter().find(|p| p["name"] == "definition").unwrap();
        assert_eq!(def["valueString"], "Middle definition");

        // Synthesised parent property pointing at "top" with description.
        let parent = params
            .iter()
            .find(|p| {
                p["name"] == "property"
                    && p["part"]
                        .as_array()
                        .map(|parts| parts.iter().any(|x| x["valueCode"] == "parent"))
                        .unwrap_or(false)
            })
            .expect("synthesised parent property should be present");
        let parent_parts = parent["part"].as_array().unwrap();
        let parent_value = parent_parts.iter().find(|x| x["name"] == "value").unwrap();
        assert_eq!(parent_value["valueCode"], "top");
        let parent_desc = parent_parts
            .iter()
            .find(|x| x["name"] == "description")
            .unwrap();
        assert_eq!(parent_desc["valueString"], "Top display");

        // Synthesised child property pointing at "leaf".
        let child = params
            .iter()
            .find(|p| {
                p["name"] == "property"
                    && p["part"]
                        .as_array()
                        .map(|parts| parts.iter().any(|x| x["valueCode"] == "child"))
                        .unwrap_or(false)
            })
            .expect("synthesised child property should be present");
        let child_value = child["part"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "value")
            .unwrap();
        assert_eq!(child_value["valueCode"], "leaf");

        // Synthesised inactive=false (no status property on `mid`).
        let inactive = params
            .iter()
            .find(|p| {
                p["name"] == "property"
                    && p["part"]
                        .as_array()
                        .map(|parts| parts.iter().any(|x| x["valueCode"] == "inactive"))
                        .unwrap_or(false)
            })
            .expect("synthesised inactive property should be present");
        let inactive_value = inactive["part"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == "value")
            .unwrap();
        assert_eq!(inactive_value["valueBoolean"], false);
    }
}
