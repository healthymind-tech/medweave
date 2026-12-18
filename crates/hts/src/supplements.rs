//! Which CodeSystem supplements are in scope for a code system.
//!
//! A supplement is used when it is referenced (`useSupplement`, the value
//! set's `valueset-supplement`), and — whether or not it is referenced —
//! when it is *global*: a language pack (`codesystem-supplement-type` =
//! `lang-pack`) or extension-codes supplement marked with
//! `codesystem-supplement-global` = true. A supplement pinned to a version of
//! the code system (`CodeSystem.supplements` = `url|version`) only applies to
//! that version.
//!
//! On top of that the operator may have the server apply its own stored
//! supplements automatically (`HTS_AUTO_SUPPLEMENTS`); the supplements a
//! client sends with a request (`tx-resource`) are never applied that way —
//! sending one is not asking for it — unless they are global.

use std::collections::HashMap;

use helios_persistence::tenant::TenantContext;
use serde_json::Value;

use crate::error::HtsError;
use crate::state::AppState;
use crate::traits::{CodeSystemOperations, ConceptDesignation, SupplementInfo, TerminologyBackend};
use crate::types::{PropertyValue, ResourceSearchQuery};

pub const EXT_SUPPLEMENT_TYPE: &str =
    "http://hl7.org/fhir/StructureDefinition/codesystem-supplement-type";
pub const EXT_SUPPLEMENT_GLOBAL: &str =
    "http://hl7.org/fhir/StructureDefinition/codesystem-supplement-global";

fn extension<'a>(r: &'a Value, url: &str) -> Option<&'a Value> {
    r.get("extension")?
        .as_array()?
        .iter()
        .find(|e| e.get("url").and_then(Value::as_str) == Some(url))
}

/// `codesystem-supplement-type` of a CodeSystem resource.
pub fn supplement_type(r: &Value) -> Option<&str> {
    extension(r, EXT_SUPPLEMENT_TYPE)
        .and_then(|e| e.get("valueCode").or_else(|| e.get("valueString")))
        .and_then(Value::as_str)
}

/// Whether a CodeSystem resource is a global supplement.
pub fn is_global(r: &Value) -> bool {
    r.get("content").and_then(Value::as_str) == Some("supplement")
        && matches!(supplement_type(r), Some("lang-pack" | "extension-codes"))
        && extension(r, EXT_SUPPLEMENT_GLOBAL)
            .and_then(|e| e.get("valueBoolean"))
            .and_then(Value::as_bool)
            == Some(true)
}

/// Whether a supplement pinned to a version of the code system applies to
/// `cs_version` (the version of the code system used; `None` when unknown,
/// which does not rule it out).
pub fn applies_to_version(info: &SupplementInfo, cs_version: Option<&str>) -> bool {
    match (info.target_version.as_deref(), cs_version) {
        (Some(pinned), Some(used)) => version_matches(pinned, used),
        _ => true,
    }
}

/// Whether a stored supplement of a code system applies without being
/// referenced.
pub fn applies_unreferenced<B: TerminologyBackend>(
    state: &AppState<B>,
    info: &SupplementInfo,
    cs_version: Option<&str>,
) -> bool {
    if !applies_to_version(info, cs_version) {
        return false;
    }
    info.global || (state.auto_supplements && !state.auto_supplements_skip.contains(info.url()))
}

/// Whether `used` is the version `pinned` names: the same one, one its `x`
/// wildcards allow, or a release of the SNOMED CT edition it names.
fn version_matches(pinned: &str, used: &str) -> bool {
    if pinned == used {
        return true;
    }
    if pinned.contains("snomed.info/sct") {
        return used
            .strip_prefix(pinned)
            .is_some_and(|rest| rest.starts_with("/version/"));
    }
    pinned.split('.').any(|s| s == "x")
        && crate::operations::expand::version_satisfies_wildcard(used, pinned)
}

/// The version of `system` an expansion's members come from (the first
/// member of that system that says).
pub fn used_version(resp: &crate::types::ExpandResponse, system: &str) -> Option<String> {
    fn walk(list: &[crate::types::ExpansionContains], system: &str) -> Option<String> {
        list.iter().find_map(|c| {
            if c.system == system && c.version.is_some() {
                c.version.clone()
            } else {
                walk(&c.contains, system)
            }
        })
    }
    walk(&resp.contains, system)
}

/// The stored CodeSystem `url` (at `version`, else the one the store
/// prefers), from the backend's memo.
pub async fn stored_code_system<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    url: &str,
    version: Option<&str>,
) -> Option<Value> {
    let canonical = match version {
        Some(v) => format!("{url}|{v}"),
        None => url.to_owned(),
    };
    if let Some(r) = supplied_resource(&canonical) {
        return Some(r);
    }
    let hits = CodeSystemOperations::find_stored(
        backend,
        ctx,
        ResourceSearchQuery {
            url: Some(url.to_owned()),
            version: version.map(str::to_owned),
            count: Some(1),
            ..Default::default()
        },
    )
    .await
    .ok()?;
    hits.into_iter().next()
}

fn canonical_of(r: &Value, fallback: &str) -> String {
    let url = r.get("url").and_then(Value::as_str).unwrap_or(fallback);
    match r.get("version").and_then(Value::as_str) {
        Some(v) => format!("{url}|{v}"),
        None => url.to_owned(),
    }
}

