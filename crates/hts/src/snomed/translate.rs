//! `$translate` with the concept maps an edition implies by its content:
//!
//! * `<edition>?fhir_cm=<module>`: the alternate identifiers of a module
//!   (the LOINC Extension's LOINC codes, module 11010000107), both ways;
//! * `<edition>?fhir_cm=edition/<module>`: to an edition the source edition
//!   depends on (here the International Edition), from the concept
//!   definitions.
//!
//! A request these maps do not answer falls through to the stored maps.

use serde_json::{Value, json};

use super::extras::Extras;
use super::lookup::{normal_form_concepts, render_normal_form};
use super::model::SnomedModel;
use super::{SNOMED_URL, editions};
use crate::error::HtsError;
use crate::operations::params::find_str_param;
use crate::state::AppState;
use crate::traits::TerminologyBackend;

/// The LOINC Extension module, whose concepts carry LOINC codes.
const LOINC_MODULE: &str = "11010000107";
const LOINC_URL: &str = "http://loinc.org";
const INTERNATIONAL: &str = "900000000000207008";
/// The International Edition's modules (core, model component).
const INTERNATIONAL_MODULES: [u64; 2] = [900000000000207008, 900000000000012004];
const ROOT: u64 = 138875005;
/// Historical associations an inactive concept translates through, with
/// the relationship each implies: SAME AS, REPLACED BY, POSSIBLY
/// EQUIVALENT TO, ALTERNATIVE.
const ASSOCIATIONS: [(u64, &str); 4] = [
    (900000000000527005, "equivalent"),
    (900000000000526001, "equivalent"),
    (900000000000523009, "related-to"),
    (900000000000530003, "related-to"),
];

/// The source coding of a request: system, version, code.
struct Source {
    system: String,
    version: Option<String>,
    code: String,
}

fn source(params: &[Value]) -> Option<Source> {
    for name in ["sourceCoding", "coding"] {
        if let Some(c) = params
            .iter()
            .find(|p| p["name"] == name)
            .and_then(|p| p.get("valueCoding"))
        {
            return Some(Source {
                system: c["system"].as_str()?.to_string(),
                version: c["version"].as_str().map(str::to_string),
                code: c["code"].as_str()?.to_string(),
            });
        }
    }
    let code = find_str_param(params, "sourceCode").or_else(|| find_str_param(params, "code"))?;
    let system =
        find_str_param(params, "sourceSystem").or_else(|| find_str_param(params, "system"))?;
    let (system, version) = match system.split_once('|') {
        Some((s, v)) => (s.to_string(), Some(v.to_string())),
        None => (system, find_str_param(params, "version")),
    };
    Some(Source {
        system,
        version,
        code,
    })
}

/// One translation.
struct Hit {
    system: &'static str,
    version: Option<String>,
    code: String,
    display: Option<String>,
    relationship: &'static str,
}

enum Outcome {
    Hits(Vec<Hit>),
    Message(String),
}

/// The answer of an implied map, or `None` when the request names none.
pub async fn implicit<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Result<Option<Value>, HtsError> {
    let Some(src) = source(params) else {
        return Ok(None);
    };
    if find_str_param(params, "targetCode").is_some()
        || find_str_param(params, "reverse").as_deref() == Some("true")
    {
        return Ok(None);
    }
    let url = find_str_param(params, "url");
    let target =
        find_str_param(params, "targetSystem").or_else(|| find_str_param(params, "targetsystem"));
    let (target_system, target_version) = match target.as_deref().map(|t| t.split_once('|')) {
        Some(Some((s, v))) => (Some(s.to_string()), Some(v.to_string())),
        Some(None) => (target.clone(), None),
        None => (None, None),
    };
    // The map named by url: `<edition>?fhir_cm=<id>`.
    let named = url.as_deref().and_then(|u| {
        let (base, id) = u.split_once("?fhir_cm=")?;
        (base.starts_with("http://snomed.info/sct/")
            || base.starts_with("http://snomed.info/xsct/"))
        .then(|| (base.to_string(), id.to_string()))
    });
    if url.is_some() && named.is_none() {
        return Ok(None);
    }
    let ctx = helios_persistence::tenant::TenantContext::system();
    let from_snomed = src.system == SNOMED_URL;
    let to_snomed = target_system.as_deref() == Some(SNOMED_URL);
    // Which edition, and which map.
    let (edition, map_id) = match &named {
        Some((base, id)) => (Some(base.clone()), id.clone()),
        None if from_snomed && target_system.as_deref() == Some(LOINC_URL) => {
            (src.version.clone(), LOINC_MODULE.to_string())
        }
        None if !from_snomed && to_snomed && src.system == LOINC_URL => {
            (target_version.clone(), LOINC_MODULE.to_string())
        }
        None if from_snomed && to_snomed => {
            let Some(module) = target_version
                .as_deref()
                .and_then(editions::module_of)
                .map(str::to_string)
            else {
                return Ok(None);
            };
            (src.version.clone(), format!("edition/{module}"))
        }
        None => return Ok(None),
    };
    let mut model = state
        .backend()
        .snomed_model(&ctx, SNOMED_URL, edition.as_deref())
        .await?;
    // An edition without a version: its latest version here.
    if model.is_none() {
        if let Some(e) = edition.as_deref().filter(|e| !e.contains("/version/")) {
            model = state
                .backend()
                .snomed_model(&ctx, SNOMED_URL, None)
                .await?
                .filter(|m| {
                    m.version
                        .as_deref()
                        .is_some_and(|v| v.starts_with(&format!("{e}/version/")))
                });
        }
    }
    let Some(model) = model else {
        return Ok(None);
    };
    let version = model.version.clone().unwrap_or_default();
    let map_url = format!("{version}?fhir_cm={map_id}");
    let outcome = if let Some(module) = map_id.strip_prefix("edition/") {
        // Only the International Edition, from another edition.
        if module != INTERNATIONAL
            || editions::module_of(&version) == Some(INTERNATIONAL)
            || !from_snomed
        {
            return Ok(None);
        }
        let target_version = format!("{SNOMED_URL}/{INTERNATIONAL}");
        to_international(&model, &src.code, &target_version)
    } else {
        let Some(x) = model.extras.get() else {
            return Ok(None);
        };
        let Some(scheme) = scheme_of_module(&map_id) else {
            return Ok(None);
        };
        if named.is_none() && x.identifiers.iter().all(|i| i.scheme != scheme) {
            return Ok(None);
        }
        by_identifier(&model, x, scheme, &src, &version)
    };
    Ok(Some(response(&src, &version, &map_url, outcome)))
}

