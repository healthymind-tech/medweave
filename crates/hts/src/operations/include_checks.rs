//! Value set definitions that name codes their code systems do not have.
//!
//! A `compose.include` that enumerates a code, or filters on a concept
//! (`concept is-a X`, `concept in A,B`, …), that is not in the code system
//! is a broken definition. It still has an expansion — the other codes — so
//! `$expand` answers, and says what it left out in an `expansion-issue`
//! (tx.fhir.org `VALUESET_EXPANSION_INCLUDE_UNKNOWN_CODE` /
//! `VALUESET_EXPANSION_FILTER_UNKNOWN_CODE`). A `$validate-code` that fails
//! against such a value set reports the broken definition too
//! (`VALUESET_INVALID_FOR_VALIDATION`): it may be why the code failed.

use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::state::AppState;
use crate::traits::{CodeSystemOperations, TerminologyBackend};
use crate::types::{ValidateCodeRequest, ValidationIssue};

/// Most enumerated codes of one include that are checked one by one.
const MAX_CHECKED_CODES: usize = 200;

/// Filter operators whose value names concepts of the code system (as
/// tx.fhir.org: `not-in` and `regex` are not checked).
const CONCEPT_OPS: [&str; 8] = [
    "is-a",
    "is-not-a",
    "descendent-of",
    "descendent-leaf",
    "child-of",
    "generalizes",
    "=",
    "in",
];

/// One code a value set definition names that its code system lacks.
pub(crate) enum IncludeProblem {
    /// An enumerated `concept.code`.
    Code {
        code: String,
        /// `system|version` of the code system checked.
        system: String,
    },
    /// A filter whose value names a code the code system does not have.
    Filter {
        /// `property op value`, as written.
        filter: String,
        /// `system|version` of the code system checked.
        system: String,
    },
}

impl IncludeProblem {
    /// The `$expand` issue text.
    fn expansion_text(&self) -> String {
        match self {
            Self::Code { code, system } => format!(
                "The value set includes the code '{code}', which is not in the code system \
                 '{system}', so it is not in the expansion"
            ),
            Self::Filter { filter, system } => format!(
                "The value set include filter '{filter}' refers to a code that is not in the \
                 code system '{system}', so the filter matches no codes"
            ),
        }
    }

    /// Why the value set is not valid, for `$validate-code`.
    fn reason(&self) -> String {
        match self {
            Self::Code { code, system } => format!(
                "The value set includes the code '{code}', which is not in the code system \
                 '{system}'"
            ),
            Self::Filter { filter, system } => format!(
                "The value set include filter '{filter}' refers to a code that is not in the \
                 code system '{system}'"
            ),
        }
    }

    fn message_id(&self) -> &'static str {
        match self {
            Self::Code { .. } => "VALUESET_EXPANSION_INCLUDE_UNKNOWN_CODE",
            Self::Filter { .. } => "VALUESET_EXPANSION_FILTER_UNKNOWN_CODE",
        }
    }
}

/// `true` when `code` is in the code system (`version`, or the one used).
/// A code system that cannot be checked counts as having the code: this
/// only reports codes known to be missing.
pub(crate) async fn code_exists<B: TerminologyBackend>(
    state: &AppState<B>,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    code: &str,
) -> bool {
    let req = ValidateCodeRequest {
        url: None,
        value_set_version: None,
        system: Some(system.to_owned()),
        code: code.to_owned(),
        version: version.map(str::to_owned),
        display: None,
        date: None,
        include_abstract: None,
        input_form: None,
        lenient_display_validation: None,
        default_value_set_versions: std::collections::HashMap::new(),
    };
    let found = match CodeSystemOperations::validate_code(state.backend(), ctx, req).await {
        Ok(resp) => resp.result || !resp.issues.iter().any(|i| i.tx_code == "invalid-code"),
        Err(_) => true,
    };
    // A case-insensitive code system has the code in another case.
    found
        || CodeSystemOperations::stored_spelling(state.backend(), ctx, system, version, code)
            .await
            .ok()
            .flatten()
            .is_some()
        // A code in a code space the code system reserves for its users.
        || crate::supplements::stored_code_system(state.backend(), ctx, system, version)
            .await
            .is_some_and(|cs| crate::extension_codes::reserved_default_display(&cs, code).is_some())
}

