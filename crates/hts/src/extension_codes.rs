//! Codes users define: reserved code spaces and extension-codes supplements.
//!
//! A code system may reserve code spaces for its users to define their own
//! codes in (`codesystem-reservedCodeSpace`: a regular expression a code
//! must match in full, and the `default-display` of a code in it that
//! nothing defines — 'User-assigned' if it does not say). A code in a
//! reserved code space is a valid code of the code system, whether or not
//! anything defines it. A CodeSystem supplement of type `extension-codes`
//! defines such codes, with displays: a global one (see
//! [`crate::supplements`]) as if the code system defined them, so that a
//! wrong display is an error; one that is referenced only gives a display
//! that is not the only correct one (a wrong display is a warning); with no
//! supplement the default display is a placeholder (another display is only
//! worth an information issue).
//!
//! ISO 3166 has its user-assigned codes (`AA`, `QM`–`QZ`, `XA`–`XZ`) in the
//! code system, with the placeholder display 'User-assigned': they behave
//! the same way.
//!
//! In a value set, a reserved code is a member of an include of the whole
//! code system (whose expansion is therefore not closed) and of an include
//! that lists it; a filter never selects one.

use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::traits::{SupplementInfo, TerminologyBackend};
use crate::types::{ValidateCodeResponse, ValidationIssue};

pub const EXT_RESERVED_CODE_SPACE: &str =
    "http://hl7.org/fhir/StructureDefinition/codesystem-reservedCodeSpace";
pub const ISO_3166: &str = "urn:iso:std:iso:3166";
pub const USER_ASSIGNED: &str = "User-assigned";

/// The default display of `code` when it is in one of `cs`'s reserved code
/// spaces; `None` when it is in none.
pub fn reserved_default_display(cs: &Value, code: &str) -> Option<String> {
    if code.is_empty() {
        return None;
    }
    // As FHIRsmith: a code system that does not say it is case sensitive
    // matches its code spaces in any case.
    let insensitive = cs.get("caseSensitive").and_then(Value::as_bool) != Some(true);
    for ext in cs.get("extension")?.as_array()? {
        if ext.get("url").and_then(Value::as_str) != Some(EXT_RESERVED_CODE_SPACE) {
            continue;
        }
        let parts = ext.get("extension").and_then(Value::as_array);
        let part = |n: &str| {
            parts
                .into_iter()
                .flatten()
                .find(|x| x.get("url").and_then(Value::as_str) == Some(n))
                .and_then(|x| {
                    x.get("valueString")
                        .or_else(|| x.get("valueCode"))
                        .and_then(Value::as_str)
                })
        };
        let Some(pattern) = part("reservedCodeSpace") else {
            continue;
        };
        // The expression may come from a request: bounded, and one that
        // does not compile reserves nothing.
        let Ok(re) = regex::RegexBuilder::new(&format!("^(?:{pattern})$"))
            .case_insensitive(insensitive)
            .size_limit(1 << 20)
            .build()
        else {
            continue;
        };
        if re.is_match(code) {
            return Some(
                part("default-display")
                    .filter(|d| !d.is_empty())
                    .unwrap_or(USER_ASSIGNED)
                    .to_owned(),
            );
        }
    }
    None
}

/// Whether `cs` reserves any code space.
pub fn has_reserved_code_spaces(cs: &Value) -> bool {
    cs.get("extension")
        .and_then(Value::as_array)
        .is_some_and(|a| {
            a.iter()
                .any(|e| e.get("url").and_then(Value::as_str) == Some(EXT_RESERVED_CODE_SPACE))
        })
}

/// Where the display of a code users define comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A global extension-codes supplement: as if the code system said it.
    Global,
    /// A referenced extension-codes supplement.
    Referenced,
    /// Nothing defines the code: the code space's default display.
    Placeholder,
}

/// A code users define, as the supplements in scope describe it.
#[derive(Debug, Clone)]
pub struct ExtCode {
    pub display: String,
    pub source: Source,
    /// The language of `display` (the supplement's, or the code system's
    /// for the default display).
    pub language: Option<String>,
    /// `url|version` of the supplement that gave the display.
    pub supplement: Option<String>,
    pub cs_version: Option<String>,
    pub cs_name: Option<String>,
}

