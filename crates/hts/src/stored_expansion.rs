//! When the stored `expansion` of a ValueSet answers a request.
//!
//! A ValueSet may carry an expansion of its own (VSAC / eCQM content, a value
//! set sent in the request). It is used when its compose cannot be: there is
//! none, or a code system or value set the compose names is not available
//! here. It is then an expansion made with the parameters it records
//! (`expansion.parameter`; one that is not there was the default):
//!
//! - the request's `count`, `offset`, `filter`, `activeOnly`,
//!   `excludeNotForUI` and `excludeNested` are applied to it;
//! - what cannot be made from it must match what it was made with: the
//!   display language (the value set's language, else the default, `en`),
//!   designations, properties, the code system versions, the supplements;
//! - one that is only part of an expansion (a page), or was made with a text
//!   filter, is not the value set and answers nothing.
//!
//! When it cannot answer, the request is refused (`not-supported`,
//! `vs-invalid`, in tx.fhir.org's words): an expansion made some other way is
//! not the answer. Displays, designations and properties are never taken from
//! a CodeSystem in its place — that may be another version than the one the
//! expansion was made from, or not loaded at all. `$validate-code` checks only
//! what decides membership; displays are checked against the code system.
//!
//! `$expand` is answered here ([`expand`]); `$validate-code` reads the
//! membership from the compose derived from the expansion
//! ([`crate::import::bundle_parser::compose_from_expansion`]), after
//! [`for_validate`] has checked the request.
//!
//! The rules are those of the HL7 tx-ecosystem `stored-expansion` suite, as
//! FHIRsmith implements them (`tx/library/stored-expansion.js`, BSD-3).

use std::collections::HashSet;

use bytes::Bytes;
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::error::{CodedIssue, HtsError};
use crate::operations::params::{
    collect_canonical_params, collect_str_params, find_bool_param, find_str_param, split_canonical,
};
use crate::state::AppState;
use crate::traits::{CodeSystemOperations, TerminologyBackend, ValueSetOperations};
use crate::tx_resources::bare;

/// Extension on the compose derived from an expansion that is only part of the
/// value set: why. The backends refuse such a compose wherever they meet it,
/// also behind an `include.valueSet`.
const INCOMPLETE_EXT: &str =
    "http://helios-software.com/fhir/StructureDefinition/hts-incomplete-stored-expansion";

const SUPPLEMENT_EXT: &str = "http://hl7.org/fhir/StructureDefinition/valueset-supplement";
const UNCLOSED_EXT: &str = "http://hl7.org/fhir/StructureDefinition/valueset-unclosed";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Expand,
    Validate,
}

// ── Whether the stored expansion can answer ──────────────────────────────────

/// Why the stored expansion of `vs` is only part of its expansion, whatever
/// the request (the part of the `VALUESET_STORED_EXPANSION_PARTIAL` message in
/// brackets); `None` when it is all of it.
fn partial(vs: &Value) -> Option<String> {
    let expansion = &vs["expansion"];
    let n = count_codes(&expansion["contains"]);
    let offset = expansion["offset"]
        .as_i64()
        .unwrap_or_else(|| stored_int(expansion, "offset"));
    if offset > 0 {
        return Some(format!("offset {offset}"));
    }
    // Servers echo `offset = 0` and a large `count` on a complete expansion: it
    // is a page if the total says there is more, or (no total) if it is full.
    match expansion["total"].as_i64() {
        Some(total) if total > n => Some(format!("{n} of {total} codes")),
        Some(_) => None,
        None => {
            let count = stored_int(expansion, "count");
            (count > 0 && n >= count).then(|| format!("{n} codes, made with count {count}"))
        }
    }
}

fn partial_message(vs: &Value, reason: &str) -> String {
    format!(
        "The value set {} has a stored expansion that is only part of its expansion \
         ({reason}), so the stored expansion can't be used for this request",
        label(vs)
    )
}

fn parameter_message(vs: &Value, name: &str, made: &str, asked: &str) -> String {
    format!(
        "The value set {} has a stored expansion made with {name} = '{made}', but this \
         request has {name} = '{asked}', so the stored expansion can't be used for it",
        label(vs)
    )
}

fn missing_message(vs: &Value, kind: &str, what: &str) -> String {
    format!(
        "The value set {} has a stored expansion with no {kind} '{what}', which this request \
         asks for, so the stored expansion can't be used for it",
        label(vs)
    )
}