/// What [`include_problems`] looks at.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> {
    /// Check enumerated `concept.code`s.
    pub codes: bool,
    /// Check concept filters.
    pub filters: bool,
    /// Only the includes, and of their enumerated codes only the ones, that
    /// could have matched these `(system, code)` codings (a validation that
    /// failed: another include, or another listed code, is not why).
    pub relevant: Option<&'a [(Option<String>, String)]>,
}

/// The codes `vs`'s includes name that their code systems lack, with the
/// index of the include naming each.
///
/// `used` gives the `system|version` an expansion used for a system (its
/// `used-codesystem` parameters); otherwise the include's version or the
/// stored one names it. `present` lists codes known to be in the code system
/// already (an expansion's members), which are not checked again.
pub(crate) async fn include_problems<B: TerminologyBackend>(
    state: &AppState<B>,
    vs: &Value,
    used: &[String],
    present: &std::collections::HashSet<(String, String)>,
    scope: Scope<'_>,
) -> Vec<(usize, IncludeProblem)> {
    let ctx = TenantContext::system();
    let mut out = Vec::new();
    let Some(includes) = vs.pointer("/compose/include").and_then(Value::as_array) else {
        return out;
    };
    for (index, inc) in includes.iter().enumerate() {
        let Some(system) = inc.get("system").and_then(Value::as_str) else {
            continue;
        };
        let relevant_codes: Option<Vec<&str>> = scope.relevant.map(|codings| {
            codings
                .iter()
                .filter(|(s, _)| s.as_deref().is_none_or(|s| s == system))
                .map(|(_, c)| c.as_str())
                .collect()
        });
        if relevant_codes.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let version = inc.get("version").and_then(Value::as_str);
        let concepts: Vec<&str> = if scope.codes {
            inc.get("concept")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|c| c.get("code").and_then(Value::as_str))
                .filter(|c| relevant_codes.as_ref().is_none_or(|r| r.contains(c)))
                .collect()
        } else {
            Vec::new()
        };
        let filters: Vec<(&str, &str, &str)> = if scope.filters {
            inc.get("filter")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|f| {
                    Some((
                        f.get("property")?.as_str()?,
                        f.get("op")?.as_str()?,
                        f.get("value")?.as_str()?,
                    ))
                })
                .filter(|(p, op, _)| matches!(*p, "concept" | "code") && CONCEPT_OPS.contains(op))
                .collect()
        } else {
            Vec::new()
        };
        if concepts.is_empty() && filters.is_empty() {
            continue;
        }
        if !CodeSystemOperations::code_system_exists(state.backend(), &ctx, system)
            .await
            .unwrap_or(false)
        {
            continue;
        }
        let before = out.len();
        let label = match used.iter().find(|u| u.split('|').next() == Some(system)) {
            Some(u) => u.clone(),
            None => {
                let v = match version {
                    Some(v) => Some(v.to_owned()),
                    None => CodeSystemOperations::code_system_version_for_url(
                        state.backend(),
                        &ctx,
                        system,
                    )
                    .await
                    .ok()
                    .flatten(),
                };
                match v {
                    Some(v) => format!("{system}|{v}"),
                    None => system.to_owned(),
                }
            }
        };
        let check_version = version
            .map(str::to_owned)
            .or_else(|| label.split_once('|').map(|(_, v)| v.to_owned()));
        let unchecked: Vec<&str> = concepts
            .into_iter()
            .filter(|c| !present.contains(&(system.to_owned(), (*c).to_owned())))
            .collect();
        if unchecked.len() <= MAX_CHECKED_CODES {
            for code in unchecked {
                if !code_exists(state, &ctx, system, check_version.as_deref(), code).await {
                    out.push((
                        index,
                        IncludeProblem::Code {
                            code: code.to_owned(),
                            system: label.clone(),
                        },
                    ));
                }
            }
        }
        for (prop, op, value) in filters {
            let codes: Vec<&str> = if op == "in" {
                value.split(',').map(str::trim).collect()
            } else {
                vec![value]
            };
            let mut missing = false;
            for code in codes.into_iter().filter(|c| !c.is_empty()) {
                if !code_exists(state, &ctx, system, check_version.as_deref(), code).await {
                    missing = true;
                    break;
                }
            }
            if missing {
                out.push((
                    index,
                    IncludeProblem::Filter {
                        filter: format!("{prop} {op} {value}"),
                        system: label.clone(),
                    },
                ));
            }
        }
        // Only a complete code system can say a code is not in it (read
        // only when there is something to report: the resource may be large).
        if out.len() > before && !is_complete(state, &ctx, system).await {
            out.truncate(before);
        }
    }
    out
}

