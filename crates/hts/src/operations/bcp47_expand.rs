//! `$expand` of a value set that includes language tags (`urn:ietf:bcp:47`,
//! see [`crate::bcp47`]), answered without stored content:
//!
//! * listed tags are the listed tags;
//! * filters fixing a language (its regions), a region (every language) or
//!   both (the scripts) enumerate the registry; any other filter cannot be
//!   expanded (`not-supported`), and a list too long for the expansion
//!   limit is `too-costly`;
//! * the whole code system is the common languages of the THO value set
//!   `http://terminology.hl7.org/ValueSet/Languages` (stored, or supplied as
//!   a `tx-resource`), with the registry display as a designation where
//!   that value set displays a code differently.
//!
//! A filtered or whole-system expansion is marked unclosed (a variant,
//! extension or private-use subtag can always be added), and the whole
//! system has no `total`. Includes of other code systems are expanded the
//! usual way and come first.
//!
//! A child module of `expand.rs`.

use bytes::Bytes;
use serde_json::{Value, json};

use crate::bcp47::{self, SYSTEM};
use crate::error::HtsError;
use crate::state::AppState;
use crate::traits::{TerminologyBackend, ValueSetOperations};

use super::super::validate_code::bcp47_validate::{
    handles_value_set, include_filters, include_has,
};

/// One expanded tag: code, display, and the registry display when the
/// value set displays it differently.
struct Item {
    code: String,
    display: Option<String>,
    registry_display: Option<String>,
}

impl Item {
    /// A tag displayed as `vs_display` says, else as the registry does.
    fn new(code: &str, vs_display: Option<&str>) -> Result<Item, HtsError> {
        let tag = bcp47::parse(code).map_err(|reason| {
            HtsError::coded(
                "code-invalid",
                "invalid-code",
                format!("Unknown code '{code}' in the CodeSystem '{SYSTEM}': {reason}"),
                None,
            )
        })?;
        let registry = bcp47::display(&tag);
        Ok(match vs_display.filter(|d| !d.is_empty()) {
            Some(d) => Item {
                code: code.to_string(),
                display: Some(d.to_string()),
                registry_display: registry.filter(|r| r != d),
            },
            None => Item {
                code: code.to_string(),
                display: registry,
                registry_display: None,
            },
        })
    }

    fn to_json(&self) -> Value {
        let mut c = json!({"system": SYSTEM, "code": self.code});
        if let Some(d) = &self.display {
            c["display"] = json!(d);
        }
        if let Some(r) = &self.registry_display {
            c["designation"] = json!([{
                "language": "en",
                "use": {"system": bcp47::DISPLAY_USE_SYSTEM, "code": bcp47::DISPLAY_USE_CODE},
                "value": r
            }]);
        }
        c
    }
}

/// The common languages value set: a `tx-resource`, else the stored one.
async fn languages_value_set<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Option<Value> {
    if let Some(vs) = super::super::params::collect_resource_params(params, "tx-resource")
        .into_iter()
        .find(|r| {
            r.get("resourceType").and_then(Value::as_str) == Some("ValueSet")
                && r.get("url").and_then(Value::as_str) == Some(bcp47::LANGUAGES_VS)
        })
    {
        return Some(vs);
    }
    ValueSetOperations::search(
        state.backend(),
        &helios_persistence::tenant::TenantContext::system(),
        crate::types::ResourceSearchQuery {
            url: Some(bcp47::LANGUAGES_VS.to_string()),
            count: Some(1),
            ..Default::default()
        },
    )
    .await
    .ok()
    .and_then(|mut v| v.pop())
}

fn compose_parts<'a>(vs: &'a Value, key: &str) -> Vec<&'a Value> {
    vs.get("compose")
        .and_then(|c| c.get(key))
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

fn is_ours(inc: &Value) -> bool {
    inc.get("system").and_then(Value::as_str) == Some(SYSTEM)
}

fn int_param(params: &[Value], name: &str) -> Option<u64> {
    params
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|p| {
            p.get("valueInteger")
                .and_then(Value::as_u64)
                .or_else(|| p.get("valueString").and_then(|v| v.as_str()?.parse().ok()))
        })
}

