//! `ValueSet/$validate-code` answers that depend on what a value set's
//! imports (`compose.include[].valueSet`) say about a code system version.
//!
//! * A value set whose includes import value sets is the union of them. One
//!   of them on a code system version the server does not have makes the
//!   whole unexpandable, but a code another import has is still in it; and
//!   when the code is in none of them, but the unknown version is one of the
//!   code's system, whether the code is in that one cannot be said: the
//!   answer is the one that value set gives on its own
//!   (`UNKNOWN_CODESYSTEM_VERSION`, `x-caused-by-unknown-system`), not a plain
//!   "not in the value set" ([`answer_from_unknown_version_import`]).
//! * The version of a code system a value set implies (as tx.fhir.org): the
//!   highest version its includes name for that system, through its imports,
//!   unless one of them includes the system with no version (any version).
//!   A versionless code that is not in the value set is looked up in that
//!   version, and reported as unknown there when that version lacks it
//!   ([`add_unknown_in_implied_version`]).

use std::collections::HashSet;

use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::state::AppState;
use crate::traits::{CodeSystemOperations, TerminologyBackend, ValueSetOperations};
use crate::types::ValidationIssue;

use crate::operations::params::{
    coding_entries_from_codeable_concept, collect_resource_params, extract_coding_full,
    find_codeable_concept_param, find_str_param,
};

/// The ValueSet a canonical (`url` or `url|version`) names: a request-given
/// `tx-resource` first, else the stored one.
async fn resolve_value_set<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    canonical: &str,
) -> Option<Value> {
    let (url, version) = match canonical.split_once('|') {
        Some((u, v)) => (u, Some(v)),
        None => (canonical, None),
    };
    if let Some(vs) = collect_resource_params(params, "tx-resource")
        .into_iter()
        .find(|r| {
            r.get("resourceType").and_then(Value::as_str) == Some("ValueSet")
                && r.get("url").and_then(Value::as_str) == Some(url)
                && version.is_none_or(|v| r.get("version").and_then(Value::as_str) == Some(v))
        })
    {
        return Some(vs);
    }
    ValueSetOperations::find_stored(
        state.backend(),
        &TenantContext::system(),
        crate::types::ResourceSearchQuery {
            url: Some(url.to_owned()),
            version: version.map(str::to_owned),
            count: Some(1),
            ..Default::default()
        },
    )
    .await
    .ok()?
    .pop()
}

fn includes(vs: &Value) -> &[Value] {
    vs.pointer("/compose/include")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn has_excludes(vs: &Value) -> bool {
    vs.pointer("/compose/exclude")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
}

fn imports(include: &Value) -> Vec<&str> {
    include
        .get("valueSet")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// The versions of `system` stored on the server.
async fn stored_versions<B: TerminologyBackend>(state: &AppState<B>, system: &str) -> Vec<String> {
    CodeSystemOperations::find_stored(
        state.backend(),
        &TenantContext::system(),
        crate::types::ResourceSearchQuery {
            url: Some(system.to_owned()),
            count: Some(100),
            ..Default::default()
        },
    )
    .await
    .map(|hits| {
        hits.iter()
            .filter_map(|cs| cs.get("version").and_then(Value::as_str).map(str::to_owned))
            .collect()
    })
    .unwrap_or_default()
}

/// The systems of the codings a request gives.
fn request_systems(params: &[Value]) -> Vec<String> {
    let systems = match extract_coding_full(params, "coding") {
        Some((system, _, _, _)) => vec![system],
        None => match find_codeable_concept_param(params)
            .as_ref()
            .and_then(coding_entries_from_codeable_concept)
        {
            Some(codings) => codings
                .iter()
                .filter_map(|c| c.get("system").and_then(Value::as_str).map(str::to_owned))
                .collect(),
            None => find_str_param(params, "system").into_iter().collect(),
        },
    };
    systems.into_iter().filter(|s| !s.is_empty()).collect()
}

fn result_of(value: &Value) -> Option<bool> {
    value
        .get("parameter")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some("result"))?
        .get("valueBoolean")?
        .as_bool()
}

fn issues_of(value: &Value) -> Vec<&Value> {
    value
        .get("parameter")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("name").and_then(Value::as_str) == Some("issues"))
        .filter_map(|p| p.pointer("/resource/issue").and_then(Value::as_array))
        .flatten()
        .collect()
}

fn message_id(issue: &Value) -> Option<&str> {
    issue
        .get("extension")
        .and_then(Value::as_array)?
        .iter()
        .find(|e| {
            e.get("url")
                .and_then(Value::as_str)
                .is_some_and(|u| u.ends_with("operationoutcome-message-id"))
        })?
        .get("valueString")
        .and_then(Value::as_str)
}

/// A version is "unknown" when the code system is stored, but not at it.
fn unknown_version(stored: &[String], version: &str) -> bool {
    !stored.is_empty()
        && !stored
            .iter()
            .any(|s| s == version || s.starts_with(version))
}