/// The identifier scheme of a module's implied map.
fn scheme_of_module(module: &str) -> Option<u64> {
    (module == LOINC_MODULE)
        .then(|| Extras::scheme("LOINC"))
        .flatten()
}

fn by_identifier(m: &SnomedModel, x: &Extras, scheme: u64, src: &Source, version: &str) -> Outcome {
    let mut hits = Vec::new();
    if src.system == SNOMED_URL {
        if let Some(c) = m.idx(&src.code) {
            let mut codes = x.identifiers_of(m.codes[c as usize], scheme);
            codes.sort_unstable();
            codes.dedup();
            for code in codes {
                hits.push(Hit {
                    system: LOINC_URL,
                    version: None,
                    code: code.to_string(),
                    display: None,
                    relationship: "equivalent",
                });
            }
        }
    } else if src.system == LOINC_URL {
        let mut concepts = x.by_identifier(scheme, &src.code);
        concepts.sort_unstable();
        concepts.dedup();
        for c in concepts {
            let display = m
                .idx_id(c)
                .and_then(|i| m.display_of(i))
                .map(str::to_string);
            hits.push(Hit {
                system: SNOMED_URL,
                version: Some(version.to_string()),
                code: c.to_string(),
                display,
                relationship: "equivalent",
            });
        }
    }
    Outcome::Hits(hits)
}

