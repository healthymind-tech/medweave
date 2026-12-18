//! Supplements sent with a request (`tx-resource`) for a code system that is
//! answered from the main store.
//!
//! A request whose `tx-resource`s depend on a terminology imported from its
//! distribution files (LOINC, SNOMED CT, …) cannot be answered from a
//! request-scoped overlay (see [`crate::tx_overlay`]): it is answered from
//! the main store, which does not hold the supplements the request carries.
//! These helpers read those supplements from the request itself, so
//! `$lookup` and `$expand` can still apply them:
//!
//! * a supplement named by `useSupplement` that the store does not hold
//!   ([`target`]);
//! * a supplement marked global
//!   (`codesystem-supplement-global`, e.g. a language pack) for the code
//!   system in question, applied as a stored supplement would be
//!   ([`globals_for`]);
//! * their designations and property values ([`designations`],
//!   [`property_values`]) and their property definitions ([`resource`]).
//!
//! Nothing here is consulted when the request is answered from an overlay:
//! the overlay store holds the supplied supplements itself.

use std::collections::HashMap;

use serde_json::Value;

use crate::traits::{ConceptDesignation, SupplementInfo};
use crate::tx_resources::{bare, str_of};
use crate::types::PropertyValue;

const GLOBAL_EXT: &str = "http://hl7.org/fhir/StructureDefinition/codesystem-supplement-global";

/// The supplements the request carries.
fn supplied(params: &[Value]) -> impl Iterator<Item = &Value> {
    crate::tx_resources::supplied(params)
        .into_iter()
        .filter(|r| {
            r.get("resourceType").and_then(Value::as_str) == Some("CodeSystem")
                && str_of(r, "content") == Some("supplement")
                && str_of(r, "supplements").is_some()
        })
}

fn info(r: &Value) -> Option<SupplementInfo> {
    let url = str_of(r, "url")?;
    Some(
        SupplementInfo {
            target_url: bare(str_of(r, "supplements")?).to_string(),
            supplement_canonical: match str_of(r, "version") {
                Some(v) => format!("{url}|{v}"),
                None => url.to_string(),
            },
            target_version: None,
            kind: None,
            global: false,
            case_sensitive: None,
        }
        .with_meta(
            str_of(r, "supplements"),
            r.get("extension").map(|e| e.to_string()).as_deref(),
            r.get("caseSensitive").and_then(Value::as_bool),
        ),
    )
}

fn is_global(r: &Value) -> bool {
    r.get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|e| {
            e.get("url").and_then(Value::as_str) == Some(GLOBAL_EXT)
                && e.get("valueBoolean").and_then(Value::as_bool) == Some(true)
        })
}

/// The supplied supplement `url` (bare) names.
pub(crate) fn resource<'a>(params: &'a [Value], url: &str) -> Option<&'a Value> {
    let url = bare(url);
    supplied(params).find(|r| str_of(r, "url") == Some(url))
}

/// The supplied supplement `url` names, as `supplement_target` gives a
/// stored one.
pub(crate) fn target(params: &[Value], url: &str) -> Option<SupplementInfo> {
    resource(params, url).and_then(info)
}

/// The supplied global supplements of `system`.
pub(crate) fn globals_for(params: &[Value], system: &str) -> Vec<SupplementInfo> {
    let system = bare(system);
    supplied(params)
        .filter(|r| is_global(r))
        .filter_map(info)
        .filter(|i| i.target_url == system)
        .collect()
}

/// Every concept of a supplement, nested ones included.
fn concepts(r: &Value) -> Vec<&Value> {
    fn walk<'a>(list: Option<&'a Vec<Value>>, out: &mut Vec<&'a Value>) {
        for c in list.into_iter().flatten() {
            out.push(c);
            walk(c.get("concept").and_then(Value::as_array), out);
        }
    }
    let mut out = Vec::new();
    walk(r.get("concept").and_then(Value::as_array), &mut out);
    out
}

/// The designations the supplied supplements `urls` give `codes`, tagged
/// with their source as a stored supplement's are.
pub(crate) fn designations(
    params: &[Value],
    urls: &[String],
    codes: &[String],
) -> HashMap<String, Vec<ConceptDesignation>> {
    let mut out: HashMap<String, Vec<ConceptDesignation>> = HashMap::new();
    for url in urls {
        let Some(r) = resource(params, url) else {
            continue;
        };
        let source = info(r).map(|i| i.supplement_canonical);
        for c in concepts(r) {
            let Some(code) = str_of(c, "code").filter(|k| codes.iter().any(|x| x == k)) else {
                continue;
            };
            for d in c
                .get("designation")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(value) = str_of(d, "value") else {
                    continue;
                };
                let use_ = d.get("use");
                out.entry(code.to_string())
                    .or_default()
                    .push(ConceptDesignation {
                        language: str_of(d, "language").map(str::to_string),
                        use_system: use_.and_then(|u| str_of(u, "system")).map(str::to_string),
                        use_code: use_.and_then(|u| str_of(u, "code")).map(str::to_string),
                        value: value.to_string(),
                        source: source.clone(),
                    });
            }
        }
    }
    out
}

/// A property value of a supplement concept as (type, serialised value):
/// the FHIR type of `value[x]` in lower case, as the stored rows carry it.
fn property_value(p: &Value) -> Option<(String, String)> {
    let obj = p.as_object()?;
    obj.iter().find_map(|(k, v)| {
        let ty = k.strip_prefix("value")?;
        let value = match v {
            Value::String(s) => s.clone(),
            Value::Bool(_) | Value::Number(_) => v.to_string(),
            Value::Object(_) => v.to_string(),
            _ => return None,
        };
        let ty = match ty {
            "Coding" => "Coding".to_string(),
            other => other.to_ascii_lowercase(),
        };
        Some((ty, value))
    })
}