/// The display an extension-codes supplement in scope gives `code` of
/// `system`: a global one first, then one of `stated`.
async fn supplement_display<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    cs_version: Option<&str>,
    code: &str,
    stated: &[SupplementInfo],
) -> Option<(String, Source, Option<String>, String)> {
    let mut candidates: Vec<(SupplementInfo, Source)> = Vec::new();
    for info in crate::supplements::for_system(backend, ctx, system)
        .await
        .unwrap_or_default()
    {
        if info.global
            && info.kind.as_deref() == Some("extension-codes")
            && crate::supplements::applies_to_version(&info, cs_version)
        {
            candidates.push((info, Source::Global));
        }
    }
    for info in stated {
        if info.target_url == system
            && info.kind.as_deref() == Some("extension-codes")
            && !candidates.iter().any(|(c, _)| c.url() == info.url())
        {
            candidates.push((info.clone(), Source::Referenced));
        }
    }
    for (info, source) in candidates {
        if let Some(display) = crate::supplements::supplement_concept_display(
            backend,
            ctx,
            &info.supplement_canonical,
            code,
        )
        .await
        {
            let language = crate::supplements::supplement_language(backend, ctx, info.url()).await;
            return Some((display, source, language, info.supplement_canonical.clone()));
        }
    }
    None
}

/// `code` of `system` as a code users define: one in a reserved code space
/// that the code system does not define itself (`defined_display` is
/// `None`), or an ISO 3166 user-assigned code (`defined_display` is its
/// placeholder). `None` for any other code.
pub async fn resolve<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    code: &str,
    defined_display: Option<&str>,
    stated: &[SupplementInfo],
) -> Option<ExtCode> {
    let cs = crate::supplements::stored_code_system(backend, ctx, system, version).await?;
    if cs.get("content").and_then(Value::as_str) == Some("supplement") {
        return None;
    }
    let default_display = match defined_display {
        None => reserved_default_display(&cs, code)?,
        Some(d) if system == ISO_3166 && d == USER_ASSIGNED => d.to_owned(),
        Some(_) => return None,
    };
    let cs_version = cs.get("version").and_then(Value::as_str).map(str::to_owned);
    let cs_language = cs
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| (system == ISO_3166).then(|| "en".to_owned()));
    let cs_name = cs.get("name").and_then(Value::as_str).map(str::to_owned);
    Some(
        match supplement_display(backend, ctx, system, cs_version.as_deref(), code, stated).await {
            Some((display, source, language, supplement)) => ExtCode {
                display,
                source,
                language,
                supplement: Some(supplement),
                cs_version,
                cs_name,
            },
            None => ExtCode {
                display: default_display,
                source: Source::Placeholder,
                language: cs_language,
                supplement: None,
                cs_version,
                cs_name,
            },
        },
    )
}

fn quoted_with_language(display: &str, language: Option<&str>) -> String {
    match language {
        Some(l) if !l.is_empty() => format!("'{display}' ({l})"),
        _ => format!("'{display}'"),
    }
}

/// The `$validate-code` outcome for a code users define, given the display
/// the request supplied (if any).
///
/// `also_valid` are other displays of the code in scope (what the
/// supplements say of it besides): valid, though not the one returned.
pub fn validate_response(
    ext: &ExtCode,
    system: &str,
    code: &str,
    expected_display: Option<&str>,
    lenient: bool,
    display_language: Option<&str>,
    also_valid: &[String],
) -> ValidateCodeResponse {
    let mut resp = ValidateCodeResponse {
        result: true,
        display: Some(ext.display.clone()),
        system: Some(system.to_owned()),
        cs_version: ext.cs_version.clone(),
        ..Default::default()
    };
    let Some(given) = expected_display.filter(|d| !d.is_empty()) else {
        return resp;
    };
    if given.eq_ignore_ascii_case(&ext.display)
        || also_valid.iter().any(|d| given.eq_ignore_ascii_case(d))
    {
        return resp;
    }
    let tail = display_language.filter(|l| !l.is_empty()).unwrap_or("--");
    let known = quoted_with_language(&ext.display, ext.language.as_deref());
    let (severity, text, message_id) = match ext.source {
        Source::Placeholder => (
            "information",
            format!(
                "The display name '{given}' is not a known display name for {system}#{code}. \
                 Known display is {known} (for the language(s) '{tail}'). Use a supplement to \
                 define displays for user assigned codes"
            ),
            "Display_Name_Not_Fixed_use_Supplement",
        ),
        Source::Global | Source::Referenced => (
            if ext.source == Source::Global && !lenient {
                "error"
            } else {
                "warning"
            },
            format!(
                "Wrong Display Name '{given}' for {system}#{code}. Valid display is {known} \
                 (for the language(s) '{tail}')"
            ),
            "Display_Name_for__should_be_one_of__instead_of",
        ),
    };
    resp.result = severity != "error";
    resp.message = Some(text.clone());
    resp.issues.push(ValidationIssue {
        severity: severity.into(),
        fhir_code: "invalid".into(),
        tx_code: "invalid-display".into(),
        text,
        expression: Some("Coding.display".into()),
        location: None,
        message_id: Some(message_id.into()),
    });
    resp
}