/// A supplement has the case sensitivity of the code system it supplements:
/// one that states a `caseSensitive` the code system contradicts can't be
/// used (`CODESYSTEM_CS_SUPP_CASE_SENSITIVE`). Only a code system that
/// states its own case sensitivity is held to it.
pub async fn check_case_sensitivity<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    supplements: &[SupplementInfo],
) -> Result<(), HtsError> {
    let stating: Vec<&SupplementInfo> = supplements
        .iter()
        .filter(|s| s.target_url == system && s.case_sensitive.is_some())
        .collect();
    if stating.is_empty() {
        return Ok(());
    }
    let Some(base) = stored_code_system(backend, ctx, system, version).await else {
        return Ok(());
    };
    let Some(base_cs) = base.get("caseSensitive").and_then(Value::as_bool) else {
        return Ok(());
    };
    for s in stating {
        let stated = s.case_sensitive.unwrap_or(base_cs);
        if stated != base_cs {
            return Err(HtsError::coded(
                "invalid",
                "invalid-data",
                format!(
                    "The supplement '{}' declares caseSensitive = {stated}, which does not match \
                     the base code system '{}' (caseSensitive = {base_cs})",
                    s.supplement_canonical,
                    canonical_of(&base, system)
                ),
                Some("CodeSystem.caseSensitive"),
            ));
        }
    }
    Ok(())
}

/// Whether the stored code system says it is not case sensitive.
pub async fn case_insensitive<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
) -> bool {
    stored_code_system(backend, ctx, system, version)
        .await
        .and_then(|cs| cs.get("caseSensitive").and_then(Value::as_bool))
        == Some(false)
}

/// Lower-cased code → the supplements' spelling of it.
async fn supplement_spellings<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    supplement_urls: &[String],
) -> HashMap<String, Vec<String>> {
    fn walk(list: Option<&Vec<Value>>, out: &mut HashMap<String, Vec<String>>) {
        for c in list.into_iter().flatten() {
            if let Some(code) = c.get("code").and_then(Value::as_str) {
                let e = out.entry(code.to_lowercase()).or_default();
                if !e.iter().any(|x| x == code) {
                    e.push(code.to_owned());
                }
            }
            walk(c.get("concept").and_then(Value::as_array), out);
        }
    }
    let mut out = HashMap::new();
    for url in supplement_urls {
        if let Some(s) = stored_code_system(backend, ctx, url, None).await {
            walk(s.get("concept").and_then(Value::as_array), &mut out);
        }
    }
    out
}

/// For a code system that is not case sensitive: the supplements' spellings
/// of `codes` that differ from the code system's, as (supplement spelling,
/// code) pairs.
pub async fn other_spellings<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    supplement_urls: &[String],
    codes: &[String],
) -> Vec<(String, String)> {
    if supplement_urls.is_empty()
        || codes.is_empty()
        || !case_insensitive(backend, ctx, system, version).await
    {
        return Vec::new();
    }
    let spellings = supplement_spellings(backend, ctx, supplement_urls).await;
    let mut out = Vec::new();
    for code in codes {
        for s in spellings.get(&code.to_lowercase()).into_iter().flatten() {
            if s != code {
                out.push((s.clone(), code.clone()));
            }
        }
    }
    out
}

/// [`CodeSystemOperations::supplement_designations`], matching codes the way
/// the supplemented code system does (a code system that is not case
/// sensitive matches a supplement's code in any case), with each
/// supplement's own display of a code as a designation too (in the
/// supplement's language, as is a designation that states none).
pub async fn designations<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    supplement_urls: &[String],
    codes: &[String],
) -> Result<HashMap<String, Vec<ConceptDesignation>>, HtsError> {
    if supplement_urls.is_empty() || codes.is_empty() {
        return Ok(HashMap::new());
    }
    // (spelling asked for, code it stands for)
    let mut asked: Vec<(String, String)> = codes.iter().map(|c| (c.clone(), c.clone())).collect();
    asked.extend(other_spellings(backend, ctx, system, version, supplement_urls, codes).await);
    let spellings: Vec<String> = asked.iter().map(|(s, _)| s.clone()).collect();
    let stored_urls: Vec<String> = supplement_urls
        .iter()
        .filter(|u| supplied_resource(u).is_none())
        .cloned()
        .collect();
    let raw = if stored_urls.is_empty() {
        HashMap::new()
    } else {
        backend
            .supplement_designations(ctx, &stored_urls, &spellings)
            .await?
    };
    let mut found: HashMap<String, Vec<ConceptDesignation>> = HashMap::new();
    for (spelling, code) in &asked {
        if let Some(list) = raw.get(spelling) {
            found
                .entry(code.clone())
                .or_default()
                .extend(list.iter().cloned());
        }
    }
    for (code, list) in supplied_designations(supplement_urls, &asked, false) {
        found.entry(code).or_default().extend(list);
    }
    // Each supplement's language and canonical.
    let mut meta: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    for url in supplement_urls {
        let bare = crate::tx_resources::bare(url).to_owned();
        let language = supplement_language(backend, ctx, &bare).await;
        let canonical = target(backend, ctx, &bare)
            .await
            .ok()
            .flatten()
            .map(|i| i.supplement_canonical);
        meta.push((bare, language, canonical));
    }
    for list in found.values_mut() {
        for d in list.iter_mut() {
            if d.language.is_none()
                && let Some(src) = d.source.as_deref()
                && let Some((_, Some(lang), _)) = meta
                    .iter()
                    .find(|(u, _, _)| u == crate::tx_resources::bare(src))
            {
                d.language = Some(lang.clone());
            }
        }
    }
    // The supplements' displays.
    if asked.len() <= 200 {
        for (bare, language, canonical) in &meta {
            for (spelling, code) in &asked {
                let Some(display) = supplement_concept_display(
                    backend,
                    ctx,
                    canonical.as_deref().unwrap_or(bare),
                    spelling,
                )
                .await
                else {
                    continue;
                };
                let source = canonical.clone().or_else(|| Some(bare.clone()));
                let list = found.entry(code.clone()).or_default();
                if list
                    .iter()
                    .any(|d| d.value == display && d.source == source)
                {
                    continue;
                }
                list.insert(
                    0,
                    ConceptDesignation {
                        language: language.clone(),
                        use_system: None,
                        use_code: None,
                        value: display,
                        source,
                    },
                );
            }
        }
    }
    Ok(found)
}

