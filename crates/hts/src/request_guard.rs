//! Content a request brings along that this server must not answer from.
//!
//! A modifier extension, or a resource's `implicitRules`, changes the meaning
//! of what it is on; FHIR requires a server that does not understand one to
//! refuse rather than to ignore it. HTS understands none (bar the rule the
//! FHIR cross-version converters add), so a request whose parameters, or
//! whose supplied resources (`tx-resource`, inline `valueSet` /
//! `codeSystem` / `conceptMap`) it would be answered from, carry one is
//! refused with a 400.

use serde_json::Value;

use crate::error::HtsError;

/// Added by the converters between FHIR releases when a code the other release
/// requires is missing; it changes nothing terminology operations read.
const KNOWN_IMPLICIT_RULES: &str =
    "https://hl7.org/fhir/implicit-rules/omitted-mandatory-interversion-code";

/// The first modifier extension in `v`: the path of the element carrying it and
/// the extension's url. Parameters' embedded resources are not entered.
fn find_modifier(v: &Value, path: &str) -> Option<(String, String)> {
    match v {
        Value::Object(o) => {
            if let Some(ext) = o
                .get("modifierExtension")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            {
                let url = ext.get("url").and_then(Value::as_str).unwrap_or("(no url)");
                return Some((path.to_owned(), url.to_owned()));
            }
            o.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "resource" | "contained" | "extension"))
                .find_map(|(k, child)| find_modifier(child, &format!("{path}.{k}")))
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, child)| find_modifier(child, &format!("{path}[{i}]"))),
        _ => None,
    }
}

/// Refuse `resource` when it carries content this server does not understand.
pub(crate) fn check_resource(resource: &Value) -> Result<(), HtsError> {
    let kind = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or("Resource");
    // tx.fhir.org's wording (FHIRsmith `*_IMPLICIT_RULES_UNKNOWN` /
    // `*_MODIFIER_EXTENSION_UNKNOWN`): "The value set <url|version> can't be
    // processed: …".
    let vurl = resource.get("url").and_then(Value::as_str).map(|url| {
        match resource.get("version").and_then(Value::as_str) {
            Some(v) => format!("{url}|{v}"),
            None => url.to_owned(),
        }
    });
    let subject = match kind {
        "Parameters" => "The request".to_owned(),
        _ => {
            let label = match kind {
                "ValueSet" => "value set",
                "CodeSystem" => "code system",
                "ConceptMap" => "concept map",
                other => other,
            };
            match &vurl {
                Some(u) => format!("The {label} {u}"),
                None => format!("The {label}"),
            }
        }
    };
    let tx_code = if kind == "ValueSet" {
        "vs-invalid"
    } else {
        "invalid-data"
    };
    if let Some(rules) = resource.get("implicitRules").and_then(Value::as_str)
        && rules != KNOWN_IMPLICIT_RULES
    {
        let what = if kind == "Parameters" {
            "the Parameters resource has"
        } else {
            "it has"
        };
        return Err(HtsError::coded(
            "business-rule",
            tx_code,
            format!(
                "{subject} can't be processed: {what} implicit rules that aren't understood ({rules})"
            ),
            Some(&format!("{kind}.implicitRules")),
        ));
    }
    if let Some((path, url)) = find_modifier(resource, kind) {
        let text = if kind == "Parameters" {
            // The parameter carrying it: `Parameters.parameter[i]…`.
            let top = path
                .strip_prefix("Parameters.parameter[")
                .and_then(|r| r.split(']').next())
                .and_then(|i| i.parse::<usize>().ok());
            let pname = top
                .and_then(|i| resource["parameter"].get(i))
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("?");
            format!(
                "{subject} can't be processed: the parameter '{pname}' at {path} has a \
                 modifier extension that isn't understood ({url})"
            )
        } else {
            format!(
                "{subject} can't be processed: {path} has a modifier extension that isn't \
                 understood ({url})"
            )
        };
        return Err(HtsError::coded("business-rule", tx_code, text, Some(&path)));
    }
    for contained in resource
        .get("contained")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        check_resource(contained)?;
    }
    Ok(())
}

/// Refuse a ValueSet that has only an expansion, when that expansion is known
/// to be a part of it (one page, or fewer codes than its total): answering
/// from it would call every other member a non-member.
fn check_stored_expansion(vs: &Value) -> Result<(), HtsError> {
    crate::stored_expansion::refuse_partial(vs)
}

/// Refuse a request answered from a supplied resource with such content.
pub(crate) fn check_supplied(params: &[Value]) -> Result<(), HtsError> {
    for p in params {
        if matches!(
            p.get("name").and_then(Value::as_str),
            Some("valueSet" | "codeSystem" | "conceptMap")
        ) && let Some(r) = p.get("resource")
        {
            check_resource(r)?;
            check_stored_expansion(r)?;
        }
    }
    for r in crate::tx_resources::used(params) {
        check_resource(r)?;
        check_stored_expansion(r)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modifier_extensions_and_implicit_rules_are_refused_where_they_are() {
        let ok = json!({"resourceType": "ValueSet", "url": "http://x/vs",
            "extension": [{"url": "http://x/e", "valueBoolean": true}],
            "implicitRules": KNOWN_IMPLICIT_RULES});
        assert!(check_resource(&ok).is_ok());

        let deep = json!({"resourceType": "ValueSet", "url": "http://x/vs",
            "compose": {"include": [{"system": "http://x/cs"},
                {"system": "http://x/cs", "modifierExtension": [{"url": "http://x/m"}]}]}});
        let HtsError::Coded(issue) = check_resource(&deep).unwrap_err() else {
            panic!("expected a coded issue");
        };
        assert_eq!(
            issue.expression.as_deref(),
            Some("ValueSet.compose.include[1]")
        );
        assert!(issue.text.contains("http://x/m"));

        let rules = json!({"resourceType": "CodeSystem", "implicitRules": "http://x/rules"});
        assert!(check_resource(&rules).is_err());
    }

    #[test]
    fn only_the_supplied_resources_a_request_uses_are_checked() {
        let bad = json!({"name": "tx-resource", "resource": {"resourceType": "CodeSystem",
            "url": "http://x/cs", "modifierExtension": [{"url": "http://x/m"}]}});
        let param = |sys: &str| json!({"name": "system", "valueUri": sys});
        assert!(check_supplied(&[param("http://x/cs"), bad.clone()]).is_err());
        assert!(check_supplied(&[param("http://x/other"), bad.clone()]).is_ok());
        let vs = json!({"name": "valueSet", "resource": {"resourceType": "ValueSet",
            "compose": {"include": [{"system": "http://x/cs"}]}}});
        assert!(check_supplied(&[vs, bad]).is_err());
    }
}