/// A concept of another edition in International Edition terms: itself
/// when it is International; for an inactive concept, the International
/// targets of its historical associations; for a fully defined concept
/// defined in International terms, the International concept with the same
/// normal form, or else that normal form; otherwise its closest
/// International ancestors (which are wider), unless those are only
/// top-level concepts.
fn to_international(m: &SnomedModel, code: &str, target_version: &str) -> Outcome {
    let Some(src) = m.idx(code) else {
        return Outcome::Hits(Vec::new());
    };
    let in_target = |c: u32| INTERNATIONAL_MODULES.contains(&m.module[c as usize]);
    let hit = |code: String, display: Option<String>, relationship: &'static str| Hit {
        system: SNOMED_URL,
        version: Some(target_version.to_string()),
        code,
        display,
        relationship,
    };
    let concept_hit = |c: u32, relationship: &'static str| {
        hit(m.code(c), m.display_of(c).map(str::to_string), relationship)
    };
    if in_target(src) {
        return Outcome::Hits(vec![concept_hit(src, "equivalent")]);
    }
    if !m.active[src as usize] {
        let mut hits = Vec::new();
        if let Some(x) = m.extras.get() {
            for (refset, relationship) in ASSOCIATIONS {
                for member in x.members.get(&refset).into_iter().flatten() {
                    if member.referenced != m.codes[src as usize] {
                        continue;
                    }
                    let target = match member.field("targetComponentId") {
                        Some(super::extras::FieldValue::Concept(t)) => Some(*t),
                        _ => None,
                    };
                    if let Some(t) = target.and_then(|t| m.idx_id(t)).filter(|&t| in_target(t)) {
                        hits.push(concept_hit(t, relationship));
                    }
                }
            }
        }
        return Outcome::Hits(hits);
    }
    if !m.primitive[src as usize] && normal_form_concepts(m, src).into_iter().all(in_target) {
        let rendered = render_normal_form(m, src, false, false);
        // A concept with the same definition has the same parents.
        let mut same: Vec<u32> = m.parents[src as usize]
            .iter()
            .flat_map(|&p| m.children[p as usize].iter().copied())
            .filter(|&c| {
                c != src
                    && in_target(c)
                    && m.active[c as usize]
                    && !m.primitive[c as usize]
                    && render_normal_form(m, c, false, false) == rendered
            })
            .collect();
        same.sort_by_key(|&c| m.codes[c as usize]);
        if let Some(&c) = same.first() {
            return Outcome::Hits(vec![concept_hit(c, "equivalent")]);
        }
        return Outcome::Hits(vec![hit(
            render_normal_form(m, src, false, true),
            Some(render_normal_form(m, src, true, true)),
            "equivalent",
        )]);
    }
    // The closest International ancestors.
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut todo: std::collections::VecDeque<u32> =
        m.parents[src as usize].iter().copied().collect();
    while let Some(p) = todo.pop_front() {
        if !seen.insert(p) {
            continue;
        }
        if in_target(p) {
            found.push(p);
        } else {
            todo.extend(m.parents[p as usize].iter().copied());
        }
    }
    let ancestors: Vec<u32> = found
        .iter()
        .copied()
        .filter(|&a| !found.iter().any(|&b| b != a && m.subsumes(a, b)))
        .collect();
    if ancestors.is_empty() {
        return Outcome::Hits(Vec::new());
    }
    let root = m.idx_id(ROOT);
    let depth = |a: u32| {
        if Some(a) == root {
            0
        } else if root.is_some_and(|r| m.parents[a as usize].contains(&r)) {
            1
        } else {
            2
        }
    };
    let useful: Vec<u32> = ancestors
        .iter()
        .copied()
        .filter(|&a| depth(a) >= 2)
        .collect();
    if useful.is_empty() {
        let named = |c: u32| format!("{} |{}|", m.code(c), m.display_of(c).unwrap_or_default());
        let list: Vec<String> = ancestors.iter().map(|&a| named(a)).collect();
        let edition = editions::edition_name(&format!("{SNOMED_URL}/{INTERNATIONAL}"))
            .unwrap_or("Unknown Edition");
        let text = if list.len() == 1 {
            format!(
                "No translation: the only {edition} ancestor of {} is the top-level hierarchy concept {}",
                named(src),
                list[0]
            )
        } else {
            format!(
                "No translation: the only {edition} ancestors of {} are the top-level hierarchy concepts {}",
                named(src),
                list.join(", ")
            )
        };
        return Outcome::Message(text);
    }
    Outcome::Hits(
        useful
            .into_iter()
            .map(|a| concept_hit(a, "source-is-narrower-than-target"))
            .collect(),
    )
}

/// R4 `equivalence` of an R5 relationship.
fn equivalence(relationship: &str) -> &'static str {
    match relationship {
        "equivalent" => "equivalent",
        "source-is-narrower-than-target" => "wider",
        "source-is-broader-than-target" => "narrower",
        "not-related-to" => "unmatched",
        _ => "relatedto",
    }
}

fn response(src: &Source, version: &str, map_url: &str, outcome: Outcome) -> Value {
    let r5 = crate::wire::current().r5_class();
    let mut source_concept = json!({"system": src.system});
    if let Some(v) = &src.version {
        source_concept["version"] = json!(v);
    }
    source_concept["code"] = json!(src.code);
    let mut parameter = Vec::new();
    let used_system = json!({"name": "used-system", "valueUri": format!("{SNOMED_URL}|{version}")});
    match outcome {
        Outcome::Hits(hits) if !hits.is_empty() => {
            for h in &hits {
                let mut concept = json!({"system": h.system});
                if let Some(v) = &h.version {
                    concept["version"] = json!(v);
                }
                concept["code"] = json!(h.code);
                if let Some(d) = &h.display {
                    concept["display"] = json!(d);
                }
                let mut parts = vec![json!({"name": "concept", "valueCoding": concept})];
                if r5 {
                    parts.push(json!({"name": "relationship", "valueCode": h.relationship}));
                } else {
                    parts.push(
                        json!({"name": "equivalence", "valueCode": equivalence(h.relationship)}),
                    );
                }
                parts.push(json!({"name": "originMap", "valueCanonical": map_url}));
                if !r5 {
                    parts.push(json!({"name": "source", "valueCanonical": map_url}));
                }
                parts.push(json!({"name": "sourceConcept", "valueCoding": source_concept}));
                parameter.push(json!({"name": "match", "part": parts}));
            }
            parameter.push(json!({"name": "result", "valueBoolean": true}));
            parameter.push(json!({"name": "used-conceptmap", "valueUri": map_url}));
        }
        Outcome::Hits(_) => {
            parameter.push(json!({"name": "result", "valueBoolean": false}));
            parameter.push(json!({"name": "message", "valueString": "No translations found"}));
        }
        Outcome::Message(text) => {
            parameter.push(json!({"name": "result", "valueBoolean": false}));
            parameter.push(json!({"name": "message", "valueString": text}));
        }
    }
    parameter.push(used_system);
    json!({"resourceType": "Parameters", "parameter": parameter})
}