/// [`CodeSystemOperations::supplement_property_values`], matching codes as
/// [`designations`] does.
pub async fn property_values<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    supplement_urls: &[String],
    codes: &[String],
    properties: &[String],
) -> Result<HashMap<String, Vec<PropertyValue>>, HtsError> {
    let stored_urls: Vec<String> = supplement_urls
        .iter()
        .filter(|u| supplied_resource(u).is_none())
        .cloned()
        .collect();
    let mut found = if stored_urls.is_empty() {
        HashMap::new()
    } else {
        backend
            .supplement_property_values(ctx, &stored_urls, codes, properties)
            .await?
    };
    let other = other_spellings(backend, ctx, system, version, supplement_urls, codes).await;
    if !other.is_empty() && !stored_urls.is_empty() {
        let spelled: Vec<String> = other.iter().map(|(s, _)| s.clone()).collect();
        let more = backend
            .supplement_property_values(ctx, &stored_urls, &spelled, properties)
            .await?;
        for (s, code) in &other {
            if let Some(list) = more.get(s) {
                found
                    .entry(code.clone())
                    .or_default()
                    .extend(list.iter().cloned());
            }
        }
    }
    let mut asked: Vec<(String, String)> = codes.iter().map(|c| (c.clone(), c.clone())).collect();
    asked.extend(other);
    for (code, list) in supplied_property_values(supplement_urls, &asked, properties, false) {
        found.entry(code).or_default().extend(list);
    }
    Ok(found)
}

fn codes_by_system(contains: &[crate::types::ExpansionContains]) -> Vec<(String, Vec<String>)> {
    fn walk(list: &[crate::types::ExpansionContains], out: &mut Vec<(String, Vec<String>)>) {
        for c in list {
            match out.iter_mut().find(|(s, _)| *s == c.system) {
                Some((_, codes)) => {
                    if !codes.contains(&c.code) {
                        codes.push(c.code.clone());
                    }
                }
                None => out.push((c.system.clone(), vec![c.code.clone()])),
            }
            walk(&c.contains, out);
        }
    }
    let mut out = Vec::new();
    walk(contains, &mut out);
    out
}

/// [`designations`] for the members of an expansion (keyed by code, as the
/// expansion code merges them).
pub async fn designations_for_contains<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    supplement_urls: &[String],
    contains: &[crate::types::ExpansionContains],
) -> Result<HashMap<String, Vec<ConceptDesignation>>, HtsError> {
    let mut out: HashMap<String, Vec<ConceptDesignation>> = HashMap::new();
    for (system, codes) in codes_by_system(contains) {
        for (code, list) in
            designations(backend, ctx, &system, None, supplement_urls, &codes).await?
        {
            let e = out.entry(code).or_default();
            for d in list {
                if !e.contains(&d) {
                    e.push(d);
                }
            }
        }
    }
    Ok(out)
}

/// [`property_values`] for the members of an expansion (keyed by code).
pub async fn property_values_for_contains<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    supplement_urls: &[String],
    contains: &[crate::types::ExpansionContains],
    properties: &[String],
) -> Result<HashMap<String, Vec<PropertyValue>>, HtsError> {
    let mut out: HashMap<String, Vec<PropertyValue>> = HashMap::new();
    for (system, codes) in codes_by_system(contains) {
        for (code, list) in property_values(
            backend,
            ctx,
            &system,
            None,
            supplement_urls,
            &codes,
            properties,
        )
        .await?
        {
            let e = out.entry(code).or_default();
            for p in list {
                if !e.contains(&p) {
                    e.push(p);
                }
            }
        }
    }
    Ok(out)
}

