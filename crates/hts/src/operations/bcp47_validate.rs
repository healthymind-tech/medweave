//! `$validate-code` of language tags (`urn:ietf:bcp:47`, see
//! [`crate::bcp47`]): `CodeSystem/$validate-code`, and `ValueSet/$validate-code`
//! against a value set whose includes of the code system list tags or
//! filter on their components. Answered without stored content, the same
//! on every backend.
//!
//! A child module of `validate_code.rs`, so it renders responses with the
//! same helpers as every other `$validate-code` answer.

use serde_json::Value;

use crate::bcp47::{self, Filter, SYSTEM, Tag};
use crate::error::HtsError;
use crate::state::AppState;
use crate::traits::TerminologyBackend;
use crate::types::{ValidateCodeResponse, ValidationIssue};

use super::{RequestPath, build_validate_response, extract_coding_full, find_str_param};

/// The tag a request validates: `(code, display, path)`, when its system
/// is `urn:ietf:bcp:47`. `system_names` are the parameters that may name the
/// system of a bare `code`.
fn requested_tag(
    params: &[Value],
    system_names: &[&str],
) -> Option<(String, Option<String>, RequestPath)> {
    if let Some(code) = find_str_param(params, "code") {
        let system = system_names.iter().find_map(|n| find_str_param(params, n));
        if system.as_deref() != Some(SYSTEM) {
            return None;
        }
        return Some((
            code,
            find_str_param(params, "display"),
            RequestPath::BareCode,
        ));
    }
    match extract_coding_full(params, "coding") {
        Some((system, code, display, _)) if system == SYSTEM => {
            Some((code, display, RequestPath::Coding))
        }
        _ => None,
    }
}

fn issue(
    severity: &str,
    fhir_code: &str,
    tx_code: &str,
    text: String,
    expression: &str,
    message_id: Option<&str>,
) -> ValidationIssue {
    ValidationIssue {
        severity: severity.into(),
        fhir_code: fhir_code.into(),
        tx_code: tx_code.into(),
        text,
        expression: Some(expression.into()),
        location: None,
        message_id: message_id.map(str::to_string),
    }
}

/// The code-system verdict on a tag: the parsed tag (if valid), its
/// display, its canonical form when the case differs, and the issues.
struct Judged {
    tag: Option<Tag>,
    display: Option<String>,
    normalized: Option<String>,
    issues: Vec<ValidationIssue>,
}

/// `also_valid`: displays a value set gives the tag (its concept display and
/// designations), valid as well as the registry's.
fn judge(code: &str, display: Option<&str>, also_valid: &[String]) -> Judged {
    let tag = match bcp47::parse(code) {
        Ok(tag) => tag,
        Err(reason) => {
            return Judged {
                tag: None,
                display: None,
                normalized: None,
                issues: vec![
                    issue(
                        "error",
                        "code-invalid",
                        "invalid-code",
                        format!("Unknown code '{code}' in the CodeSystem '{SYSTEM}'"),
                        "Coding.code",
                        Some("Unknown_Code_in"),
                    ),
                    issue(
                        "information",
                        "code-invalid",
                        "invalid-code",
                        reason,
                        "Coding.code",
                        None,
                    ),
                ],
            };
        }
    };
    let mut issues = Vec::new();
    let canonical = tag.canonical();
    let normalized = (canonical != code).then(|| {
        issues.push(issue(
            "information",
            "business-rule",
            "code-rule",
            format!(
                "The code '{code}' differs from the correct code '{canonical}' by case. Although the code system '{SYSTEM}' is case insensitive, implementers are strongly encouraged to use the correct case anyway"
            ),
            "Coding.code",
            Some("CODE_CASE_DIFFERENCE"),
        ));
        canonical.clone()
    });
    let mut valid_displays = bcp47::displays(&tag);
    for d in also_valid {
        if !valid_displays.contains(d) {
            valid_displays.push(d.clone());
        }
    }
    if let Some(given) = display.filter(|d| !d.trim().is_empty()) {
        let given_norm = given.trim();
        if !valid_displays.is_empty()
            && !valid_displays
                .iter()
                .any(|d| d.eq_ignore_ascii_case(given_norm))
        {
            let quoted: Vec<String> = valid_displays.iter().map(|d| format!("'{d}'")).collect();
            let valid = match quoted.split_last() {
                Some((only, [])) => format!("Valid display is {only}"),
                Some((last, rest)) => format!(
                    "Valid display is one of {} choices: {} or {last}",
                    quoted.len(),
                    rest.join(", ")
                ),
                None => String::new(),
            };
            issues.push(issue(
                "error",
                "invalid",
                "invalid-display",
                format!(
                    "Wrong Display Name '{given}' for {SYSTEM}#{code}. {valid} (for the language(s) '--')"
                ),
                "Coding.display",
                Some("Display_Name_for__should_be_one_of__instead_of"),
            ));
        }
    }
    Judged {
        display: bcp47::display(&tag),
        tag: Some(tag),
        normalized,
        issues,
    }
}