/// Whether `issues` say only that the code is unknown to its code system
/// (what a backend answers for a code users define).
pub fn only_unknown_code(resp: &ValidateCodeResponse) -> bool {
    !resp.result
        && !resp.issues.is_empty()
        && resp.issues.iter().all(|i| {
            i.severity != "error"
                || i.tx_code == "invalid-code"
                || i.message_id
                    .as_deref()
                    .is_some_and(|m| m.starts_with("Unknown_Code"))
        })
        && resp.issues.iter().any(|i| i.tx_code == "invalid-code")
}

/// The expansion members a value set's includes contribute as codes users
/// define: each code an include lists that its code system does not define
/// but reserves (`present` are the members the expansion already has).
pub async fn listed_members<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    vs: &Value,
    present: &[(String, String)],
    stated: &[SupplementInfo],
) -> Vec<(String, Option<String>, String, String)> {
    let mut out = Vec::new();
    let includes = vs
        .get("compose")
        .and_then(|c| c.get("include"))
        .and_then(Value::as_array);
    for inc in includes.into_iter().flatten() {
        let (Some(system), Some(concepts)) = (
            inc.get("system").and_then(Value::as_str),
            inc.get("concept").and_then(Value::as_array),
        ) else {
            continue;
        };
        if inc.get("filter").is_some() || inc.get("valueSet").is_some() {
            continue;
        }
        let version = inc.get("version").and_then(Value::as_str);
        let Some(cs) = crate::supplements::stored_code_system(backend, ctx, system, version).await
        else {
            continue;
        };
        if !has_reserved_code_spaces(&cs) {
            continue;
        }
        for c in concepts {
            let Some(code) = c.get("code").and_then(Value::as_str) else {
                continue;
            };
            if present.iter().any(|(s, k)| s == system && k == code)
                || out
                    .iter()
                    .any(|(s, _, k, _): &(String, Option<String>, String, String)| {
                        s == system && k == code
                    })
            {
                continue;
            }
            if reserved_default_display(&cs, code).is_none() {
                continue;
            }
            let Some(ext) = resolve(backend, ctx, system, version, code, None, stated).await else {
                continue;
            };
            let display = c
                .get("display")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or(ext.display);
            out.push((system.to_owned(), ext.cs_version, code.to_owned(), display));
        }
    }
    out.sort_by(|a, b| a.2.cmp(&b.2));
    out
}

/// Whether a value set includes the whole of a code system that reserves
/// code spaces: its expansion cannot list those codes, so it is not closed.
pub async fn includes_open_code_system<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    vs: &Value,
) -> bool {
    let includes = vs
        .get("compose")
        .and_then(|c| c.get("include"))
        .and_then(Value::as_array);
    for inc in includes.into_iter().flatten() {
        let Some(system) = inc.get("system").and_then(Value::as_str) else {
            continue;
        };
        if inc.get("concept").is_some()
            || inc
                .get("filter")
                .is_some_and(|f| f.as_array().is_some_and(|a| !a.is_empty()))
            || inc.get("valueSet").is_some()
        {
            continue;
        }
        let version = inc.get("version").and_then(Value::as_str);
        if crate::supplements::stored_code_system(backend, ctx, system, version)
            .await
            .is_some_and(|cs| has_reserved_code_spaces(&cs))
        {
            return true;
        }
    }
    false
}

/// The `valueset-unclosed` expansion extension.
pub fn unclosed_extension() -> Value {
    json!({"url": "http://hl7.org/fhir/StructureDefinition/valueset-unclosed", "valueBoolean": true})
}