/// The supplements a value set asks for itself: its `valueset-supplement`
/// extensions and the `useSupplement` `valueset-expansion-parameter`s on its
/// compose.
fn own_value_set_supplements(vs: &Value, out: &mut Vec<String>) {
    let ext_values = |list: Option<&Value>, out: &mut Vec<String>| {
        for e in list.and_then(Value::as_array).into_iter().flatten() {
            match e.get("url").and_then(Value::as_str) {
                Some("http://hl7.org/fhir/StructureDefinition/valueset-supplement") => {
                    if let Some(v) = e
                        .get("valueCanonical")
                        .or_else(|| e.get("valueUri"))
                        .and_then(Value::as_str)
                    {
                        out.push(v.to_owned());
                    }
                }
                Some("http://hl7.org/fhir/StructureDefinition/valueset-expansion-parameter") => {
                    let sub = e.get("extension").and_then(Value::as_array);
                    let part = |n: &str| {
                        sub.into_iter()
                            .flatten()
                            .find(|x| x.get("url").and_then(Value::as_str) == Some(n))
                    };
                    let is_use = part("name")
                        .and_then(|x| x.get("valueCode").or_else(|| x.get("valueString")))
                        .and_then(Value::as_str)
                        == Some("useSupplement");
                    if is_use {
                        if let Some(v) = part("value")
                            .and_then(|x| {
                                x.get("valueCanonical")
                                    .or_else(|| x.get("valueUri"))
                                    .or_else(|| x.get("valueString"))
                            })
                            .and_then(Value::as_str)
                        {
                            out.push(v.to_owned());
                        }
                    }
                }
                _ => {}
            }
        }
    };
    ext_values(vs.get("extension"), out);
    ext_values(vs.get("compose").and_then(|c| c.get("extension")), out);
}

/// The supplements that apply to the members of a value set: those it asks
/// for (see [`own_value_set_supplements`]) and — when it only imports other
/// value sets, so that every member comes through an import — those the
/// value sets it imports ask for. A supplement an imported value set asks
/// for applies to that value set's members only, not to the ones the
/// importing value set includes from a code system itself.
pub async fn value_set_supplements<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    vs: &Value,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut pending: Vec<(Value, usize)> = vec![(vs.clone(), 0)];
    let mut seen: Vec<String> = Vec::new();
    while let Some((vs, depth)) = pending.pop() {
        own_value_set_supplements(&vs, &mut out);
        if depth >= 8 {
            continue;
        }
        let includes: Vec<&Value> = vs
            .get("compose")
            .and_then(|c| c.get("include"))
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let imports_only = !includes.is_empty()
            && includes
                .iter()
                .all(|i| i.get("system").is_none() && i.get("valueSet").is_some());
        if !imports_only {
            continue;
        }
        for inc in includes {
            for canonical in inc
                .get("valueSet")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if seen.iter().any(|s| s == canonical) {
                    continue;
                }
                seen.push(canonical.to_owned());
                let (url, version) = match canonical.split_once('|') {
                    Some((u, v)) => (u, Some(v.to_owned())),
                    None => (canonical, None),
                };
                if let Ok(hits) = crate::traits::ValueSetOperations::find_stored(
                    backend,
                    ctx,
                    ResourceSearchQuery {
                        url: Some(url.to_owned()),
                        version,
                        count: Some(1),
                        ..Default::default()
                    },
                )
                .await
                {
                    if let Some(child) = hits.into_iter().next() {
                        pending.push((child, depth + 1));
                    }
                }
            }
        }
    }
    let mut dedup: Vec<String> = Vec::new();
    for s in out {
        if !dedup
            .iter()
            .any(|d| crate::tx_resources::bare(d) == crate::tx_resources::bare(&s))
        {
            dedup.push(s);
        }
    }
    dedup
}

// ── Filters on properties a supplement defines ──────────────────────────────

/// The supplements in scope for `system` in a value set: the ones the
/// request (`useSupplement`) or the value set asks for that supplement it,
/// and the ones that apply unasked. Returned as stored resources.
async fn in_scope_resources<B: TerminologyBackend>(
    state: &AppState<B>,
    ctx: &TenantContext,
    system: &str,
    stated: &[String],
) -> Vec<Value> {
    let backend = state.backend();
    let mut out: Vec<Value> = Vec::new();
    let mut urls: Vec<String> = Vec::new();
    for s in stated {
        let (bare, version) = match s.split_once('|') {
            Some((u, v)) => (u, Some(v)),
            None => (s.as_str(), None),
        };
        if let Ok(Some(info)) = target(backend, ctx, bare).await
            && info.target_url == system
            && !urls.iter().any(|u| u == bare)
            && let Some(r) = stored_code_system(backend, ctx, bare, version).await
        {
            urls.push(bare.to_owned());
            out.push(r);
        }
    }
    for info in for_system(backend, ctx, system).await.unwrap_or_default() {
        if urls.iter().any(|u| u == info.url()) || !applies_unreferenced(state, &info, None) {
            continue;
        }
        if let Some(r) = stored_code_system(backend, ctx, info.url(), None).await {
            urls.push(info.url().to_owned());
            out.push(r);
        }
    }
    out
}

fn declares_property(cs: &Value, property: &str) -> bool {
    cs.get("property")
        .and_then(Value::as_array)
        .is_some_and(|ps| {
            ps.iter()
                .any(|p| p.get("code").and_then(Value::as_str) == Some(property))
        })
}

