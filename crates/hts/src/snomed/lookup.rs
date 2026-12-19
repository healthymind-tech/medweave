//! SNOMED CT `$lookup` properties the generic lookup does not produce:
//! concrete attribute values, `normalFormTerse`, `semanticTag`,
//! `sufficientlyDefined` and the LOINC code of a LOINC Extension concept;
//! and one property per distinct attribute value (an attribute repeated in
//! several role groups with the same value is listed once).

use serde_json::{Value, json};

use super::extras::Extras;
use super::model::{RelValue, SnomedModel};
use super::scg::Concrete;

/// Fully specified name description type.
const FSN: &str = "900000000000003001";
const LOINC_URL: &str = "http://loinc.org";
/// Nesting limit when writing a normal form.
const MAX_DEPTH: usize = 32;

/// Add the SNOMED CT specific properties of concept `code` to the
/// `$lookup` response parameters `list`. `requested` are the `property`
/// parameters (none: the defaults; `*`: all).
pub fn extend(m: &SnomedModel, code: &str, requested: &[String], list: &mut Vec<Value>) {
    // The code system is named with its edition (`SNOMED CT Test Edition`).
    if let Some(edition) = m.version.as_deref().and_then(super::editions::edition_name) {
        for p in list.iter_mut() {
            if p.get("name").and_then(Value::as_str) == Some("name") {
                p["valueString"] = json!(format!("SNOMED CT {edition}"));
            }
        }
    }
    let Some(c) = m.idx(code) else { return };
    let all = requested.iter().any(|r| r == "*");
    let named = |p: &str| requested.iter().any(|r| r == p);
    let default_or = |p: &str| requested.is_empty() || all || named(p);
    dedupe_properties(list);
    for r in &m.rels[c as usize] {
        let RelValue::Concrete(v) = &r.value else {
            continue;
        };
        let ty = m.code(r.type_id);
        if !default_or(&ty) || has_property(list, &ty, Some(v)) {
            continue;
        }
        let mut parts = vec![json!({"name": "code", "valueCode": ty})];
        if let Some(d) = m.display_of(r.type_id) {
            parts.push(json!({"name": "code-display", "valueString": d}));
        }
        parts.push(concrete_value(m, r.type_id, v));
        list.push(json!({"name": "property", "part": parts}));
    }
    if named("normalFormTerse") {
        push_simple(
            list,
            "normalFormTerse",
            json!({"valueString": normal_form_terse(m, c)}),
        );
    }
    if all || named("semanticTag") {
        if let Some(tag) = semantic_tag(list) {
            push_simple(list, "semanticTag", json!({"valueString": tag}));
        }
    }
    if all || named("sufficientlyDefined") {
        push_simple(
            list,
            "sufficientlyDefined",
            json!({"valueBoolean": !m.primitive[c as usize]}),
        );
    }
    if default_or("loinc") {
        if let (Some(x), Some(scheme)) = (m.extras.get(), Extras::scheme("LOINC")) {
            for loinc in loinc_codes(x, m.codes[c as usize], scheme) {
                list.push(json!({"name": "property", "part": [
                    {"name": "code", "valueCode": "loinc"},
                    {"name": "value", "valueCoding": {"system": LOINC_URL, "code": loinc}},
                ]}));
            }
        }
    }
}