/// A `false` answer against a stored value set made only of imports (and
/// includes of code systems), with no excludes, where an imported value set
/// includes a code system on a version the server does not have. The value
/// set is the union of its imports; such a value set cannot be expanded, and
/// the answer said "not in the value set" for every code. Instead, each
/// import is asked on its own:
///
/// * one that has the code makes the answer `true` (its answer is the
///   answer);
/// * else, one that includes the code's system on the unknown version may
///   have it: its answer, which says so (`UNKNOWN_CODESYSTEM_VERSION`,
///   `x-caused-by-unknown-system`), is the answer.
///
/// `None` when that does not apply. Only one level of imports is looked
/// through, and only imported value sets that import nothing themselves; the
/// code and coding forms only (the CodeableConcept answer has a shape of its
/// own).
pub(super) async fn answer_from_unknown_version_import<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> Option<Value> {
    if find_codeable_concept_param(params).is_some()
        || find_str_param(params, "url").is_none()
        || has_excludes(vs)
    {
        return None;
    }
    let systems = request_systems(params);
    let [system] = systems.as_slice() else {
        return None;
    };
    let mut imported: Vec<&str> = Vec::new();
    for include in includes(vs) {
        let urls = imports(include);
        if urls.is_empty() {
            continue;
        }
        // An include that imports several value sets is their intersection.
        if urls.len() > 1 || include.get("system").is_some() {
            return None;
        }
        imported.push(urls[0]);
    }
    if imported.is_empty() {
        return None;
    }
    // (canonical, whether it includes the code's system on an unknown version)
    let mut children: Vec<(&str, bool)> = Vec::new();
    let mut any_unknown = false;
    for canonical in imported {
        let child = resolve_value_set(state, params, canonical).await?;
        if includes(&child).iter().any(|i| !imports(i).is_empty()) {
            return None;
        }
        let mut for_code_system = false;
        for include in includes(&child) {
            let (Some(s), Some(v)) = (
                include.get("system").and_then(Value::as_str),
                include.get("version").and_then(Value::as_str),
            ) else {
                continue;
            };
            if unknown_version(&stored_versions(state, s).await, v) {
                any_unknown = true;
                for_code_system |= s == system.as_str();
            }
        }
        children.push((canonical, for_code_system));
    }
    if !any_unknown {
        return None;
    }
    let mut cannot_say: Option<Value> = None;
    for (canonical, for_code_system) in children {
        let mut child_params: Vec<Value> = params
            .iter()
            .filter(|p| p.get("name").and_then(Value::as_str) != Some("valueSetVersion"))
            .cloned()
            .collect();
        for p in child_params.iter_mut() {
            if p.get("name").and_then(Value::as_str) == Some("url") {
                *p = json!({"name": "url", "valueUri": canonical});
            }
        }
        let Ok(answer) = Box::pin(super::process_vs_validate_code(state, child_params)).await
        else {
            continue;
        };
        // The imported value set's answer stands for the whole only when
        // nothing in it names that value set.
        let bare = canonical.split('|').next().unwrap_or(canonical);
        let names_child = issues_of(&answer).iter().any(|i| {
            i.pointer("/details/text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains(bare))
        });
        if result_of(&answer) == Some(true) {
            if !names_child {
                return Some(answer);
            }
            continue;
        }
        if !for_code_system || cannot_say.is_some() {
            continue;
        }
        let caused_by_unknown_version = answer
            .get("parameter")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|p| {
                p.get("name").and_then(Value::as_str) == Some("x-caused-by-unknown-system")
                    && p.get("valueCanonical")
                        .and_then(Value::as_str)
                        .is_some_and(|c| c.starts_with(&format!("{system}|")))
            });
        // Only an answer that is about the unknown version alone.
        let only_unknown_version = issues_of(&answer)
            .iter()
            .all(|i| message_id(i) == Some("UNKNOWN_CODESYSTEM_VERSION"));
        if result_of(&answer) == Some(false) && caused_by_unknown_version && only_unknown_version {
            cannot_say = Some(answer);
        }
    }
    cannot_say
}

/// Collects the versions the includes of `vs` (and of the value sets it
/// imports) name for `system`; `any` is set when one includes it with none.
async fn collect_versions<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
    system: &str,
    seen: &mut HashSet<String>,
    versions: &mut Vec<String>,
    any: &mut bool,
) {
    let key = format!(
        "{}|{}",
        vs.get("url").and_then(Value::as_str).unwrap_or_default(),
        vs.get("version")
            .and_then(Value::as_str)
            .unwrap_or_default()
    );
    if !seen.insert(key) {
        return;
    }
    for include in includes(vs) {
        if include.get("system").and_then(Value::as_str) == Some(system) {
            match include.get("version").and_then(Value::as_str) {
                Some(v) => versions.push(v.to_owned()),
                None => *any = true,
            }
        }
        for canonical in imports(include) {
            if let Some(child) = resolve_value_set(state, params, canonical).await {
                Box::pin(collect_versions(
                    state, params, &child, system, seen, versions, any,
                ))
                .await;
            }
        }
    }
}