/// The string form of a concept property value.
fn property_value_text(p: &Value) -> Option<String> {
    for k in [
        "valueCode",
        "valueString",
        "valueInteger",
        "valueBoolean",
        "valueDecimal",
        "valueDateTime",
    ] {
        if let Some(v) = p.get(k) {
            return Some(match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    p.get("valueCoding")
        .and_then(|c| c.get("code"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The codes the supplements give `property` a value that `op` `value`
/// selects; `None` for an operator this does not judge.
fn supplement_filter_codes(
    supplements: &[Value],
    property: &str,
    op: &str,
    value: &str,
) -> Option<Vec<String>> {
    fn walk(list: Option<&Vec<Value>>, out: &mut Vec<(String, Vec<String>)>, property: &str) {
        for c in list.into_iter().flatten() {
            if let Some(code) = c.get("code").and_then(Value::as_str) {
                let values: Vec<String> = c
                    .get("property")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|p| p.get("code").and_then(Value::as_str) == Some(property))
                    .filter_map(property_value_text)
                    .collect();
                out.push((code.to_owned(), values));
            }
            walk(c.get("concept").and_then(Value::as_array), out, property);
        }
    }
    let mut concepts = Vec::new();
    for s in supplements {
        walk(
            s.get("concept").and_then(Value::as_array),
            &mut concepts,
            property,
        );
    }
    let wanted: Vec<&str> = value.split(',').map(str::trim).collect();
    let selects = |values: &[String]| -> Option<bool> {
        Some(match op {
            "=" => values.iter().any(|v| v == value),
            "in" => values.iter().any(|v| wanted.contains(&v.as_str())),
            "exists" => (!values.is_empty()) == (value == "true"),
            _ => return None,
        })
    };
    let mut out = Vec::new();
    for (code, values) in &concepts {
        if selects(values)? && !out.contains(code) {
            out.push(code.clone());
        }
    }
    Some(out)
}

/// `includes` with each filter on a property that a supplement in scope
/// defines (and the code system does not) replaced by the codes it selects.
/// `None` when nothing changed. An include whose supplement filter selects
/// nothing is dropped.
async fn rewrite_includes<B: TerminologyBackend>(
    state: &AppState<B>,
    ctx: &TenantContext,
    includes: &[Value],
    stated: &[String],
) -> Option<Vec<Value>> {
    let mut changed = false;
    let mut out = Vec::new();
    for inc in includes {
        let (Some(system), Some(filters)) = (
            inc.get("system").and_then(Value::as_str),
            inc.get("filter").and_then(Value::as_array),
        ) else {
            out.push(inc.clone());
            continue;
        };
        let mut supplements: Option<Vec<Value>> = None;
        let mut base: Option<Option<Value>> = None;
        let mut new_filters = Vec::new();
        let mut empty = false;
        let mut touched = false;
        for f in filters {
            let property = f
                .get("property")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let op = f.get("op").and_then(Value::as_str).unwrap_or_default();
            let value = f.get("value").and_then(Value::as_str).unwrap_or_default();
            if matches!(
                property,
                "concept" | "code" | "display" | "parent" | "child"
            ) {
                new_filters.push(f.clone());
                continue;
            }
            if supplements.is_none() {
                supplements = Some(in_scope_resources(state, ctx, system, stated).await);
            }
            let supps = supplements.as_deref().unwrap_or_default();
            let defining: Vec<Value> = supps
                .iter()
                .filter(|s| declares_property(s, property))
                .cloned()
                .collect();
            if defining.is_empty() {
                new_filters.push(f.clone());
                continue;
            }
            if base.is_none() {
                base = Some(
                    stored_code_system(
                        state.backend(),
                        ctx,
                        system,
                        inc.get("version").and_then(Value::as_str),
                    )
                    .await,
                );
            }
            if base
                .as_ref()
                .and_then(Option::as_ref)
                .is_some_and(|cs| declares_property(cs, property))
            {
                new_filters.push(f.clone());
                continue;
            }
            match supplement_filter_codes(&defining, property, op, value) {
                Some(codes) if codes.is_empty() => {
                    empty = true;
                    touched = true;
                }
                Some(codes) => {
                    touched = true;
                    new_filters.push(serde_json::json!({
                        "property": "concept",
                        "op": "in",
                        "value": codes.join(","),
                    }));
                }
                None => new_filters.push(f.clone()),
            }
        }
        if !touched {
            out.push(inc.clone());
            continue;
        }
        changed = true;
        if empty {
            continue;
        }
        let mut inc = inc.clone();
        inc["filter"] = Value::Array(new_filters);
        out.push(inc);
    }
    changed.then_some(out)
}

/// `vs` with its filters on properties that only a supplement in scope
/// defines replaced by the codes the supplement gives the value (the
/// backends filter on the code system's own properties). A value set that
/// only imports others (each include a single value set) is first replaced
/// by the includes of the value sets it imports, when one of those has such
/// a filter. `None` when there is nothing to rewrite.
pub async fn rewrite_supplement_filters<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> Option<Value> {
    let ctx = TenantContext::system();
    let mut stated = crate::operations::params::collect_use_supplements(params);
    stated.extend(value_set_supplements(state.backend(), &ctx, vs).await);
    let includes: Vec<Value> = vs
        .get("compose")
        .and_then(|c| c.get("include"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if includes.is_empty() {
        return None;
    }
    if let Some(new) = rewrite_includes(state, &ctx, &includes, &stated).await {
        let mut vs = vs.clone();
        vs["compose"]["include"] = Value::Array(new);
        return Some(vs);
    }
    // A value set that only imports others.
    let single_imports = includes.iter().all(|i| {
        i.as_object().is_some_and(|o| o.len() == 1)
            && i.get("valueSet")
                .and_then(Value::as_array)
                .is_some_and(|a| a.len() == 1)
    });
    if !single_imports || vs["compose"].get("exclude").is_some() {
        return None;
    }
    let mut flattened = Vec::new();
    let mut inherited: Vec<String> = Vec::new();
    let mut changed = false;
    for inc in &includes {
        let canonical = inc["valueSet"][0].as_str()?;
        let (url, version) = match canonical.split_once('|') {
            Some((u, v)) => (u, Some(v.to_owned())),
            None => (canonical, None),
        };
        let child = crate::traits::ValueSetOperations::find_stored(
            state.backend(),
            &ctx,
            ResourceSearchQuery {
                url: Some(url.to_owned()),
                version,
                count: Some(1),
                ..Default::default()
            },
        )
        .await
        .ok()?
        .into_iter()
        .next()?;
        let child_compose = child.get("compose")?;
        if child_compose.get("exclude").is_some() {
            return None;
        }
        let child_includes: Vec<Value> = child_compose
            .get("include")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if child_includes.iter().any(|i| i.get("valueSet").is_some()) {
            return None;
        }
        let own = value_set_supplements(state.backend(), &ctx, &child).await;
        inherited.extend(own.iter().cloned());
        let mut child_stated = crate::operations::params::collect_use_supplements(params);
        child_stated.extend(own);
        match rewrite_includes(state, &ctx, &child_includes, &child_stated).await {
            Some(new) => {
                changed = true;
                flattened.extend(new);
            }
            None => flattened.extend(child_includes),
        }
    }
    if !changed {
        return None;
    }
    let mut vs = vs.clone();
    vs["compose"]["include"] = Value::Array(flattened);
    // The imported value sets' supplements apply to their members, which
    // are now the value set's own.
    if !inherited.is_empty() {
        if !vs.get("extension").is_some_and(Value::is_array) {
            vs["extension"] = Value::Array(Vec::new());
        }
        if let Some(list) = vs["extension"].as_array_mut() {
            for s in inherited {
                list.push(serde_json::json!({
                    "url": "http://hl7.org/fhir/StructureDefinition/valueset-supplement",
                    "valueCanonical": s,
                }));
            }
        }
    }
    Some(vs)
}

// ── Supplements a request supplies, answered from the main store ────────────

tokio::task_local! {
    /// The supplements a request supplies (`tx-resource`) when it is
    /// answered from the main store, because what it depends on cannot be
    /// copied into an overlay (see [`crate::tx_overlay`]): SNOMED CT, LOINC
    /// and the like, stored from their distribution files. They are used as
    /// if the store held them, for this request only.
    static SUPPLIED: std::sync::Arc<Vec<Value>>;
}

/// Run `f` with the supplements `params` supply in scope (see [`SUPPLIED`]).
pub async fn with_supplied<F: std::future::Future>(params: &[Value], f: F) -> F::Output {
    let supplied: Vec<Value> = crate::tx_resources::supplied(params)
        .into_iter()
        .filter(|r| {
            r.get("resourceType").and_then(Value::as_str) == Some("CodeSystem")
                && r.get("content").and_then(Value::as_str) == Some("supplement")
                && r.get("supplements").and_then(Value::as_str).is_some()
                && r.get("url").and_then(Value::as_str).is_some()
        })
        .cloned()
        .collect();
    if supplied.is_empty() {
        return f.await;
    }
    SUPPLIED.scope(std::sync::Arc::new(supplied), f).await
}

fn supplied_list() -> std::sync::Arc<Vec<Value>> {
    SUPPLIED.try_with(Clone::clone).unwrap_or_default()
}

/// The supplied supplement `url` (`url|version`), if any.
fn supplied_resource(url: &str) -> Option<Value> {
    let (bare, version) = match url.split_once('|') {
        Some((u, v)) => (u, Some(v)),
        None => (url, None),
    };
    supplied_list()
        .iter()
        .find(|r| {
            r.get("url").and_then(Value::as_str) == Some(bare)
                && version.is_none_or(|v| r.get("version").and_then(Value::as_str) == Some(v))
        })
        .cloned()
}

fn info_of(r: &Value) -> SupplementInfo {
    let url = r.get("url").and_then(Value::as_str).unwrap_or_default();
    let supplements = r.get("supplements").and_then(Value::as_str);
    let extension = r.get("extension").map(Value::to_string);
    SupplementInfo {
        target_url: crate::tx_resources::bare(supplements.unwrap_or_default()).to_owned(),
        supplement_canonical: match r.get("version").and_then(Value::as_str) {
            Some(v) => format!("{url}|{v}"),
            None => url.to_owned(),
        },
        ..Default::default()
    }
    .with_meta(
        supplements,
        extension.as_deref(),
        r.get("caseSensitive").and_then(Value::as_bool),
    )
}

/// [`CodeSystemOperations::supplement_target`], with the supplements the
/// request supplies.
pub async fn target<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    url: &str,
) -> Result<Option<SupplementInfo>, HtsError> {
    if let Some(r) = supplied_resource(url) {
        return Ok(Some(info_of(&r)));
    }
    backend.supplement_target(ctx, url).await
}

/// [`target`] for a `useSupplement` canonical: with `url|version`, that
/// version of the supplement when it is supplied or stored, rather than the
/// one the store prefers for the url. A version no one has falls back to
/// [`target`] of the url, as before.
pub async fn target_pinned<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    canonical: &str,
) -> Result<Option<SupplementInfo>, HtsError> {
    let Some((bare, version)) = canonical.split_once('|') else {
        return target(backend, ctx, canonical).await;
    };
    if let Some(r) = supplied_resource(canonical) {
        return Ok(Some(info_of(&r)));
    }
    let preferred = target(backend, ctx, bare).await?;
    if preferred
        .as_ref()
        .is_none_or(|i| i.supplement_canonical == canonical)
    {
        return Ok(preferred);
    }
    let pinned = CodeSystemOperations::find_stored(
        backend,
        ctx,
        crate::types::ResourceSearchQuery {
            url: Some(bare.to_owned()),
            version: Some(version.to_owned()),
            count: Some(1),
            ..Default::default()
        },
    )
    .await
    .ok()
    .and_then(|mut hits| hits.pop())
    .filter(|r| {
        r.get("content").and_then(Value::as_str) == Some("supplement")
            && r.get("version").and_then(Value::as_str) == Some(version)
    });
    Ok(match pinned {
        Some(r) => Some(info_of(&r)),
        None => preferred,
    })
}

/// [`CodeSystemOperations::supplements_for_system`] (what may apply without
/// being asked for), with the global supplements the request supplies.
pub async fn for_system<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
) -> Result<Vec<SupplementInfo>, HtsError> {
    let mut out = backend.supplements_for_system(ctx, system).await?;
    for r in supplied_list().iter() {
        let info = info_of(r);
        if info.target_url == system && info.global && !out.iter().any(|s| s.url() == info.url()) {
            out.push(info);
        }
    }
    Ok(out)
}

fn find_concept<'a>(list: Option<&'a Value>, code: &str, insensitive: bool) -> Option<&'a Value> {
    list?.as_array()?.iter().find_map(|c| {
        let own = c.get("code").and_then(Value::as_str);
        if own == Some(code) || (insensitive && own.is_some_and(|o| o.eq_ignore_ascii_case(code))) {
            Some(c)
        } else {
            find_concept(c.get("concept"), code, insensitive)
        }
    })
}

/// A supplement's own display of `code`: from the supplied resource, else
/// from the store.
pub async fn supplement_concept_display<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    supplement_canonical: &str,
    code: &str,
) -> Option<String> {
    if let Some(r) = supplied_resource(supplement_canonical) {
        return find_concept(r.get("concept"), code, false)
            .and_then(|c| c.get("display"))
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_owned);
    }
    let (bare, version) = match supplement_canonical.split_once('|') {
        Some((u, v)) => (u, Some(v.to_owned())),
        None => (supplement_canonical, None),
    };
    backend
        .lookup(
            ctx,
            crate::types::LookupRequest {
                system: bare.to_owned(),
                code: code.to_owned(),
                version,
                display_language: None,
                expression: None,
                properties: Vec::new(),
                date: None,
                use_supplements: Vec::new(),
            },
        )
        .await
        .ok()?
        .display
        .filter(|d| !d.is_empty())
}