/// The SNOMED CT properties of `$expand` the stored properties lack:
/// `moduleId` and `sufficientlyDefined`, when asked for.
pub async fn expansion_properties<B: crate::traits::TerminologyBackend>(
    backend: &B,
    ctx: &helios_persistence::tenant::TenantContext,
    contains: &mut [crate::types::ExpansionContains],
    requested: &[String],
) {
    use crate::types::ExpansionContainsProperty;
    let wants = |p: &str| requested.iter().any(|r| r == p);
    if !(wants("moduleId") || wants("sufficientlyDefined")) {
        return;
    }
    let Some(first) = contains.iter().find(|c| c.system == super::SNOMED_URL) else {
        return;
    };
    let Ok(Some(m)) = backend
        .snomed_model(ctx, super::SNOMED_URL, first.version.as_deref())
        .await
    else {
        return;
    };
    for c in contains.iter_mut() {
        if c.system != super::SNOMED_URL {
            continue;
        }
        let Some(i) = m.idx(&c.code) else { continue };
        let mut add = |code: &str, value_type: &str, value: String| {
            if !c.properties.iter().any(|p| p.code == code) {
                c.properties.push(ExpansionContainsProperty {
                    code: code.into(),
                    value_type: value_type.into(),
                    value,
                });
            }
        };
        let module = m.module.get(i as usize).copied().unwrap_or(0);
        if wants("moduleId") && module != 0 {
            add("moduleId", "Code", module.to_string());
        }
        if wants("sufficientlyDefined") {
            add(
                "sufficientlyDefined",
                "Boolean",
                (!m.primitive[i as usize]).to_string(),
            );
        }
    }
}

/// The LOINC codes of a concept: its alternate identifiers in the LOINC
/// scheme. An inactive concept keeps the code it had (the identifier row
/// itself stays active).
fn loinc_codes(x: &Extras, concept: u64, scheme: u64) -> Vec<String> {
    let mut out: Vec<String> = x
        .identifiers_of(concept, scheme)
        .into_iter()
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

fn push_simple(list: &mut Vec<Value>, code: &str, value: Value) {
    let mut v = json!({"name": "value"});
    if let (Some(o), Some(src)) = (v.as_object_mut(), value.as_object()) {
        for (k, x) in src {
            o.insert(k.clone(), x.clone());
        }
    }
    list.push(json!({"name": "property", "part": [
        {"name": "code", "valueCode": code},
        v,
    ]}));
}

fn part<'a>(p: &'a Value, name: &str) -> Option<&'a Value> {
    p.get("part")?
        .as_array()?
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(name))
}

fn property_key(p: &Value) -> Option<(String, String)> {
    if p.get("name").and_then(Value::as_str) != Some("property") {
        return None;
    }
    let code = part(p, "code")?.get("valueCode")?.as_str()?.to_string();
    let value = part(p, "value")?;
    let value = value
        .as_object()?
        .iter()
        .find(|(k, _)| k.starts_with("value"))
        .map(|(_, v)| v.to_string())?;
    Some((code, value))
}

/// Drop repeated attribute properties (same attribute, same value).
fn dedupe_properties(list: &mut Vec<Value>) {
    let mut seen = std::collections::HashSet::new();
    list.retain(|p| match property_key(p) {
        Some((code, value)) if code.bytes().all(|b| b.is_ascii_digit()) => {
            seen.insert((code, value))
        }
        _ => true,
    });
}

fn has_property(list: &[Value], code: &str, value: Option<&Concrete>) -> bool {
    list.iter().any(|p| {
        property_key(p).is_some_and(|(c, v)| {
            c == code
                && value.is_none_or(|x| {
                    let rendered: String = concrete_json(x).to_string();
                    v == rendered
                })
        })
    })
}

/// A concrete value as a `value[x]` part: an integer when the attribute's
/// MRCM range is `int(...)`, otherwise decimal for numbers.
fn concrete_value(m: &SnomedModel, attribute: u32, v: &Concrete) -> Value {
    let integer = m.ranges.get(&attribute).is_some_and(|rules| {
        rules.iter().any(|r| {
            r.constraint
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("int(")
        })
    });
    let mut out = json!({"name": "value"});
    let key = match v {
        Concrete::String(_) => "valueString",
        Concrete::Boolean(_) => "valueBoolean",
        Concrete::Integer(_) if integer => "valueInteger",
        Concrete::Integer(_) | Concrete::Decimal(..) => "valueDecimal",
    };
    out[key] = concrete_json(v);
    out
}

fn concrete_json(v: &Concrete) -> Value {
    match v {
        Concrete::String(s) => json!(s),
        Concrete::Boolean(b) => json!(b),
        Concrete::Integer(i) => json!(i),
        Concrete::Decimal(text, d) => serde_json::from_str::<serde_json::Number>(text)
            .map_or_else(|_| json!(d), Value::Number),
    }
}