/// `$expand` of `vs` (the value set the request names) when it includes
/// language tags; `None` for any other value set.
pub(super) async fn expand<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: &Value,
) -> Result<Option<Bytes>, HtsError> {
    if !handles_value_set(vs) {
        return Ok(None);
    }
    let not_enumerable = || {
        HtsError::coded(
            "not-supported",
            "not-supported",
            bcp47::NOT_ENUMERABLE,
            None,
        )
    };
    let mut items: Vec<Item> = Vec::new();
    let mut unclosed = false;
    for inc in compose_parts(vs, "include")
        .into_iter()
        .filter(|i| is_ours(i))
    {
        let filters = include_filters(inc)?;
        if let Some(concepts) = inc.get("concept").and_then(Value::as_array) {
            for c in concepts {
                let code = c.get("code").and_then(Value::as_str).unwrap_or_default();
                let item = Item::new(code, c.get("display").and_then(Value::as_str))?;
                let tag = bcp47::parse(code).map_err(|_| not_enumerable())?;
                if filters.iter().all(|f| f.matches(&tag)) {
                    items.push(item);
                }
            }
        } else if !filters.is_empty() {
            unclosed = true;
            for code in bcp47::enumerate(&filters).map_err(|()| not_enumerable())? {
                items.push(Item::new(&code, None)?);
            }
        } else {
            unclosed = true;
            let languages = languages_value_set(state, params).await.ok_or_else(|| {
                HtsError::coded(
                    "not-supported",
                    "not-supported",
                    format!(
                        "The code system '{SYSTEM}' has a grammar, so it cannot be expanded \
                         without the value set {} it is based on, which is not available",
                        bcp47::LANGUAGES_VS
                    ),
                    None,
                )
            })?;
            for li in compose_parts(&languages, "include")
                .into_iter()
                .filter(|i| is_ours(i))
            {
                for c in li
                    .get("concept")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let code = c.get("code").and_then(Value::as_str).unwrap_or_default();
                    items.push(Item::new(code, c.get("display").and_then(Value::as_str))?);
                }
            }
        }
    }
    // Excludes, then one entry per code.
    let excludes: Vec<&Value> = compose_parts(vs, "exclude")
        .into_iter()
        .filter(|e| is_ours(e))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let mut kept = Vec::with_capacity(items.len());
    for item in items {
        let tag = bcp47::parse(&item.code).map_err(|_| not_enumerable())?;
        if !seen.insert(tag.canonical()) {
            continue;
        }
        let mut excluded = false;
        for exc in &excludes {
            excluded |= include_has(exc, &tag, &item.code)?.0;
        }
        if !excluded {
            kept.push(item);
        }
    }

    // The includes of other code systems, expanded as usual.
    let mut contains: Vec<Value> = Vec::new();
    let mut other_params: Vec<Value> = Vec::new();
    let others: Vec<Value> = compose_parts(vs, "include")
        .into_iter()
        .filter(|i| !is_ours(i))
        .cloned()
        .collect();
    if !others.is_empty() {
        let mut sub = vs.clone();
        sub["compose"]["include"] = Value::Array(others);
        if let Some(exc) = sub["compose"]
            .get_mut("exclude")
            .and_then(Value::as_array_mut)
        {
            exc.retain(|e| !is_ours(e));
        }
        if let Some(o) = sub.as_object_mut() {
            o.remove("expansion");
        }
        let mut sub_params: Vec<Value> = params
            .iter()
            .filter(|p| {
                !matches!(
                    p.get("name").and_then(Value::as_str),
                    Some("url" | "valueSet" | "valueSetVersion" | "count" | "offset")
                )
            })
            .cloned()
            .collect();
        sub_params.push(json!({"name": "valueSet", "resource": sub}));
        let bytes = Box::pin(super::process_expand_cached(state, sub_params)).await?;
        let expanded: Value =
            serde_json::from_slice(&bytes).map_err(|e| HtsError::Internal(e.to_string()))?;
        let exp = &expanded["expansion"];
        contains.extend(exp["contains"].as_array().cloned().unwrap_or_default());
        other_params.extend(
            exp["parameter"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| !matches!(p["name"].as_str(), Some("count" | "offset")))
                .cloned(),
        );
        if exp.get("extension").is_some_and(|e| {
            e.as_array()
                .into_iter()
                .flatten()
                .any(|x| x["url"] == "http://hl7.org/fhir/StructureDefinition/valueset-unclosed")
        }) {
            unclosed = true;
        }
    }
    contains.extend(kept.iter().map(Item::to_json));

    let count = int_param(params, "count");
    let offset = int_param(params, "offset");
    let limit =
        int_param(params, "__max_expansion_size__").unwrap_or(u64::from(state.max_expansion_size));
    if count.is_none() && contains.len() as u64 > limit {
        return Err(HtsError::TooCostly(format!(
            "The value set '{}' has {} codes, more than the limit of {limit}",
            vs.get("url").and_then(Value::as_str).unwrap_or_default(),
            contains.len()
        )));
    }
    let total = contains.len();
    let start = offset.unwrap_or(0) as usize;
    let page: Vec<Value> = contains
        .into_iter()
        .skip(start)
        .take(count.map_or(usize::MAX, |c| c as usize))
        .collect();
    let mut parameter = Vec::new();
    if let Some(c) = count {
        parameter.push(json!({"name": "count", "valueInteger": c}));
    }
    if let Some(o) = offset {
        parameter.push(json!({"name": "offset", "valueInteger": o}));
    }
    parameter.extend(other_params);
    parameter.push(json!({"name": "used-codesystem", "valueUri": SYSTEM}));
    let mut expansion = json!({
        "identifier": format!("urn:uuid:{}", uuid::Uuid::new_v4()),
        "timestamp": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "parameter": parameter,
        "contains": page,
    });
    // The whole code system has no total: the grammar is unbounded.
    let whole_system = compose_parts(vs, "include")
        .into_iter()
        .any(|i| is_ours(i) && i.get("concept").is_none() && i.get("filter").is_none());
    if !whole_system {
        expansion["total"] = json!(total);
    }
    if offset.is_some() || count.is_some() {
        expansion["offset"] = json!(start);
    }
    if unclosed {
        expansion["extension"] = json!([
            {"url": "http://hl7.org/fhir/StructureDefinition/valueset-unclosed", "valueBoolean": true},
            {"url": "http://hl7.org/fhir/StructureDefinition/valueset-unclosed-reason",
             "valueString": bcp47::UNCLOSED_REASON}
        ]);
    }
    let mut out = json!({"resourceType": "ValueSet"});
    for key in ["url", "version", "name", "status"] {
        if let Some(v) = vs.get(key) {
            out[key] = v.clone();
        }
    }
    out["expansion"] = expansion;
    Ok(Some(Bytes::from(
        serde_json::to_vec(&out).map_err(|e| HtsError::Internal(e.to_string()))?,
    )))
}