/// A supplement's language: the supplied resource's, else the store's.
pub async fn supplement_language<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    url: &str,
) -> Option<String> {
    if let Some(r) = supplied_resource(url) {
        return r.get("language").and_then(Value::as_str).map(str::to_owned);
    }
    backend
        .code_system_language(ctx, crate::tx_resources::bare(url))
        .await
        .ok()
        .flatten()
}

/// Designations of `codes` in the supplied supplements among `urls`.
fn supplied_designations(
    urls: &[String],
    codes: &[(String, String)],
    insensitive: bool,
) -> HashMap<String, Vec<ConceptDesignation>> {
    let mut out: HashMap<String, Vec<ConceptDesignation>> = HashMap::new();
    for url in urls {
        let Some(r) = supplied_resource(url) else {
            continue;
        };
        let source = info_of(&r).supplement_canonical;
        let language = r.get("language").and_then(Value::as_str).map(str::to_owned);
        for (spelling, code) in codes {
            let Some(c) = find_concept(r.get("concept"), spelling, insensitive) else {
                continue;
            };
            for d in c
                .get("designation")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(value) = d.get("value").and_then(Value::as_str) else {
                    continue;
                };
                out.entry(code.clone())
                    .or_default()
                    .push(ConceptDesignation {
                        language: d
                            .get("language")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .or_else(|| language.clone()),
                        use_system: d
                            .pointer("/use/system")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        use_code: d
                            .pointer("/use/code")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        value: value.to_owned(),
                        source: Some(source.clone()),
                    });
            }
        }
    }
    out
}