fn respond(code: &str, judged: Judged, result: bool, path: RequestPath) -> Value {
    build_validate_response(
        ValidateCodeResponse {
            result,
            message: None,
            display: judged.display,
            system: None,
            cs_version: None,
            inactive: None,
            issues: judged.issues,
            caused_by_unknown_system: None,
            concept_status: None,
            normalized_code: judged.normalized,
        },
        Some(code),
        Some(SYSTEM),
        None,
        None,
        None,
        path,
    )
}

/// `CodeSystem/$validate-code` of a language tag; `None` for any other
/// system.
pub(super) fn cs_validate(params: &[Value]) -> Option<Value> {
    let (code, display, path) = requested_tag(params, &["url", "system"])?;
    let judged = judge(&code, display.as_deref(), &[]);
    let result = !judged.issues.iter().any(|i| i.severity == "error");
    Some(respond(&code, judged, result, path))
}

/// The includes (or excludes) of a value set over the code system.
fn parts<'a>(vs: &'a Value, key: &str) -> Vec<&'a Value> {
    vs.get("compose")
        .and_then(|c| c.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|inc| inc.get("system").and_then(Value::as_str) == Some(SYSTEM))
        .collect()
}

/// Whether HTS answers for `vs` here: it includes the code system, and
/// nothing in its compose imports another value set (whose members this
/// cannot see).
pub(crate) fn handles_value_set(vs: &Value) -> bool {
    let compose = vs.get("compose");
    let imports = ["include", "exclude"].iter().any(|k| {
        compose
            .and_then(|c| c.get(*k))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|inc| {
                inc.get("valueSet")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
            })
    });
    !imports && !parts(vs, "include").is_empty()
}

/// The filters of an include, read.
pub(crate) fn include_filters(inc: &Value) -> Result<Vec<Filter>, HtsError> {
    inc.get("filter")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default();
            Filter::parse(s("property"), s("op"), s("value"))
                .map_err(|(code, tx, text)| HtsError::coded(code, tx, text, None))
        })
        .collect()
}

/// The displays and designations the includes of `vs` give the tag `code`.
fn listed_displays(vs: &Value, code: &str) -> Vec<String> {
    let canonical = bcp47::parse(code).map(|t| t.canonical()).ok();
    let mut out = Vec::new();
    for inc in parts(vs, "include") {
        for c in inc
            .get("concept")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let listed = c.get("code").and_then(Value::as_str).unwrap_or_default();
            let same = match (&canonical, bcp47::parse(listed)) {
                (Some(want), Ok(t)) => t.canonical() == *want,
                _ => listed.eq_ignore_ascii_case(code),
            };
            if !same {
                continue;
            }
            out.extend(c.get("display").and_then(Value::as_str).map(str::to_string));
            out.extend(
                c.get("designation")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|d| d.get("value").and_then(Value::as_str).map(str::to_string)),
            );
        }
    }
    out
}