/// `true` when `system` is stored and its content is complete (not a
/// fragment, example or supplement, which may lack codes that exist).
pub(crate) async fn is_complete<B: TerminologyBackend>(
    state: &AppState<B>,
    ctx: &TenantContext,
    system: &str,
) -> bool {
    let content = CodeSystemOperations::find_stored(
        state.backend(),
        ctx,
        crate::types::ResourceSearchQuery {
            url: Some(system.to_owned()),
            count: Some(1),
            ..Default::default()
        },
    )
    .await
    .ok()
    .and_then(|mut v| v.pop());
    let Some(cs) = content else {
        return true;
    };
    // A code system that reserves a code space for codes others define
    // cannot say a code in it does not exist.
    let reserves = cs
        .get("extension")
        .and_then(Value::as_array)
        .is_some_and(|e| {
            e.iter().any(|x| {
                x.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| u.ends_with("codesystem-reservedCodeSpace"))
            })
        });
    !reserves
        && cs
            .get("content")
            .and_then(Value::as_str)
            .is_none_or(|c| c == "complete")
}

/// The includes of `vs` with a filter that names a code its code system
/// lacks. Such a filter matches no codes, so the include contributes none
/// (as tx.fhir.org): the value set without them is the one to expand or
/// validate against.
pub(crate) async fn broken_filter_includes<B: TerminologyBackend>(
    state: &AppState<B>,
    vs: &Value,
) -> Vec<usize> {
    let mut idx: Vec<usize> = include_problems(
        state,
        vs,
        &[],
        &std::collections::HashSet::new(),
        Scope {
            codes: false,
            filters: true,
            relevant: None,
        },
    )
    .await
    .into_iter()
    .map(|(i, _)| i)
    .collect();
    idx.dedup();
    idx
}

/// `vs` without the includes at `drop`.
pub(crate) fn without_includes(vs: &Value, drop: &[usize]) -> Value {
    let mut out = vs.clone();
    if let Some(includes) = out
        .pointer_mut("/compose/include")
        .and_then(Value::as_array_mut)
    {
        let mut i = 0;
        includes.retain(|_| {
            let keep = !drop.contains(&i);
            i += 1;
            keep
        });
    }
    out
}

/// `params` naming `vs` inline (`valueSet`) in place of `url` /
/// `valueSetVersion` / an earlier `valueSet`.
pub(crate) fn with_inline_value_set(params: &[Value], vs: Value) -> Vec<Value> {
    let mut out: Vec<Value> = params
        .iter()
        .filter(|p| {
            !matches!(
                p.get("name").and_then(Value::as_str),
                Some("url" | "valueSetVersion" | "valueSet")
            )
        })
        .cloned()
        .collect();
    out.push(json!({"name": "valueSet", "resource": vs}));
    out
}

/// Add `problems` to an expansion as an `expansion-issue`: warnings in a
/// contained OperationOutcome the expansion's extension refers to.
pub(crate) fn add_expansion_issues(vs: &mut Value, problems: &[(usize, IncludeProblem)]) {
    if problems.is_empty() || vs.get("resourceType").and_then(Value::as_str) != Some("ValueSet") {
        return;
    }
    let issues: Vec<Value> = problems
        .iter()
        .map(|(_, p)| {
            json!({
                "extension": [{
                    "url": "http://hl7.org/fhir/StructureDefinition/operationoutcome-message-id",
                    "valueString": p.message_id(),
                }],
                "severity": "warning",
                "code": "code-invalid",
                "details": {
                    "coding": [{
                        "system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                        "code": "invalid-code",
                    }],
                    "text": p.expansion_text(),
                },
            })
        })
        .collect();
    let contained = vs
        .as_object_mut()
        .map(|o| o.entry("contained").or_insert_with(|| json!([])));
    let Some(Value::Array(contained)) = contained else {
        return;
    };
    let mut n = 1;
    let id = loop {
        let id = format!("oo{n}");
        if !contained
            .iter()
            .any(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            break id;
        }
        n += 1;
    };
    contained.push(json!({"resourceType": "OperationOutcome", "id": id, "issue": issues}));
    if let Some(exp) = vs.get_mut("expansion").and_then(Value::as_object_mut) {
        let ext = exp.entry("extension").or_insert_with(|| json!([]));
        if let Value::Array(ext) = ext {
            ext.push(json!({
                "url": "http://hl7.org/fhir/StructureDefinition/expansion-issue",
                "valueReference": {"reference": format!("#{id}")},
            }));
        }
    }
}