/// Property values of `codes` in the supplied supplements among `urls`.
fn supplied_property_values(
    urls: &[String],
    codes: &[(String, String)],
    properties: &[String],
    insensitive: bool,
) -> HashMap<String, Vec<PropertyValue>> {
    let mut out: HashMap<String, Vec<PropertyValue>> = HashMap::new();
    for url in urls {
        let Some(r) = supplied_resource(url) else {
            continue;
        };
        for (spelling, code) in codes {
            let Some(c) = find_concept(r.get("concept"), spelling, insensitive) else {
                continue;
            };
            for p in c
                .get("property")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(pcode) = p.get("code").and_then(Value::as_str) else {
                    continue;
                };
                if !properties.is_empty() && !properties.iter().any(|x| x == pcode) {
                    continue;
                }
                let typed = [
                    ("valueCode", "code"),
                    ("valueString", "string"),
                    ("valueBoolean", "boolean"),
                    ("valueInteger", "integer"),
                    ("valueDecimal", "decimal"),
                    ("valueDateTime", "dateTime"),
                    ("valueCoding", "Coding"),
                ]
                .into_iter()
                .find_map(|(k, t)| p.get(k).map(|v| (t, v)));
                let Some((value_type, v)) = typed else {
                    continue;
                };
                let value = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                out.entry(code.clone()).or_default().push(PropertyValue {
                    code: pcode.to_owned(),
                    value_type: value_type.to_owned(),
                    value,
                    description: None,
                });
            }
        }
    }
    out
}