/// Why the stored expansion of `vs` cannot answer a request with `params`
/// (the message), if it cannot.
fn problem(vs: &Value, params: &[Value], purpose: Purpose) -> Option<String> {
    let expansion = &vs["expansion"];
    let expand = purpose == Purpose::Expand;
    if let Some(reason) = partial(vs) {
        return Some(partial_message(vs, &reason));
    }

    // made with a text filter: only some of the value set
    if let Some(made) = values(expansion, "filter").into_iter().next() {
        let asked = find_str_param(params, "filter").filter(|f| expand && !f.trim().is_empty());
        let same = asked
            .as_deref()
            .is_some_and(|f| f.trim().to_lowercase() == made.trim().to_lowercase());
        if !same {
            return Some(parameter_message(
                vs,
                "filter",
                &made,
                asked.as_deref().unwrap_or(""),
            ));
        }
    }

    // made with a narrower selection than the request wants
    for name in ["activeOnly", "excludeNotForUI", "excludePostCoordinated"] {
        let asked = find_bool_param(params, name) == Some(true);
        if stored_bool(expansion, name) && !asked {
            return Some(parameter_message(vs, name, "true", "false"));
        }
    }

    // the code system versions it was made from
    for (name, default) in [
        ("system-version", true),
        ("force-system-version", false),
        ("check-system-version", false),
    ] {
        for (system, wanted) in collect_canonical_params(params, name) {
            if wanted.is_empty() || !uses_system(expansion, &system) {
                // a rule about a code system it has nothing from: it doesn't apply
                continue;
            }
            if default && compose_fixes_version(vs, &system) {
                // a default, and the value set says which version
                continue;
            }
            let used = versions_used(expansion, &system);
            if used.is_empty() || used.iter().any(|u| !version_matches(&wanted, u)) {
                let used = if used.is_empty() {
                    "(none recorded)".to_owned()
                } else {
                    used.join(", ")
                };
                return Some(format!(
                    "The value set {} has a stored expansion made with version {used} of \
                     {system}, but this request asks for version {wanted} ({name}), so the \
                     stored expansion can't be used for it",
                    label(vs)
                ));
            }
        }
    }

    if !expand {
        // $validate-code checks displays against the code system
        return None;
    }

    // the display language: the one it is in (by default the value set's, or
    // the default, English) matches
    // (Only a language the request asks for: an `Accept-Language` header is
    // a client's standing preference, and refusing every expansion-only
    // value set to a browser set to another language would leave it with
    // nothing; the stored displays are then the answer.)
    let from_header = params
        .iter()
        .any(|p| p["name"] == crate::operations::expand::DISPLAY_LANGUAGE_FROM_HEADER);
    if let Some(asked) = find_str_param(params, "displayLanguage").filter(|_| !from_header) {
        let preferred = first_language(&asked);
        if !preferred.is_empty() && preferred != "*" {
            let made = values(expansion, "displayLanguage")
                .into_iter()
                .next()
                .or_else(|| vs["language"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let made = first_language(&made);
            if !language_matches(&made, &preferred) {
                let made = if made.is_empty() {
                    "(none: the default, en)".to_owned()
                } else {
                    made
                };
                return Some(parameter_message(vs, "displayLanguage", &made, &preferred));
            }
        }
    }

    // designations
    if find_bool_param(params, "includeDesignations") == Some(true)
        && !stored_bool(expansion, "includeDesignations")
    {
        return Some(parameter_message(
            vs,
            "includeDesignations",
            "false",
            "true",
        ));
    }
    let made_with = values(expansion, "designation");
    for d in collect_str_params(params, "designation") {
        if !made_with.contains(&d) {
            return Some(missing_message(vs, "designation", &d));
        }
    }

    // properties: each one asked for must be one it has (by code or uri);
    // `*` is all of them, which it can't be said to have unless made so
    let made_with = values(expansion, "property");
    let declared = expansion["property"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for p in collect_str_params(params, "property") {
        if made_with.contains(&p) || made_with.iter().any(|m| m == "*") {
            continue;
        }
        let has = declared
            .iter()
            .any(|d| d["code"].as_str() == Some(&p) || d["uri"].as_str() == Some(&p));
        if p == "*" || !has {
            return Some(missing_message(vs, "property", &p));
        }
    }

    // the supplements the request (or the value set) uses
    let used = values(expansion, "used-supplement");
    let mut wanted = collect_str_params(params, "useSupplement");
    for ext in vs["extension"].as_array().into_iter().flatten() {
        if ext["url"].as_str() == Some(SUPPLEMENT_EXT)
            && let Some(s) = ext["valueCanonical"]
                .as_str()
                .or_else(|| ext["valueUri"].as_str())
        {
            wanted.push(s.to_owned());
        }
    }
    for s in wanted {
        let found = used
            .iter()
            .any(|u| *u == s || (bare(u) == bare(&s) && !s.contains('|')));
        if !found {
            return Some(missing_message(vs, "supplement", &s));
        }
    }
    None
}

fn refusal(text: String) -> HtsError {
    HtsError::Coded(Box::new(CodedIssue {
        code: "not-supported",
        tx_code: "vs-invalid",
        text,
        expression: None,
    }))
}

/// How the value set is named in a message.
fn label(vs: &Value) -> String {
    match (
        vs["url"].as_str(),
        vs["version"].as_str(),
        vs["id"].as_str(),
    ) {
        (Some(u), Some(v), _) => format!("{u}|{v}"),
        (Some(u), None, _) => u.to_owned(),
        (None, _, Some(id)) => id.to_owned(),
        _ => "in the request".to_owned(),
    }
}

/// The first tag of a language list (`de, en;q=0.5` → `de`).
fn first_language(list: &str) -> String {
    list.split(',')
        .next()
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// Whether displays in language `made` answer a request for `asked`: no
/// language is the default (`en`, `en-US`); else the same language, and
/// whatever script or region one of them names, the other has too.
fn language_matches(made: &str, asked: &str) -> bool {
    fn parts(tag: &str) -> (String, Option<String>, Option<String>) {
        let mut it = tag.split(['-', '_']).map(str::to_ascii_lowercase);
        let lang = it.next().unwrap_or_default();
        let (mut script, mut region) = (None, None);
        for s in it {
            if s.len() == 4 && script.is_none() && region.is_none() {
                script = Some(s);
            } else if (s.len() == 2 || (s.len() == 3 && s.chars().all(|c| c.is_ascii_digit())))
                && region.is_none()
            {
                region = Some(s);
            }
        }
        (lang, script, region)
    }
    let default = |t: &str| t.eq_ignore_ascii_case("en") || t.eq_ignore_ascii_case("en-US");
    if made.is_empty() {
        return default(asked);
    }
    if asked.is_empty() {
        return default(made);
    }
    let (a, b) = (parts(made), parts(asked));
    if a.0 != b.0 {
        return false;
    }
    // every component `general` names, `specific` has the same
    let within = |general: &(String, Option<String>, Option<String>),
                  specific: &(String, Option<String>, Option<String>)| {
        general
            .1
            .as_ref()
            .is_none_or(|s| specific.1.as_ref() == Some(s))
            && general
                .2
                .as_ref()
                .is_none_or(|r| specific.2.as_ref() == Some(r))
    };
    within(&a, &b) || within(&b, &a)
}

/// The values of expansion parameter `name`, as strings.
fn values(expansion: &Value, name: &str) -> Vec<String> {
    expansion["parameter"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["name"].as_str() == Some(name))
        .filter_map(|p| p.as_object()?.iter().find(|(k, _)| k.starts_with("value")))
        .map(|(_, v)| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
        .collect()
}

fn stored_int(expansion: &Value, name: &str) -> i64 {
    values(expansion, name)
        .first()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn stored_bool(expansion: &Value, name: &str) -> bool {
    values(expansion, name).first().map(String::as_str) == Some("true")
}

fn walk<'a>(contains: &'a Value, f: &mut impl FnMut(&'a Value)) {
    for c in contains.as_array().into_iter().flatten() {
        f(c);
        walk(&c["contains"], f);
    }
}

/// Entries with a code (not those that only group others).
fn count_codes(contains: &Value) -> i64 {
    let mut n = 0;
    walk(contains, &mut |c| n += i64::from(c["code"].is_string()));
    n
}

/// `(system, version)` of every CodeSystem the expansion records using.
fn recorded(expansion: &Value) -> Vec<(String, Option<String>)> {
    ["used-codesystem", "version"]
        .iter()
        .flat_map(|name| values(expansion, name))
        .map(|v| {
            let (system, version) = split_canonical(&v);
            (system.to_owned(), version.map(str::to_owned))
        })
        .collect()
}

fn uses_system(expansion: &Value, system: &str) -> bool {
    let mut found = recorded(expansion).iter().any(|(s, _)| s == system);
    walk(&expansion["contains"], &mut |c| {
        found |= c["system"].as_str() == Some(system);
    });
    found
}

fn versions_used(expansion: &Value, system: &str) -> Vec<String> {
    let mut out: Vec<String> = recorded(expansion)
        .into_iter()
        .filter(|(s, _)| s == system)
        .filter_map(|(_, v)| v)
        .collect();
    walk(&expansion["contains"], &mut |c| {
        if c["system"].as_str().map(bare) == Some(system)
            && let Some(v) = c["version"].as_str()
        {
            out.push(v.to_owned());
        }
    });
    out.sort();
    out.dedup();
    out
}

/// Whether the value set's own compose fixes the version of `system`: it has
/// includes for it and they all name a version (`system-version` is only a
/// default for a code system whose version the value set leaves open).
fn compose_fixes_version(vs: &Value, system: &str) -> bool {
    let includes: Vec<&Value> = vs["compose"]["include"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| !crate::backends::include_is_stored_expansion(i))
        .filter(|i| i["system"].as_str() == Some(system))
        .collect();
    !includes.is_empty() && includes.iter().all(|i| i["version"].is_string())
}

/// Whether `used` is a version `wanted` asks for: the same one, one its `x`
/// wildcards allow, or a release of the SNOMED CT edition it names.
fn version_matches(wanted: &str, used: &str) -> bool {
    if wanted == used {
        return true;
    }
    if wanted.contains("snomed.info/sct") {
        return used
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.starts_with("/version/"));
    }
    wanted.split('.').any(|s| s == "x")
        && crate::operations::expand::version_satisfies_wildcard(used, wanted)
}

// ── The compose derived from an expansion ────────────────────────────────────

/// Whether `vs` has no compose of its own: none, or the one derived from its
/// expansion when it was read.
fn has_own_compose(vs: &Value) -> bool {
    let Some(compose) = vs.get("compose").filter(|c| c.is_object()) else {
        return false;
    };
    !compose["include"]
        .as_array()
        .is_some_and(|i| i.iter().any(crate::backends::include_is_stored_expansion))
}

/// Mark `compose`, derived from the expansion of `vs`, when that cannot answer
/// any request (a page, or made with a text filter).
pub(crate) fn mark_incomplete(vs: &Value, compose: &mut Value) {
    let reason = partial(vs).map(|r| partial_message(vs, &r)).or_else(|| {
        values(&vs["expansion"], "filter")
            .first()
            .map(|f| parameter_message(vs, "filter", f, ""))
    });
    if let Some(text) = reason {
        compose["extension"] = json!([{ "url": INCOMPLETE_EXT, "valueString": text }]);
    }
}

/// An error when `compose` was derived from an incomplete expansion.
pub(crate) fn refuse_incomplete(compose: &Value) -> Result<(), HtsError> {
    let reason = compose["extension"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["url"].as_str() == Some(INCOMPLETE_EXT))
        .and_then(|e| e["valueString"].as_str());
    match reason {
        Some(text) => Err(refusal(text.to_owned())),
        None => Ok(()),
    }
}

/// An error when `vs` has no compose of its own and its stored expansion is
/// only part of one: whatever the request, it is not the value set.
pub(crate) fn refuse_partial(vs: &Value) -> Result<(), HtsError> {
    if has_own_compose(vs) || !vs["expansion"].is_object() {
        return Ok(());
    }
    match partial(vs) {
        Some(reason) => Err(refusal(partial_message(vs, &reason))),
        None => Ok(()),
    }
}

// ── Availability of what the compose names ───────────────────────────────────

/// The value set `canonical` names, as the request would find it: a
/// `tx-resource`, else stored.
async fn find_value_set<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    canonical: &str,
) -> Option<Value> {
    let (url, version) = split_canonical(canonical);
    let mut lookup = vec![json!({"name": "url", "valueUri": url})];
    if let Some(v) = version {
        lookup.push(json!({"name": "valueSetVersion", "valueString": v}));
    }
    lookup.extend(
        params
            .iter()
            .filter(|p| p["name"].as_str() == Some("tx-resource"))
            .cloned(),
    );
    crate::operations::validate_code::requested_value_set(state, &lookup).await
}

/// Whether the code system `system` (`version`, when named) is available. In
/// doubt (a lookup that fails, a code system answered without a stored one,
/// a version HTS compares otherwise), it is: the compose is then expanded and
/// says what is wrong.
async fn code_system_available<B: TerminologyBackend>(
    state: &AppState<B>,
    system: &str,
    version: Option<&str>,
) -> bool {
    if system.starts_with("urn:ietf:")
        || system == "http://unitsofmeasure.org"
        || crate::implicit_vs::is_implicit_vs_url(system)
    {
        return true;
    }
    let ctx = TenantContext::system();
    match state.backend().code_system_exists(&ctx, system).await {
        Ok(true) => {}
        Ok(false) => return false,
        Err(_) => return true,
    }
    // (a SNOMED CT version is an edition or release URI, matched otherwise)
    let Some(version) = version.filter(|v| !v.contains(['x', 'X', '*']) && !v.contains("snomed"))
    else {
        return true;
    };
    let n = CodeSystemOperations::count(
        state.backend(),
        &ctx,
        crate::types::ResourceSearchQuery {
            url: Some(system.to_owned()),
            version: Some(version.to_owned()),
            count: Some(1),
            ..Default::default()
        },
    )
    .await;
    !matches!(n, Ok(0))
}

async fn value_set_available<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    canonical: &str,
) -> bool {
    if canonical.starts_with('#') || crate::implicit_vs::is_implicit_vs_url(bare(canonical)) {
        return true;
    }
    if find_value_set(state, params, canonical).await.is_some() {
        return true;
    }
    // a lookup that fails is not "not there"
    let (url, version) = split_canonical(canonical);
    let n = ValueSetOperations::count(
        state.backend(),
        &TenantContext::system(),
        crate::types::ResourceSearchQuery {
            url: Some(url.to_owned()),
            version: version.map(str::to_owned),
            count: Some(1),
            ..Default::default()
        },
    )
    .await;
    !matches!(n, Ok(0))
}

/// Whether the stored expansion of `vs` is what answers: it has one, and no
/// compose of its own, or one that names a code system or value set that is
/// not available here (the compose cannot be expanded; the stored expansion
/// is the best answer there is). A compose that can be expanded is: the
/// stored expansion may have been made from other versions, or be stale.
async fn uses_stored<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> bool {
    if !vs["expansion"].is_object() {
        return false;
    }
    if !has_own_compose(vs) {
        return true;
    }
    let compose = &vs["compose"];
    for inc in ["include", "exclude"]
        .iter()
        .flat_map(|k| compose[*k].as_array().into_iter().flatten())
    {
        if let Some(system) = inc["system"].as_str()
            && !code_system_available(state, system, inc["version"].as_str()).await
        {
            return true;
        }
        for u in inc["valueSet"].as_array().into_iter().flatten() {
            if let Some(u) = u.as_str()
                && !value_set_available(state, params, u).await
            {
                return true;
            }
        }
    }
    false
}

// ── $validate-code ───────────────────────────────────────────────────────────

/// `$validate-code` against a value set whose stored expansion answers: an
/// error when that cannot (only what decides membership counts), and the
/// request to run — when the value set has a compose that cannot be used,
/// with the value set inline and its membership the stored expansion's.
pub(crate) async fn for_validate<B: TerminologyBackend>(
    state: &AppState<B>,
    params: Vec<Value>,
) -> Result<Vec<Value>, HtsError> {
    let Some(vs) = crate::operations::validate_code::requested_value_set(state, &params).await
    else {
        return Ok(params);
    };
    if !uses_stored(state, &params, &vs).await {
        return Ok(params);
    }
    if let Some(text) = problem(&vs, &params, Purpose::Validate) {
        return Err(refusal(text));
    }
    if !has_own_compose(&vs) {
        return Ok(params);
    }
    let Some(compose) = crate::import::bundle_parser::compose_from_expansion(&vs) else {
        return Ok(params);
    };
    let mut vs = vs;
    vs["compose"] = compose;
    let mut out: Vec<Value> = params
        .into_iter()
        .filter(|p| {
            !matches!(
                p["name"].as_str(),
                Some("url" | "valueSetVersion" | "valueSet")
            )
        })
        .collect();
    out.push(json!({"name": "valueSet", "resource": vs}));
    Ok(out)
}

// ── $expand ──────────────────────────────────────────────────────────────────

/// `$expand` of `vs` from its stored expansion, or of a value set that only
/// imports value sets answered so; `None` when the compose is what answers.
pub(crate) async fn expand<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> Option<Result<Bytes, HtsError>> {
    if uses_stored(state, params, vs).await {
        if let Some(text) = problem(vs, params, Purpose::Expand) {
            return Some(Err(refusal(text)));
        }
        let mut own = HashSet::new();
        let selected = select(&vs["expansion"]["contains"], params, &mut own);
        let mut used = Vec::new();
        carry_parameters(&vs["expansion"], None, &mut used);
        return Some(respond(state, params, vs, selected, used, &vs["expansion"]));
    }
    expand_imports(state, params, vs).await
}

/// A value set whose compose only imports value sets (one per include, no
/// excludes), each answered by its stored expansion: their codes, flat, as an
/// import has them. `None` for any other.
async fn expand_imports<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> Option<Result<Bytes, HtsError>> {
    let compose = vs.get("compose")?;
    if compose.get("exclude").is_some() {
        return None;
    }
    let includes = compose["include"].as_array()?;
    let mut imported = Vec::new();
    for inc in includes {
        let only_import = inc
            .as_object()
            .is_some_and(|o| o.keys().all(|k| k == "valueSet" || k == "extension"));
        let refs = inc["valueSet"].as_array()?;
        if !only_import || refs.len() != 1 {
            return None;
        }
        let canonical = refs[0].as_str()?;
        let inner = find_value_set(state, params, canonical).await?;
        if !uses_stored(state, params, &inner).await {
            return None;
        }
        imported.push(inner);
    }
    if imported.is_empty() {
        return None;
    }
    let mut seen = HashSet::new();
    let mut selected = Selected::default();
    let mut used = Vec::new();
    for inner in &imported {
        if let Some(text) = problem(inner, params, Purpose::Expand) {
            return Some(Err(refusal(text)));
        }
        let s = select(&inner["expansion"]["contains"], params, &mut seen);
        selected.flat.extend(s.flat);
        selected.dup |= s.dup;
        let names = ["used-codesystem", "used-supplement", "version"];
        carry_parameters(&inner["expansion"], Some(&names), &mut used);
        if let Some(url) = inner["url"].as_str() {
            let uri = match inner["version"].as_str() {
                Some(v) => format!("{url}|{v}"),
                None => url.to_owned(),
            };
            used.push(json!({"name": "used-valueset", "valueUri": uri}));
        }
    }
    // an import's codes are not placed in a hierarchy
    selected.dup = true;
    Some(respond(state, params, vs, selected, used, &Value::Null))
}

/// The codes of a stored expansion a request keeps.
#[derive(Default)]
struct Selected {
    /// In the stored hierarchy (a code left out: what is under it moves up).
    roots: Vec<Value>,
    /// In order, without `contains`.
    flat: Vec<Value>,
    /// A code was met twice: no hierarchy.
    dup: bool,
}

/// The codes of `contains` the request's `filter`, `activeOnly` and
/// `excludeNotForUI` keep.
fn select(contains: &Value, params: &[Value], seen: &mut HashSet<String>) -> Selected {
    let active_only = find_bool_param(params, "activeOnly") == Some(true);
    let not_for_ui = find_bool_param(params, "excludeNotForUI") == Some(true);
    let filter = find_str_param(params, "filter")
        .map(|f| f.trim().to_lowercase())
        .filter(|f| !f.is_empty());
    let keep = |c: &Value| {
        if active_only && c["inactive"].as_bool() == Some(true) {
            return false;
        }
        if not_for_ui && c["abstract"].as_bool() == Some(true) {
            return false;
        }
        let Some(f) = &filter else {
            return true;
        };
        let has = |s: Option<&str>| s.is_some_and(|s| s.to_lowercase().contains(f.as_str()));
        has(c["code"].as_str())
            || has(c["display"].as_str())
            || c["designation"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|d| has(d["value"].as_str()))
    };
    fn go(
        contains: &Value,
        keep: &impl Fn(&Value) -> bool,
        seen: &mut HashSet<String>,
        out: &mut Selected,
    ) -> Vec<Value> {
        let mut roots = Vec::new();
        for c in contains.as_array().into_iter().flatten() {
            let mut node = None;
            if let Some(code) = c["code"].as_str()
                && keep(c)
            {
                let key = format!(
                    "{}|{}#{code}",
                    c["system"].as_str().unwrap_or_default(),
                    c["version"].as_str().unwrap_or_default()
                );
                if seen.insert(key) {
                    let mut n = c.clone();
                    if let Some(o) = n.as_object_mut() {
                        o.remove("contains");
                    }
                    out.flat.push(n.clone());
                    node = Some(n);
                } else {
                    out.dup = true;
                }
            }
            let children = go(&c["contains"], keep, seen, out);
            match node {
                Some(mut n) => {
                    if !children.is_empty() {
                        n["contains"] = Value::Array(children);
                    }
                    roots.push(n);
                }
                None => roots.extend(children),
            }
        }
        roots
    }
    let mut out = Selected::default();
    out.roots = go(contains, &keep, seen, &mut out);
    out
}

/// Copy the parameters of a stored expansion (`only` those names, when given)
/// into `out`, once each.
fn carry_parameters(expansion: &Value, only: Option<&[&str]>, out: &mut Vec<Value>) {
    for p in expansion["parameter"].as_array().into_iter().flatten() {
        let Some(name) = p["name"].as_str() else {
            continue;
        };
        if only.is_some_and(|o| !o.contains(&name)) || out.contains(p) {
            continue;
        }
        out.push(p.clone());
    }
}

/// The parameters of the request an expansion reports.
fn request_parameters(params: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(l) = find_str_param(params, "displayLanguage") {
        out.push(json!({"name": "displayLanguage", "valueCode": l}));
    }
    for d in collect_str_params(params, "designation") {
        out.push(json!({"name": "designation", "valueString": d}));
    }
    for name in [
        "excludeNested",
        "activeOnly",
        "includeDesignations",
        "includeDefinition",
        "excludeNotForUI",
        "excludePostCoordinated",
    ] {
        if let Some(b) = find_bool_param(params, name) {
            out.push(json!({"name": name, "valueBoolean": b}));
        }
    }
    for name in ["offset", "count"] {
        if let Some(n) = int_param(params, name) {
            out.push(json!({"name": name, "valueInteger": n}));
        }
    }
    if let Some(f) = find_str_param(params, "filter").filter(|f| !f.trim().is_empty()) {
        out.push(json!({"name": "filter", "valueString": f}));
    }
    out
}

fn int_param(params: &[Value], name: &str) -> Option<i64> {
    let p = params.iter().find(|p| p["name"].as_str() == Some(name))?;
    p["valueInteger"]
        .as_i64()
        .or_else(|| find_str_param(params, name)?.trim().parse().ok())
}

/// The ValueSet answering the request: `vs`'s metadata, and an expansion of
/// `selected` with the request's paging, carrying `carried` parameters and
/// what `stored` (the stored expansion used, if one) says of itself.
fn respond<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
    selected: Selected,
    carried: Vec<Value>,
    stored: &Value,
) -> Result<Bytes, HtsError> {
    let offset = int_param(params, "offset").filter(|o| *o > 0);
    let count = int_param(params, "count").filter(|c| *c >= 0);
    let limit = params
        .iter()
        .find(|p| p["name"].as_str() == Some("__max_expansion_size__"))
        .and_then(|p| p["valueInteger"].as_u64())
        .unwrap_or(u64::from(state.max_expansion_size));
    if count.is_none() && selected.flat.len() as u64 > limit {
        return Err(HtsError::TooCostly(format!(
            "The value set expansion has too many codes to produce (>{limit})"
        )));
    }

    let mut parameter = request_parameters(params);
    let own: HashSet<String> = parameter
        .iter()
        .filter_map(|p| p["name"].as_str().map(str::to_owned))
        .chain(["count", "offset", "filter"].map(str::to_owned))
        .collect();
    for p in carried {
        if !p["name"].as_str().is_some_and(|n| own.contains(n)) && !parameter.contains(&p) {
            parameter.push(p);
        }
    }

    let mut expansion = json!({
        "identifier": format!("urn:uuid:{}", uuid::Uuid::new_v4()),
        "timestamp": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    });
    let mut unclosed = false;
    let mut extensions = Vec::new();
    for ext in stored["extension"].as_array().into_iter().flatten() {
        unclosed |= ext["url"].as_str() == Some(UNCLOSED_EXT);
        extensions.push(ext.clone());
    }
    if !extensions.is_empty() {
        expansion["extension"] = Value::Array(extensions);
    }
    if !unclosed {
        expansion["total"] = json!(selected.flat.len());
    }
    if let Some(o) = int_param(params, "offset").filter(|o| *o >= 0) {
        expansion["offset"] = json!(o);
    }
    if !parameter.is_empty() {
        expansion["parameter"] = Value::Array(parameter);
    }
    // R4 and R4B have no `expansion.property`
    if crate::wire::current().r5_class()
        && let Some(p) = stored["property"].as_array().filter(|p| !p.is_empty())
    {
        expansion["property"] = Value::Array(p.clone());
    }

    let hierarchy = !selected.dup
        && !unclosed
        && offset.is_none()
        && find_bool_param(params, "excludeNested") != Some(true)
        && count.is_none_or(|c| c as usize > selected.flat.len());
    let list = if hierarchy {
        selected.roots
    } else {
        selected.flat
    };
    let page: Vec<Value> = list
        .into_iter()
        .skip(offset.unwrap_or(0) as usize)
        .take(count.map_or(usize::MAX, |c| c as usize))
        .collect();
    if !page.is_empty() {
        expansion["contains"] = Value::Array(page);
    }

    let mut response = json!({"resourceType": "ValueSet"});
    for field in [
        "id",
        "language",
        "url",
        "version",
        "name",
        "title",
        "status",
        "experimental",
        "date",
        "publisher",
    ] {
        if let Some(v) = vs.get(field) {
            response[field] = v.clone();
        }
    }
    let exts: Vec<Value> = vs["extension"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            !matches!(
                e["url"].as_str(),
                Some(SUPPLEMENT_EXT)
                    | Some(
                        "http://hl7.org/fhir/StructureDefinition/structuredefinition-standards-status"
                    )
            )
        })
        .cloned()
        .collect();
    if !exts.is_empty() {
        response["extension"] = Value::Array(exts);
    }
    response["expansion"] = expansion;
    serde_json::to_vec(&response)
        .map(Bytes::from)
        .map_err(|e| HtsError::Internal(format!("JSON serialization failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vs(expansion: Value) -> Value {
        let mut e = expansion;
        e["contains"] = json!([
            {"system": "http://x", "version": "1.0", "code": "A", "display": "Alpha"},
            {"system": "http://x", "version": "1.0", "code": "B", "abstract": true,
             "contains": [{"system": "http://x", "version": "1.0", "code": "C", "inactive": true}]}
        ]);
        json!({"resourceType": "ValueSet", "url": "http://vs", "expansion": e})
    }

    fn param(name: &str, value: Value) -> Value {
        json!({"name": name, "valueString": value})
    }

    fn refused(expansion: Value, params: &[Value]) -> bool {
        problem(&vs(expansion), params, Purpose::Expand).is_some()
    }

    #[test]
    fn a_complete_expansion_is_used() {
        assert!(!refused(json!({}), &[]));
        assert!(!refused(json!({"total": 3, "offset": 0}), &[]));
        // the echo of a large page size
        assert!(!refused(
            json!({"parameter": [{"name": "count", "valueInteger": 1000}]}),
            &[]
        ));
    }

    #[test]
    fn part_of_an_expansion_is_refused() {
        assert!(refused(json!({"total": 4}), &[]));
        assert!(refused(json!({"total": 3, "offset": 3}), &[]));
        assert!(refused(
            json!({"parameter": [{"name": "count", "valueInteger": 3}]}),
            &[]
        ));
        assert_eq!(
            problem(&vs(json!({"total": 10})), &[], Purpose::Validate).unwrap(),
            "The value set http://vs has a stored expansion that is only part of its \
             expansion (3 of 10 codes), so the stored expansion can't be used for this request"
        );
    }

    #[test]
    fn a_filtered_expansion_answers_only_that_filter() {
        let made = json!({"parameter": [{"name": "filter", "valueString": "diab"}]});
        assert!(refused(made.clone(), &[]));
        assert!(refused(made.clone(), &[param("filter", "other".into())]));
        assert!(!refused(made.clone(), &[param("filter", "Diab".into())]));
        // $validate-code has no filter: never the value set
        assert!(problem(&vs(made), &[], Purpose::Validate).is_some());
    }

    #[test]
    fn a_narrower_selection_needs_the_same_request() {
        let made = json!({"parameter": [{"name": "activeOnly", "valueBoolean": true}]});
        assert!(refused(made.clone(), &[]));
        assert!(!refused(
            made,
            &[json!({"name": "activeOnly", "valueBoolean": true})]
        ));
    }

    #[test]
    fn another_code_system_version_is_refused() {
        let ask = |v: &str| [param("force-system-version", v.into())];
        assert!(!refused(json!({}), &ask("http://x|1.0")));
        assert!(!refused(json!({}), &ask("http://x|1.x")));
        assert!(refused(json!({}), &ask("http://x|2.0")));
        assert!(!refused(json!({}), &ask("http://other|2.0")));
    }

    #[test]
    fn displays_designations_and_properties_must_be_in_it() {
        let lang = |l: &str| [param("displayLanguage", l.into())];
        assert!(!refused(json!({}), &lang("en")));
        assert!(!refused(json!({}), &lang("en-US")));
        assert!(refused(json!({}), &lang("de")));
        let fr = json!({"parameter": [{"name": "displayLanguage", "valueCode": "fr-CA"}]});
        assert!(!refused(fr.clone(), &lang("fr")));
        assert!(refused(fr, &lang("fr-FR")));
        let designations = [json!({"name": "includeDesignations", "valueBoolean": true})];
        assert!(refused(json!({}), &designations));
        assert!(!refused(
            json!({"parameter": [{"name": "includeDesignations", "valueBoolean": true}]}),
            &designations
        ));
        let prop = |p: &str| [param("property", p.into())];
        assert!(refused(json!({}), &prop("inactive")));
        assert!(!refused(
            json!({"property": [{"code": "inactive", "uri": "http://u"}]}),
            &prop("inactive")
        ));
        assert!(refused(json!({}), &prop("*")));
        // $validate-code checks displays against the code system
        assert!(problem(&vs(json!({})), &lang("de"), Purpose::Validate).is_none());
    }

    #[test]
    fn a_dropped_code_hands_its_children_up() {
        let v = vs(json!({}));
        let all = select(&v["expansion"]["contains"], &[], &mut HashSet::new());
        assert_eq!(all.flat.len(), 3);
        assert_eq!(all.roots.len(), 2);
        let ui = [json!({"name": "excludeNotForUI", "valueBoolean": true})];
        let s = select(&v["expansion"]["contains"], &ui, &mut HashSet::new());
        let codes: Vec<&str> = s.roots.iter().filter_map(|c| c["code"].as_str()).collect();
        assert_eq!(codes, ["A", "C"]);
        let filtered = [param("filter", "alp".into())];
        let s = select(&v["expansion"]["contains"], &filtered, &mut HashSet::new());
        assert_eq!(s.flat.len(), 1);
    }

    #[test]
    fn the_derived_compose_carries_the_reason() {
        let part = vs(json!({"total": 99}));
        let compose = crate::import::bundle_parser::compose_from_expansion(&part).unwrap();
        assert!(refuse_incomplete(&compose).is_err());
        let whole = vs(json!({"total": 3}));
        let compose = crate::import::bundle_parser::compose_from_expansion(&whole).unwrap();
        assert!(refuse_incomplete(&compose).is_ok());
    }
}