/// Whether one include (or exclude) has `tag`; when only its filters keep
/// it out, why.
pub(crate) fn include_has(
    inc: &Value,
    tag: &Tag,
    code: &str,
) -> Result<(bool, Vec<String>), HtsError> {
    let canonical = tag.canonical();
    if let Some(concepts) = inc.get("concept").and_then(Value::as_array) {
        let listed = concepts.iter().any(|c| {
            c.get("code").and_then(Value::as_str).is_some_and(|listed| {
                bcp47::parse(listed).map_or_else(
                    |_| listed.eq_ignore_ascii_case(code),
                    |t| t.canonical() == canonical,
                )
            })
        });
        if !listed {
            return Ok((false, vec![]));
        }
    }
    let failed = bcp47::failed_filters(&include_filters(inc)?, tag, code);
    Ok((failed.is_empty(), failed))
}

/// `ValueSet/$validate-code` of a language tag against a value set over
/// the code system (see [`handles_value_set`]); `None` otherwise.
pub(super) async fn vs_validate<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Option<Result<Value, HtsError>> {
    let (code, display, path, vs) = match requested_tag(params, &["system"]) {
        Some((code, display, path)) => {
            let vs = super::requested_value_set(state, params).await?;
            (code, display, path, vs)
        }
        // `inferSystem`: a bare code against a value set of language tags
        // only is a language tag.
        None => {
            let code = find_str_param(params, "code")?;
            let infer = params.iter().any(|p| {
                p["name"] == "inferSystem"
                    && (p["valueBoolean"] == true || p["valueString"] == "true")
            });
            if !infer || find_str_param(params, "system").is_some() {
                return None;
            }
            let vs = super::requested_value_set(state, params).await?;
            let includes = vs["compose"]["include"].as_array()?;
            if includes.is_empty()
                || !includes
                    .iter()
                    .all(|i| i["system"].as_str() == Some(SYSTEM))
            {
                return None;
            }
            (
                code,
                find_str_param(params, "display"),
                RequestPath::BareCode,
                vs,
            )
        }
    };
    if !handles_value_set(&vs) {
        return None;
    }
    let url = vs.get("url").and_then(Value::as_str).unwrap_or_default();
    let label = match vs.get("version").and_then(Value::as_str) {
        Some(v) => format!("{url}|{v}"),
        None => url.to_string(),
    };
    let mut judged = judge(&code, display.as_deref(), &listed_displays(&vs, &code));
    let mut reasons: Vec<String> = Vec::new();
    let mut in_vs = false;
    if let Some(tag) = judged.tag.clone() {
        for inc in parts(&vs, "include") {
            match include_has(inc, &tag, &code) {
                Err(e) => return Some(Err(e)),
                Ok((true, _)) => in_vs = true,
                Ok((false, why)) => reasons.extend(why),
            }
        }
        if in_vs {
            for exc in parts(&vs, "exclude") {
                match include_has(exc, &tag, &code) {
                    Err(e) => return Some(Err(e)),
                    Ok((true, _)) => in_vs = false,
                    Ok((false, _)) => {}
                }
            }
        }
    }
    let mut message = None;
    if !in_vs {
        let not_in =
            format!("The provided code '{SYSTEM}#{code}' is not in the value set '{label}'");
        judged.issues.insert(
            0,
            issue(
                "error",
                "code-invalid",
                "not-in-vs",
                not_in.clone(),
                "Coding.code",
                Some("None_of_the_provided_codes_are_in_the_value_set_one"),
            ),
        );
        if !reasons.is_empty() {
            // As tx.fhir.org: the message says which rule failed.
            reasons.push(not_in);
            message = Some(reasons.join("; "));
        }
    }
    let result = in_vs && !judged.issues.iter().any(|i| i.severity == "error");
    let mut value = respond(&code, judged, result, path);
    if let (Some(m), Some(ps)) = (message, value["parameter"].as_array_mut()) {
        for p in ps.iter_mut().filter(|p| p["name"] == "message") {
            p["valueString"] = Value::String(m.clone());
        }
    }
    Some(Ok(value))
}