/// The CodeSystems with `url` (bare): a supplement the request supplies
/// (see [`SUPPLIED`]) first, else what the store holds (at most `count`).
pub async fn code_systems_by_url<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    url: &str,
    count: usize,
) -> Vec<Value> {
    let supplied: Vec<Value> = supplied_list()
        .iter()
        .filter(|r| r.get("url").and_then(Value::as_str) == Some(url))
        .cloned()
        .collect();
    if !supplied.is_empty() {
        return supplied;
    }
    CodeSystemOperations::find_stored(
        backend,
        ctx,
        crate::types::ResourceSearchQuery {
            url: Some(url.to_owned()),
            count: Some(count as u32),
            ..Default::default()
        },
    )
    .await
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(supplements: &str, ext: Value) -> SupplementInfo {
        SupplementInfo {
            target_url: "http://example.org/cs".into(),
            supplement_canonical: "http://example.org/supp|1.0.0".into(),
            ..Default::default()
        }
        .with_meta(Some(supplements), Some(&ext.to_string()), Some(true))
    }

    fn global_ext(kind: &str) -> Value {
        json!([
            {"url": EXT_SUPPLEMENT_TYPE, "valueCode": kind},
            {"url": EXT_SUPPLEMENT_GLOBAL, "valueBoolean": true}
        ])
    }

    #[test]
    fn with_meta_reads_kind_global_and_pinned_version() {
        let i = info("http://example.org/cs|2.0.0", global_ext("lang-pack"));
        assert_eq!(i.target_version.as_deref(), Some("2.0.0"));
        assert_eq!(i.kind.as_deref(), Some("lang-pack"));
        assert!(i.global);
        assert_eq!(i.case_sensitive, Some(true));
        assert_eq!(i.url(), "http://example.org/supp");

        assert!(info("http://example.org/cs", global_ext("extension-codes")).global);
        // Only language packs and extension codes can be global.
        assert!(!info("http://example.org/cs", global_ext("other")).global);
        let not_global = info(
            "http://example.org/cs",
            json!([{"url": EXT_SUPPLEMENT_TYPE, "valueCode": "lang-pack"}]),
        );
        assert!(!not_global.global);
        assert_eq!(not_global.target_version, None);
    }

    #[test]
    fn pinned_version_must_match_the_version_used() {
        let i = info("http://example.org/cs|2.0.0", global_ext("lang-pack"));
        assert!(applies_to_version(&i, Some("2.0.0")));
        assert!(!applies_to_version(&i, Some("1.0.0")));
        assert!(applies_to_version(&i, None));
        let wild = info("http://example.org/cs|2.x", global_ext("lang-pack"));
        assert!(applies_to_version(&wild, Some("2.1")));
        assert!(!applies_to_version(&wild, Some("3.0")));
        let sct = info(
            "http://snomed.info/sct|http://snomed.info/sct/900000000000207008",
            global_ext("lang-pack"),
        );
        assert!(applies_to_version(
            &sct,
            Some("http://snomed.info/sct/900000000000207008/version/20250101")
        ));
        assert!(!applies_to_version(
            &sct,
            Some("http://snomed.info/sct/731000124108/version/20250101")
        ));
    }

    #[test]
    fn is_global_needs_supplement_content() {
        let mut r = json!({"resourceType": "CodeSystem", "content": "supplement", "extension": global_ext("lang-pack")});
        assert!(is_global(&r));
        r["content"] = json!("complete");
        assert!(!is_global(&r));
    }

    #[tokio::test]
    async fn supplied_supplements_are_scoped_to_the_request() {
        let params = vec![json!({"name": "tx-resource", "resource": {
            "resourceType": "CodeSystem", "url": "http://example.org/supp", "version": "1.0.0",
            "content": "supplement", "supplements": "http://example.org/cs",
            "extension": global_ext("lang-pack"),
            "concept": [{"code": "a", "display": "A", "designation": [{"language": "da", "value": "A (da)"}]}]
        }})];
        with_supplied(&params, async {
            let r = supplied_resource("http://example.org/supp|1.0.0").expect("supplied");
            assert!(info_of(&r).global);
            assert!(supplied_resource("http://example.org/supp|9").is_none());
            let d = supplied_designations(
                &["http://example.org/supp".to_owned()],
                &[("a".to_owned(), "a".to_owned())],
                false,
            );
            assert_eq!(d["a"][0].value, "A (da)");
            assert_eq!(
                d["a"][0].source.as_deref(),
                Some("http://example.org/supp|1.0.0")
            );
        })
        .await;
        // Outside the request it is gone.
        assert!(supplied_resource("http://example.org/supp").is_none());
    }
}