/// The property values the supplied supplements `urls` give `codes`,
/// limited to `properties` (all of them when empty).
pub(crate) fn property_values(
    params: &[Value],
    urls: &[String],
    codes: &[String],
    properties: &[String],
) -> HashMap<String, Vec<PropertyValue>> {
    let mut out: HashMap<String, Vec<PropertyValue>> = HashMap::new();
    for url in urls {
        let Some(r) = resource(params, url) else {
            continue;
        };
        for c in concepts(r) {
            let Some(code) = str_of(c, "code").filter(|k| codes.iter().any(|x| x == k)) else {
                continue;
            };
            for p in c
                .get("property")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(name) = str_of(p, "code") else {
                    continue;
                };
                if !properties.is_empty() && !properties.iter().any(|x| x == name) {
                    continue;
                }
                if let Some((value_type, value)) = property_value(p) {
                    out.entry(code.to_string())
                        .or_default()
                        .push(PropertyValue {
                            code: name.to_string(),
                            value_type,
                            value,
                            description: None,
                        });
                }
            }
        }
    }
    out
}

/// Add to an expansion's codes the values the supplied supplements `urls`
/// give them for `properties`, typed as their `value[x]` is.
pub(crate) fn apply_properties(
    params: &[Value],
    urls: &[String],
    properties: &[String],
    contains: &mut [crate::types::ExpansionContains],
) {
    if urls.is_empty() || properties.is_empty() {
        return;
    }
    fn codes_of(contains: &[crate::types::ExpansionContains], out: &mut Vec<String>) {
        for c in contains {
            out.push(c.code.clone());
            codes_of(&c.contains, out);
        }
    }
    fn apply(
        contains: &mut [crate::types::ExpansionContains],
        values: &HashMap<String, Vec<PropertyValue>>,
    ) {
        for c in contains.iter_mut() {
            for p in values.get(&c.code).into_iter().flatten() {
                c.properties.push(crate::types::ExpansionContainsProperty {
                    code: p.code.clone(),
                    value_type: match p.value_type.as_str() {
                        // the whole Coding, as JSON (expand's `CODING_JSON`)
                        "Coding" => "CodingJson".to_string(),
                        "code" => "Code".to_string(),
                        "boolean" => "Boolean".to_string(),
                        "integer" => "Integer".to_string(),
                        "decimal" => "Decimal".to_string(),
                        "datetime" => "DateTime".to_string(),
                        _ => "string".to_string(),
                    },
                    value: p.value.clone(),
                });
            }
            apply(&mut c.contains, values);
        }
    }
    let mut codes = Vec::new();
    codes_of(contains, &mut codes);
    let values = property_values(params, urls, &codes, properties);
    apply(contains, &values);
}

/// The `uri` of each property a supplied supplement defines, unless one is
/// already known for the code.
pub(crate) fn property_uris(supplement: &Value, out: &mut HashMap<String, String>) {
    for p in supplement
        .get("property")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(code), Some(uri)) = (str_of(p, "code"), str_of(p, "uri")) {
            out.entry(code.to_string())
                .or_insert_with(|| uri.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params() -> Vec<Value> {
        vec![
            json!({"name": "tx-resource", "resource": {
                "resourceType": "CodeSystem",
                "url": "http://example.org/supp",
                "version": "1.0.0",
                "content": "supplement",
                "supplements": "http://loinc.org",
                "property": [{"code": "localNote", "type": "string"}],
                "concept": [{
                    "code": "2160-0",
                    "designation": [{"language": "de", "value": "Kreatinin"}],
                    "property": [
                        {"code": "localNote", "valueString": "a note"},
                        {"code": "localCategory", "valueCode": "renal"}
                    ]
                }]
            }}),
            json!({"name": "tx-resource", "resource": {
                "resourceType": "CodeSystem",
                "url": "http://example.org/lang-pack",
                "version": "2",
                "content": "supplement",
                "supplements": "http://loinc.org|2.83",
                "extension": [{"url": GLOBAL_EXT, "valueBoolean": true}],
                "concept": []
            }}),
        ]
    }

    #[test]
    fn resolves_named_and_global_supplements() {
        let p = params();
        let named = target(&p, "http://example.org/supp|1.0.0").unwrap();
        assert_eq!(named.target_url, "http://loinc.org");
        assert_eq!(named.supplement_canonical, "http://example.org/supp|1.0.0");
        assert!(target(&p, "http://example.org/other").is_none());
        let globals = globals_for(&p, "http://loinc.org");
        assert_eq!(globals.len(), 1);
        assert_eq!(
            globals[0].supplement_canonical,
            "http://example.org/lang-pack|2"
        );
        assert!(globals_for(&p, "http://snomed.info/sct").is_empty());
    }

    #[test]
    fn reads_designations_and_properties() {
        let p = params();
        let urls = vec!["http://example.org/supp".to_string()];
        let codes = vec!["2160-0".to_string()];
        let d = designations(&p, &urls, &codes);
        assert_eq!(d["2160-0"][0].value, "Kreatinin");
        assert_eq!(
            d["2160-0"][0].source.as_deref(),
            Some("http://example.org/supp|1.0.0")
        );
        let all = property_values(&p, &urls, &codes, &[]);
        assert_eq!(all["2160-0"].len(), 2);
        let one = property_values(&p, &urls, &codes, &["localCategory".to_string()]);
        assert_eq!(one["2160-0"].len(), 1);
        assert_eq!(one["2160-0"][0].value_type, "code");
        assert_eq!(one["2160-0"][0].value, "renal");
    }
}