/// `VALUESET_INVALID_FOR_VALIDATION` issues for a failed `$validate-code`.
pub(crate) fn invalid_for_validation(
    vs_label: &str,
    problems: &[(usize, IncludeProblem)],
) -> Vec<ValidationIssue> {
    problems
        .iter()
        .map(|(_, p)| ValidationIssue {
            severity: "error".into(),
            fhir_code: "invalid".into(),
            tx_code: "vs-invalid".into(),
            text: format!("The value set '{vs_label}' is not valid: {}", p.reason()),
            expression: None,
            location: None,
            message_id: Some("VALUESET_INVALID_FOR_VALIDATION".into()),
        })
        .collect()
}

/// The members of an expansion, as `(system, code)`, and the
/// `used-codesystem` values, when it is the whole expansion (not a page).
pub(crate) fn expansion_members(
    vs: &Value,
) -> (std::collections::HashSet<(String, String)>, Vec<String>) {
    fn walk(contains: Option<&Value>, out: &mut std::collections::HashSet<(String, String)>) {
        for c in contains.and_then(Value::as_array).into_iter().flatten() {
            if let (Some(s), Some(code)) = (
                c.get("system").and_then(Value::as_str),
                c.get("code").and_then(Value::as_str),
            ) {
                out.insert((s.to_owned(), code.to_owned()));
            }
            walk(c.get("contains"), out);
        }
    }
    let mut members = std::collections::HashSet::new();
    walk(vs.pointer("/expansion/contains"), &mut members);
    let used = vs
        .pointer("/expansion/parameter")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("name").and_then(Value::as_str) == Some("used-codesystem"))
        .filter_map(|p| p.get("valueUri").and_then(Value::as_str).map(str::to_owned))
        .collect();
    (members, used)
}

/// A value set that includes itself, directly or through others, reported
/// as tx.fhir.org words it (`VALUESET_CIRCULAR_REFERENCE`): "Found a
/// circularity pointing to X processing ValueSet with pathway [A, B, …]",
/// each value set named `url|version`. Any other error is returned as is.
pub(crate) async fn circularity_error<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    err: crate::error::HtsError,
) -> crate::error::HtsError {
    use crate::error::HtsError;
    let HtsError::VsInvalid(msg) = &err else {
        return err;
    };
    let list = |s: &str| -> Vec<String> {
        s.split(", ")
            .filter(|x| !x.is_empty())
            .map(str::to_owned)
            .collect()
    };
    // (pointing to, pathway)
    let (target, pathway) =
        if let Some(rest) = msg.strip_prefix("Cyclic reference detected when excluding ") {
            let Some((origin, via)) = rest.split_once(" via [") else {
                return err;
            };
            let via = via.trim_end_matches(']');
            (origin.to_owned(), list(via))
        } else if let Some(rest) = msg.strip_prefix("Cyclic reference detected when including ") {
            let Some((target, via)) = rest.split_once(" via [") else {
                return err;
            };
            let Some((via, _)) = via.split_once(']') else {
                return err;
            };
            let root = crate::operations::params::find_str_param(params, "url").or_else(|| {
                crate::operations::params::find_resource_param(params, "valueSet")
                    .and_then(|vs| vs.get("url").and_then(Value::as_str).map(str::to_owned))
            });
            let mut pathway: Vec<String> = root.into_iter().collect();
            pathway.extend(list(via));
            (target.to_owned(), pathway)
        } else {
            return err;
        };
    let root = pathway.first().cloned().unwrap_or_default();
    let mut named = Vec::with_capacity(pathway.len());
    for url in &pathway {
        named.push(vs_label(state, params, &root, url).await);
    }
    let target = vs_label(state, params, &root, &target).await;
    HtsError::VsInvalid(format!(
        "Found a circularity pointing to {target} processing ValueSet with pathway [{}]",
        named.join(", ")
    ))
}