/// The version of `system` that `vs` implies: the highest one its includes
/// name, through imports; `None` when one includes the system with no
/// version, or none names one.
async fn implied_version<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
    system: &str,
) -> Option<String> {
    let mut versions = Vec::new();
    let mut any = false;
    collect_versions(
        state,
        params,
        vs,
        system,
        &mut HashSet::new(),
        &mut versions,
        &mut any,
    )
    .await;
    if any {
        return None;
    }
    versions
        .into_iter()
        .max_by(|a, b| crate::version_order::compare_versions(Some(a), Some(b)))
}

/// To a `false` answer: for each versionless coding whose code is not in the
/// value set, when the value set implies a version of its code system that
/// the server has (complete content) and that version lacks the code, the
/// `Unknown_Code_in_Version` error naming it (as tx.fhir.org). A coding that
/// already has an issue saying its code or system is unknown is left alone.
pub(super) async fn add_unknown_in_implied_version<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
    value: &mut Value,
) {
    // (system, code, element path of the code)
    let mut codings: Vec<(String, String, String)> = Vec::new();
    if let Some(code) = find_str_param(params, "code") {
        if find_str_param(params, "version").is_none()
            && let Some(system) = find_str_param(params, "system")
        {
            codings.push((system, code, "code".to_owned()));
        }
    } else if let Some((system, code, _, version)) = extract_coding_full(params, "coding") {
        if version.is_none() && !system.is_empty() {
            codings.push((system, code, "Coding.code".to_owned()));
        }
    } else if let Some(entries) = find_codeable_concept_param(params)
        .as_ref()
        .and_then(coding_entries_from_codeable_concept)
    {
        for (i, c) in entries.iter().enumerate() {
            if c.get("version").is_some() {
                continue;
            }
            if let (Some(system), Some(code)) = (
                c.get("system").and_then(Value::as_str),
                c.get("code").and_then(Value::as_str),
            ) {
                codings.push((
                    system.to_owned(),
                    code.to_owned(),
                    format!("CodeableConcept.coding[{i}].code"),
                ));
            }
        }
    }
    let ctx = TenantContext::system();
    let mut add: Vec<ValidationIssue> = Vec::new();
    for (system, code, path) in codings {
        // SNOMED CT names editions and versions its own way.
        if system.starts_with("http://snomed.info/") {
            continue;
        }
        let issues = issues_of(value);
        let expression_is = |i: &Value| {
            i.get("expression")
                .and_then(Value::as_array)
                .is_some_and(|e| e.iter().any(|x| x.as_str() == Some(path.as_str())))
        };
        // Only a code the answer says is not in the value set.
        let not_in_vs = issues.iter().any(|i| {
            expression_is(i)
                && matches!(
                    i.pointer("/details/coding/0/code").and_then(Value::as_str),
                    Some("not-in-vs" | "this-code-not-in-vs")
                )
        });
        let already = issues.iter().any(|i| {
            matches!(
                i.pointer("/details/coding/0/code").and_then(Value::as_str),
                Some("invalid-code" | "not-found")
            ) && (expression_is(i)
                || i.pointer("/details/text")
                    .and_then(Value::as_str)
                    .is_some_and(|t| t.contains(&format!("'{system}'"))))
        });
        if !not_in_vs || already {
            continue;
        }
        let Some(version) = implied_version(state, params, vs, &system).await else {
            continue;
        };
        if !stored_versions(state, &system).await.contains(&version)
            || !crate::operations::include_checks::is_complete(state, &ctx, &system).await
            || crate::operations::include_checks::code_exists(
                state,
                &ctx,
                &system,
                Some(&version),
                &code,
            )
            .await
        {
            continue;
        }
        add.push(ValidationIssue {
            severity: "error".into(),
            fhir_code: "code-invalid".into(),
            tx_code: "invalid-code".into(),
            text: format!("Unknown code '{code}' in the CodeSystem '{system}' version '{version}'"),
            expression: Some(path.clone()),
            location: Some(path),
            message_id: Some("Unknown_Code_in_Version".into()),
        });
    }
    if add.is_empty() {
        return;
    }
    super::merge_issues(value, add);
    // Errors before warnings before information, as every answer has them.
    let rank = |i: &Value| match i.get("severity").and_then(Value::as_str) {
        Some("fatal") => 0,
        Some("error") => 1,
        Some("warning") => 2,
        _ => 3,
    };
    if let Some(parameter) = value.get_mut("parameter").and_then(Value::as_array_mut) {
        for p in parameter.iter_mut() {
            if p.get("name").and_then(Value::as_str) == Some("issues")
                && let Some(list) = p
                    .pointer_mut("/resource/issue")
                    .and_then(Value::as_array_mut)
            {
                list.sort_by_key(rank);
            }
        }
    }
}