/// The semantic tag: the parenthesised end of the fully specified name.
fn semantic_tag(list: &[Value]) -> Option<String> {
    list.iter().find_map(|p| {
        if p.get("name").and_then(Value::as_str) != Some("designation") {
            return None;
        }
        let use_code = part(p, "use")?.get("valueCoding")?.get("code")?.as_str()?;
        if use_code != FSN {
            return None;
        }
        let term = part(p, "value")?.get("valueString")?.as_str()?;
        let term = term.trim_end().strip_suffix(')')?;
        let open = term.rfind('(')?;
        Some(term[open + 1..].to_string())
    })
}

/// The normal form of concept `c`, without terms: a primitive concept is
/// kept with its defining attributes; a fully defined one becomes its
/// proximal primitive supertypes with its (inferred) attributes. Attribute
/// values are written in normal form too, bracketed when refined; each
/// ungrouped attribute is written as a group of its own.
pub fn normal_form_terse(m: &SnomedModel, c: u32) -> String {
    render_normal_form(m, c, false, false)
}

/// The normal form of concept `c` (see [`normal_form_terse`]), with the
/// terms of its concepts when `terms` (`code|term|`), and, when
/// `ungroup`, the top-level attributes the concept model never groups
/// written ungrouped.
pub fn render_normal_form(m: &SnomedModel, c: u32, terms: bool, ungroup: bool) -> String {
    Nf { m, terms }.concept(c, 0, ungroup)
}

