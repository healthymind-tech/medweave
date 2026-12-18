//! The terminology resources a request supplies (`tx-resource`), and which of
//! them it is answered from.

use std::collections::BTreeSet;

use serde_json::Value;

/// The terminology resources supplied with a request.
pub(crate) fn supplied(params: &[Value]) -> Vec<&Value> {
    params
        .iter()
        .filter(|p| p.get("name").and_then(Value::as_str) == Some("tx-resource"))
        .filter_map(|p| p.get("resource"))
        .filter(|r| {
            matches!(
                r.get("resourceType").and_then(Value::as_str),
                Some("CodeSystem" | "ValueSet" | "ConceptMap")
            )
        })
        .collect()
}

pub(crate) fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// `url` of a canonical `url|version`.
pub(crate) fn bare(canonical: &str) -> &str {
    canonical.split('|').next().unwrap_or(canonical)
}

/// The canonicals a request names directly: code systems (`system`, Coding
/// systems, CodeSystem `url`, `useSupplement`) and value sets (`url`, the
/// compose of an inline `valueSet`). A code system version pin
/// (`system-version` …) names none: it says which version to use where the
/// code system is used, and a client sends its pins with every request (one
/// for SNOMED CT, stored from its release files, would otherwise keep the
/// request off its `tx-resource` overlay).
pub(crate) fn request_canonicals(params: &[Value], out: &mut BTreeSet<String>) {
    fn coding_systems(v: &Value, out: &mut BTreeSet<String>) {
        if let Some(s) = str_of(v, "system") {
            out.insert(bare(s).to_string());
        }
        for c in v
            .get("coding")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(s) = str_of(c, "system") {
                out.insert(bare(s).to_string());
            }
        }
    }
    for p in params {
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        if matches!(
            name,
            "tx-resource" | "system-version" | "force-system-version" | "check-system-version"
        ) {
            continue;
        }
        for key in ["valueUri", "valueCanonical", "valueString", "valueUrl"] {
            if let Some(s) = str_of(p, key) {
                if s.contains("://") || s.starts_with("urn:") {
                    out.insert(bare(s).to_string());
                    // An implicit SNOMED CT value set named by edition.
                    if crate::snomed::implicit::by_edition(s).is_some() {
                        out.insert(crate::snomed::SNOMED_URL.to_string());
                    }
                    // An implicit value set (`<system>?fhir_vs…`) uses its
                    // code system.
                    if let Some((system, _)) = s.split_once("?fhir_vs") {
                        out.insert(bare(system).to_string());
                    } else if let Some((system, _)) =
                        crate::implicit_vs::parse_implicit_vs_url(bare(s))
                    {
                        // LOINC's `http://loinc.org/vs/LP…`.
                        out.insert(system);
                    }
                }
            }
        }
        for key in ["valueCoding", "valueCodeableConcept"] {
            if let Some(v) = p.get(key) {
                coding_systems(v, out);
            }
        }
        if let Some(r) = p.get("resource") {
            compose_canonicals(r, out);
        }
        for part in p
            .get("part")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(v) = part.get("valueCoding") {
                coding_systems(v, out);
            }
        }
    }
}

/// The code systems and value sets a ValueSet's compose (and its contained
/// value sets) refers to; a CodeSystem supplement's base.
pub(crate) fn compose_canonicals(r: &Value, out: &mut BTreeSet<String>) {
    if let Some(s) = str_of(r, "supplements") {
        out.insert(bare(s).to_string());
    }
    for c in r
        .get("contained")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        compose_canonicals(c, out);
    }
    // A ConceptMap: its scopes, the code systems it maps between, and the
    // maps its `unmapped` rules defer to.
    if r.get("resourceType").and_then(Value::as_str) == Some("ConceptMap") {
        for key in [
            "sourceScopeUri",
            "sourceScopeCanonical",
            "targetScopeUri",
            "targetScopeCanonical",
            "sourceUri",
            "sourceCanonical",
            "targetUri",
            "targetCanonical",
        ] {
            if let Some(s) = str_of(r, key) {
                out.insert(bare(s).to_string());
            }
        }
        for g in r
            .get("group")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for key in ["source", "target"] {
                if let Some(s) = str_of(g, key) {
                    out.insert(bare(s).to_string());
                }
            }
            if let Some(u) = g.get("unmapped") {
                for key in ["otherMap", "url", "valueSet"] {
                    if let Some(s) = str_of(u, key) {
                        out.insert(bare(s).to_string());
                    }
                }
            }
        }
        return;
    }
    for ext in r
        .get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if str_of(ext, "url") == Some("http://hl7.org/fhir/StructureDefinition/valueset-supplement")
        {
            for key in ["valueCanonical", "valueUri"] {
                if let Some(s) = str_of(ext, key) {
                    out.insert(bare(s).to_string());
                }
            }
        }
    }
    let Some(compose) = r.get("compose") else {
        return;
    };
    for key in ["include", "exclude"] {
        for inc in compose
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(s) = str_of(inc, "system") {
                out.insert(bare(s).to_string());
            }
            for vs in inc
                .get("valueSet")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(s) = vs.as_str().filter(|s| !s.starts_with('#')) {
                    out.insert(bare(s).to_string());
                }
            }
        }
    }
}

/// The supplied resources the request is answered from: those it names, and
/// those they refer to in turn. Clients send everything they have at hand with
/// every request, so most of `tx-resource` is usually beside the point. When
/// the request names nothing at all (a `$translate` by code alone), all.
pub(crate) fn used(params: &[Value]) -> Vec<&Value> {
    let supplied = supplied(params);
    if supplied.is_empty() {
        return supplied;
    }
    let mut named: BTreeSet<String> = BTreeSet::new();
    request_canonicals(params, &mut named);
    if named.is_empty() {
        return supplied;
    }
    let mut is_used = vec![false; supplied.len()];
    loop {
        let mut grew = false;
        for (r, is_used) in supplied.iter().zip(is_used.iter_mut()) {
            if *is_used {
                continue;
            }
            let by_name = str_of(r, "url").is_some_and(|u| named.contains(u));
            // A map applies to the systems it maps between without being named.
            let by_system = r.get("resourceType").and_then(Value::as_str) == Some("ConceptMap")
                && {
                    let mut refs = BTreeSet::new();
                    compose_canonicals(r, &mut refs);
                    refs.iter().any(|c| named.contains(c))
                };
            if by_name || by_system {
                *is_used = true;
                grew = true;
                compose_canonicals(r, &mut named);
            }
        }
        if !grew {
            break;
        }
    }
    supplied
        .into_iter()
        .zip(is_used)
        .filter_map(|(r, used)| used.then_some(r))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_implicit_value_set_url_needs_its_code_system() {
        let mut out = BTreeSet::new();
        request_canonicals(
            &[
                json!({"name": "url", "valueUri": "http://loinc.org/vs/LP100039-9"}),
                json!({"name": "valueSet", "valueUri": "http://acme.org/cs?fhir_vs"}),
            ],
            &mut out,
        );
        assert!(out.contains("http://loinc.org"));
        assert!(out.contains("http://acme.org/cs"));
    }
}