/// `url|version` of the value set `url` names (a `#fragment` within `root`).
async fn vs_label<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    root: &str,
    url: &str,
) -> String {
    if url.starts_with('#') {
        let base = root.split('|').next().unwrap_or(root);
        return format!("{base}{url}");
    }
    if url.contains('|') {
        return url.to_owned();
    }
    let from_request = crate::operations::params::collect_resource_params(params, "tx-resource")
        .into_iter()
        .chain(crate::operations::params::find_resource_param(
            params, "valueSet",
        ))
        .find(|r| {
            r.get("resourceType").and_then(Value::as_str) == Some("ValueSet")
                && r.get("url").and_then(Value::as_str) == Some(url)
        });
    let vs = match from_request {
        Some(vs) => Some(vs),
        None => crate::traits::ValueSetOperations::find_stored(
            state.backend(),
            &TenantContext::system(),
            crate::types::ResourceSearchQuery {
                url: Some(url.to_owned()),
                count: Some(1),
                ..Default::default()
            },
        )
        .await
        .ok()
        .and_then(|mut v| v.pop()),
    };
    match vs
        .as_ref()
        .and_then(|v| v.get("version").and_then(Value::as_str))
    {
        Some(v) => format!("{url}|{v}"),
        None => url.to_owned(),
    }
}

/// The expansion parameters a ValueSet's compose declares
/// (`valueset-expansion-parameter`): `(name, value)` as text.
fn compose_expansion_parameters(vs: &Value) -> Vec<(String, String)> {
    vs["compose"]["extension"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| {
            e["url"].as_str()
                == Some("http://hl7.org/fhir/StructureDefinition/valueset-expansion-parameter")
        })
        .filter_map(|e| {
            let subs = e["extension"].as_array()?;
            let name = subs
                .iter()
                .find(|s| s["url"] == "name")
                .and_then(|s| s["valueCode"].as_str().or(s["valueString"].as_str()))?;
            let value = subs.iter().find(|s| s["url"] == "value").and_then(|s| {
                s.as_object()?.iter().find_map(|(k, v)| {
                    if !k.starts_with("value") {
                        return None;
                    }
                    match v {
                        Value::String(t) => Some(t.clone()),
                        Value::Bool(b) => Some(b.to_string()),
                        _ => None,
                    }
                })
            })?;
            Some((name.to_string(), value))
        })
        .collect()
}

/// A ValueSet whose compose declares `versionsMatch = true`: an enumerated
/// exclude applies whatever the version of the code system, so the excludes
/// lose their version. `None` when nothing changes.
pub(crate) fn versions_match_rewrite(vs: &Value) -> Option<Value> {
    let matches = compose_expansion_parameters(vs)
        .iter()
        .any(|(n, v)| n == "versionsMatch" && v.eq_ignore_ascii_case("true"));
    if !matches {
        return None;
    }
    let pinned = |e: &Value| e.get("version").is_some() && e.get("concept").is_some();
    if !vs["compose"]["exclude"]
        .as_array()
        .is_some_and(|ex| ex.iter().any(pinned))
    {
        return None;
    }
    let mut out = vs.clone();
    for e in out["compose"]["exclude"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        if pinned(e) {
            if let Some(o) = e.as_object_mut() {
                o.remove("version");
            }
        }
    }
    Some(out)
}

/// The `system-version` defaults a ValueSet's compose declares, for the
/// code systems the request gives no `system-version` of its own: added to
/// the request so they apply as the request's own would.
pub(crate) fn with_compose_system_versions(params: &mut Vec<Value>, vs: &Value) {
    let requested: Vec<String> = params
        .iter()
        .filter(|p| p["name"] == "system-version")
        .filter_map(|p| {
            ["valueCanonical", "valueUri", "valueString"]
                .iter()
                .find_map(|k| p[*k].as_str())
                .map(|c| c.split('|').next().unwrap_or(c).to_string())
        })
        .collect();
    for (n, v) in compose_expansion_parameters(vs) {
        if n != "system-version" || !v.contains('|') {
            continue;
        }
        let system = v.split('|').next().unwrap_or_default().to_string();
        if !requested.contains(&system) {
            params.push(json!({"name": "system-version", "valueCanonical": v}));
        }
    }
}