/// The concepts a concept's normal form names: its foci, and its attribute
/// types and (nested) values.
pub fn normal_form_concepts(m: &SnomedModel, c: u32) -> Vec<u32> {
    fn walk(m: &SnomedModel, c: u32, depth: usize, out: &mut Vec<u32>) {
        out.extend(foci(m, c));
        if depth >= MAX_DEPTH {
            return;
        }
        for r in &m.rels[c as usize] {
            out.push(r.type_id);
            if let RelValue::Concept(v) = r.value {
                walk(m, v, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(m, c, 0, &mut out);
    out.sort_unstable();
    out.dedup();
    out
}

fn foci(m: &SnomedModel, c: u32) -> Vec<u32> {
    if m.primitive[c as usize] {
        vec![c]
    } else {
        m.proximal_primitives(c)
    }
}

struct Nf<'a> {
    m: &'a SnomedModel,
    terms: bool,
}

impl Nf<'_> {
    fn name(&self, c: u32) -> String {
        match self.m.display_of(c) {
            Some(t) if self.terms => format!("{}|{t}|", self.m.code(c)),
            _ => self.m.code(c),
        }
    }

    fn concept(&self, c: u32, depth: usize, ungroup: bool) -> String {
        let m = self.m;
        let mut foci = foci(m, c);
        foci.sort_by_key(|&f| m.code(f));
        let focus = foci
            .iter()
            .map(|&f| self.name(f))
            .collect::<Vec<_>>()
            .join("+");
        if depth >= MAX_DEPTH {
            return focus;
        }
        let refinement = self.refinement(c, depth, ungroup);
        if refinement.is_empty() {
            focus
        } else {
            format!("{focus}:{refinement}")
        }
    }

    fn refinement(&self, c: u32, depth: usize, ungroup: bool) -> String {
        let m = self.m;
        // Sorted by the plain rendering, whatever is written.
        let attribute = |type_id: u32, v: &RelValue| {
            let (plain, value) = match v {
                RelValue::Concept(x) => {
                    let plain = Nf { m, terms: false }.concept(*x, depth + 1, false);
                    let mut s = self.concept(*x, depth + 1, false);
                    if plain.contains([':', '+']) {
                        s = format!("({s})");
                    }
                    (plain, s)
                }
                RelValue::Concrete(x) => (x.render(), x.render()),
            };
            (
                format!("{}={plain}", m.code(type_id)),
                format!("{}={value}", self.name(type_id)),
            )
        };
        let mut ungrouped: Vec<(String, String)> = Vec::new();
        let mut groups: Vec<(u16, Vec<(String, String)>)> = Vec::new();
        for r in &m.rels[c as usize] {
            let a = attribute(r.type_id, &r.value);
            if r.group == 0 {
                ungrouped.push(a);
            } else if let Some(g) = groups.iter_mut().find(|(g, _)| *g == r.group) {
                g.1.push(a);
            } else {
                groups.push((r.group, vec![a]));
            }
        }
        // As in the canonical form: each ungrouped attribute is a group of
        // its own, and the groups are sorted.
        let mut written: Vec<(String, String, Option<u32>)> = ungrouped
            .into_iter()
            .map(|a| vec![a])
            .chain(groups.into_iter().map(|(_, g)| g))
            .map(|mut g| {
                g.sort();
                g.dedup();
                let single = (g.len() == 1)
                    .then(|| g[0].0.split('=').next().and_then(|t| m.idx(t)))
                    .flatten();
                let plain = g.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(",");
                let text = g.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(",");
                (format!("{{{plain}}}"), text, single)
            })
            .collect();
        written.sort();
        written.dedup();
        let never_grouped = |t: u32| {
            m.domains
                .get(&t)
                .is_some_and(|rules| !rules.is_empty() && rules.iter().all(|r| !r.grouped))
        };
        let (mut loose, mut grouped) = (Vec::new(), Vec::new());
        for (_, text, single) in written {
            match single {
                Some(t) if ungroup && never_grouped(t) => loose.push(text),
                _ => grouped.push(format!("{{{text}}}")),
            }
        }
        loose.extend(grouped);
        loose.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snomed::model::ModelRows;

    fn model() -> SnomedModel {
        let concept = |c: &str, primitive: bool| (c.to_string(), true, primitive, None, None);
        let rel = |s: &str, g: i32, t: &str, v: &str, concrete: bool| {
            (s.to_string(), g, t.to_string(), v.to_string(), concrete)
        };
        SnomedModel::build(ModelRows {
            concepts: vec![
                concept("138875005", true),
                concept("116680003", true),
                concept("387713003", true),
                concept("367430006", false),
                concept("118632007", true),
                concept("257903006", true),
                concept("182353008", true),
                concept("260686004", true),
                concept("405813007", true),
                concept("272741003", true),
                concept("1142139005", true),
            ],
            relationships: vec![
                rel("387713003", 0, "116680003", "138875005", false),
                rel("367430006", 0, "116680003", "387713003", false),
                rel("367430006", 1, "260686004", "257903006", false),
                rel("367430006", 1, "405813007", "118632007", false),
                rel("367430006", 0, "1142139005", "#1", true),
                rel("118632007", 1, "272741003", "182353008", false),
            ],
            ..ModelRows::default()
        })
    }

    #[test]
    fn terse_normal_form_keeps_primitive_values_with_their_attributes() {
        let m = model();
        let c = m.idx("367430006").unwrap();
        assert_eq!(
            normal_form_terse(&m, c),
            "387713003:{1142139005=#1},{260686004=257903006,405813007=(118632007:{272741003=182353008})}"
        );
    }

    #[test]
    fn concrete_values_and_sufficiently_defined_are_listed() {
        let m = model();
        let mut list = vec![];
        extend(&m, "367430006", &["*".to_string()], &mut list);
        let text = serde_json::to_string(&list).unwrap();
        assert!(text.contains(r#""valueCode":"1142139005""#), "{text}");
        assert!(text.contains(r#""valueDecimal":1"#), "{text}");
        assert!(text.contains(r#""valueBoolean":true"#), "{text}");
    }

    #[test]
    fn repeated_attribute_values_are_listed_once() {
        let p = json!({"name": "property", "part": [
            {"name": "code", "valueCode": "363698007"},
            {"name": "value", "valueCode": "10200004"},
        ]});
        let mut list = vec![p.clone(), p];
        dedupe_properties(&mut list);
        assert_eq!(list.len(), 1);
    }
}