/// What the supplements in scope for `system` (`stated`, and the global
/// ones) say `code` is called.
pub async fn supplement_displays<B: TerminologyBackend>(
    backend: &B,
    ctx: &TenantContext,
    system: &str,
    version: Option<&str>,
    code: &str,
    stated: &[SupplementInfo],
) -> Vec<String> {
    let mut urls: Vec<String> = stated
        .iter()
        .filter(|s| s.target_url == system)
        .map(|s| s.url().to_owned())
        .collect();
    for info in crate::supplements::for_system(backend, ctx, system)
        .await
        .unwrap_or_default()
    {
        if info.global
            && crate::supplements::applies_to_version(&info, version)
            && !urls.iter().any(|u| u == info.url())
        {
            urls.push(info.url().to_owned());
        }
    }
    crate::supplements::designations(backend, ctx, system, version, &urls, &[code.to_owned()])
        .await
        .ok()
        .and_then(|mut m| m.remove(code))
        .unwrap_or_default()
        .into_iter()
        .map(|d| d.value)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cs(case_sensitive: Option<bool>) -> Value {
        let mut cs = json!({
            "resourceType": "CodeSystem",
            "extension": [{
                "url": EXT_RESERVED_CODE_SPACE,
                "extension": [
                    {"url": "reservedCodeSpace", "valueString": "X[0-9]+"},
                    {"url": "default-display", "valueString": "Local code"}
                ]
            }, {
                "url": EXT_RESERVED_CODE_SPACE,
                "extension": [{"url": "reservedCodeSpace", "valueString": "Z.."}]
            }]
        });
        if let Some(b) = case_sensitive {
            cs["caseSensitive"] = json!(b);
        }
        cs
    }

    #[test]
    fn reserved_code_space_matches_whole_code() {
        let cs = cs(Some(true));
        assert_eq!(
            reserved_default_display(&cs, "X12").as_deref(),
            Some("Local code")
        );
        assert_eq!(
            reserved_default_display(&cs, "ZAB").as_deref(),
            Some(USER_ASSIGNED)
        );
        // Anchored: a prefix or suffix match is not in the space.
        assert_eq!(reserved_default_display(&cs, "X12a"), None);
        assert_eq!(reserved_default_display(&cs, "aX1"), None);
        // Case sensitive code system: case counts.
        assert_eq!(reserved_default_display(&cs, "x1"), None);
        assert_eq!(reserved_default_display(&cs, ""), None);
        assert!(has_reserved_code_spaces(&cs));
    }

    #[test]
    fn reserved_code_space_ignores_case_unless_case_sensitive() {
        assert_eq!(
            reserved_default_display(&cs(None), "x1").as_deref(),
            Some("Local code")
        );
        assert_eq!(
            reserved_default_display(&cs(Some(false)), "x1").as_deref(),
            Some("Local code")
        );
    }

    #[test]
    fn invalid_pattern_reserves_nothing() {
        let cs = json!({"extension": [{
            "url": EXT_RESERVED_CODE_SPACE,
            "extension": [{"url": "reservedCodeSpace", "valueString": "X(["}]
        }]});
        assert_eq!(reserved_default_display(&cs, "X("), None);
        assert!(!has_reserved_code_spaces(
            &json!({"resourceType": "CodeSystem"})
        ));
    }

    fn ext(source: Source) -> ExtCode {
        ExtCode {
            display: "Local One".into(),
            source,
            language: Some("en".into()),
            supplement: None,
            cs_version: Some("1.0.0".into()),
            cs_name: None,
        }
    }

    #[test]
    fn display_severity_follows_the_source() {
        let s = "http://example.org/cs";
        let ok = validate_response(
            &ext(Source::Global),
            s,
            "X1",
            Some("local one"),
            false,
            None,
            &[],
        );
        assert!(ok.result && ok.issues.is_empty());

        let global = validate_response(
            &ext(Source::Global),
            s,
            "X1",
            Some("Other"),
            false,
            None,
            &[],
        );
        assert!(!global.result);
        assert_eq!(global.issues[0].severity, "error");

        let lenient = validate_response(
            &ext(Source::Global),
            s,
            "X1",
            Some("Other"),
            true,
            None,
            &[],
        );
        assert!(lenient.result);
        assert_eq!(lenient.issues[0].severity, "warning");

        let referenced = validate_response(
            &ext(Source::Referenced),
            s,
            "X1",
            Some("Other"),
            false,
            None,
            &[],
        );
        assert!(referenced.result);
        assert_eq!(referenced.issues[0].severity, "warning");

        let placeholder = validate_response(
            &ext(Source::Placeholder),
            s,
            "X1",
            Some("Other"),
            false,
            None,
            &[],
        );
        assert!(placeholder.result);
        assert_eq!(placeholder.issues[0].severity, "information");
        assert_eq!(
            placeholder.issues[0].message_id.as_deref(),
            Some("Display_Name_Not_Fixed_use_Supplement")
        );

        // Another display a supplement in scope gives is valid.
        let also = validate_response(
            &ext(Source::Placeholder),
            s,
            "X1",
            Some("Weird"),
            false,
            None,
            &["Weird".to_owned()],
        );
        assert!(also.result && also.issues.is_empty());
    }
}
