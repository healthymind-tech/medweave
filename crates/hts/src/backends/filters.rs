//! What a compose filter means before either backend runs its SQL.
//!
//! Every filter of an include or exclude is brought into the form the
//! evaluators read ([`prepare`]) and checked for being one they can answer. A
//! filter they cannot answer is an error: treating it as "matches nothing"
//! returned an empty expansion, or "not in the value set", with nothing to tell
//! the client that the question had not been understood.

use serde_json::Value;

use super::known_props;
use crate::error::{CodedIssue, HtsError};
use crate::loinc_filters::LOINC_URL;
use crate::snomed::SNOMED_URL;

/// `900000000000455006 |Reference set|`.
pub(crate) const SNOMED_REFSET_ROOT: &str = "900000000000455006";

/// An include (or exclude) with its filters rewritten, and the filters the
/// stored rows still have to decide about (indexes into `inc.filter`).
#[derive(Debug)]
pub(crate) struct Prepared {
    pub inc: Value,
    /// SNOMED CT `concept in X`: membership of the reference set X, when X is
    /// one.
    pub refsets: Vec<usize>,
    /// Filters on a property the CodeSystem has to have.
    pub properties: Vec<usize>,
    /// LOINC answer-list filters, whose value the stored list links give
    /// ([`crate::loinc_filters::answer_list_filter`]).
    pub list_links: Vec<(usize, crate::loinc_filters::ListLinks)>,
}

/// The filters of `inc` in the form the evaluators read; `None` when it has none.
pub(crate) fn prepare(system_url: &str, inc: &Value) -> Result<Option<Prepared>, HtsError> {
    let Some(raw) = inc["filter"].as_array().filter(|f| !f.is_empty()) else {
        return Ok(None);
    };
    let url = crate::tx_resources::bare(system_url);
    let mut filters = Vec::with_capacity(raw.len());
    let mut refsets = Vec::new();
    let mut properties = Vec::new();
    let mut list_links = Vec::new();
    for f in raw {
        let mut f = f.clone();
        recover_op(&mut f);
        super::apply_vsac_op_modifier(&mut f);
        // `filter.value` is mandatory (HL7 `errors/broken-filter`).
        if str_of(&f, "value").is_empty() {
            return Err(HtsError::VsInvalid(format!(
                "The system {system_url} filter with property = {}, op = {} has no value",
                str_of(&f, "property"),
                str_of(&f, "op"),
            )));
        }
        rewrite(url, &mut f);
        crate::loinc_filters::canonical_values(url, &mut f);
        if let Some(links) = crate::loinc_filters::answer_list_filter(url, &mut f) {
            list_links.push((filters.len(), links));
        }
        if !op_is_answerable(&f) {
            return Err(unsupported(system_url, &f));
        }
        let (property, op, value) = (
            str_of(&f, "property"),
            str_of(&f, "op"),
            str_of(&f, "value"),
        );
        match property {
            "concept" | "code" => {
                if url == SNOMED_URL && op == "in" && is_numeric(value) {
                    refsets.push(filters.len());
                }
                // `concept = X` is the code X (never a reference set's members).
                if op == "=" {
                    f["op"] = "in".into();
                } else if op == "!=" {
                    f["op"] = "not-in".into();
                }
            }
            "constraint" => {}
            "" if op == "regex" => {}
            // A regex on the concept's display (upstream #3317 on PostgreSQL;
            // SNOMED CT's is rewritten to a description filter above).
            "display" if op == "regex" => {}
            _ if known_props::is_known_filter(&f) => {}
            _ => properties.push(filters.len()),
        }
        filters.push(f);
    }
    let mut inc = inc.clone();
    inc["filter"] = Value::Array(filters);
    Ok(Some(Prepared {
        inc,
        refsets,
        properties,
        list_links,
    }))
}

impl Prepared {
    pub fn property(&self, i: usize) -> &str {
        str_of(&self.inc["filter"][i], "property")
    }

    pub fn value(&self, i: usize) -> &str {
        str_of(&self.inc["filter"][i], "value")
    }

    /// `concept in X` → the members of the reference set X.
    pub fn use_members(&mut self, i: usize) {
        let constraint = format!("^ {}", self.value(i));
        let f = &mut self.inc["filter"][i];
        f["property"] = "constraint".into();
        f["op"] = "=".into();
        f["value"] = constraint.into();
    }

    /// Filter `i` of [`Self::list_links`] given the stored list links it
    /// names.
    pub fn resolve_list_links(&mut self, i: usize, found: Vec<String>) {
        if let Some((_, links)) = self.list_links.iter().find(|(j, _)| *j == i) {
            let value = crate::loinc_filters::resolve_list_links(links, found);
            self.inc["filter"][i]["value"] = value.into();
        }
    }

    pub fn rename_property(&mut self, i: usize, local: &str) {
        self.inc["filter"][i]["property"] = local.into();
    }

    /// `parent = X` in a CodeSystem that keeps its parents only as hierarchy:
    /// the children of X. `false` when filter `i` is another one.
    pub fn parent_as_hierarchy(&mut self, i: usize) -> bool {
        let f = &mut self.inc["filter"][i];
        let is_parent = str_of(f, "property") == "parent" && str_of(f, "op") == "=";
        if is_parent {
            f["property"] = "concept".into();
            f["op"] = "child-of".into();
        }
        is_parent
    }

    pub fn unsupported(&self, system_url: &str, i: usize) -> HtsError {
        unsupported(system_url, &self.inc["filter"][i])
    }
}

/// Whether a property without a single stored row may still be filtered on
/// because the CodeSystem (`resource`) declares it: then no concept has it. Not
/// in SNOMED CT and LOINC, which declare more than HTS imports.
pub(crate) fn declares_property(system_url: &str, resource: &Value, property: &str) -> bool {
    !matches!(
        crate::tx_resources::bare(system_url),
        SNOMED_URL | LOINC_URL
    ) && resource["property"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|p| p["code"].as_str() == Some(property) || p["uri"].as_str() == Some(property))
}

/// Whether `property` may be a SNOMED CT attribute: its concept id. One that no
/// concept happens to use is still a valid filter.
pub(crate) fn may_be_snomed_attribute(system_url: &str, property: &str) -> bool {
    crate::tx_resources::bare(system_url) == SNOMED_URL && is_numeric(property)
}

fn str_of<'a>(f: &'a Value, key: &str) -> &'a str {
    f[key].as_str().unwrap_or("")
}

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn unsupported(system_url: &str, f: &Value) -> HtsError {
    HtsError::Coded(Box::new(CodedIssue {
        code: "not-supported",
        tx_code: "vs-invalid",
        text: format!(
            "The filter \"{} {} {}\" on {system_url} is not understood or supported",
            str_of(f, "property"),
            str_of(f, "op"),
            str_of(f, "value"),
        ),
        expression: None,
    }))
}

/// Filters that say the same as another one the evaluators know.
fn rewrite(url: &str, f: &mut Value) {
    let (property, op) = (str_of(f, "property"), str_of(f, "op"));
    match (url, property, op) {
        // Every term below a part; the hierarchy is not stored as a property.
        (LOINC_URL, "ancestor", "=") => {
            f["property"] = "concept".into();
            f["op"] = "descendent-of".into();
        }
        (SNOMED_URL, "expression", "=") => f["property"] = "constraint".into(),
        // The leaves below a concept: its descendants that have none.
        (SNOMED_URL, "concept", "descendent-leaf") if is_numeric(str_of(f, "value")) => {
            let c = str_of(f, "value").to_string();
            f["property"] = "constraint".into();
            f["op"] = "=".into();
            f["value"] = format!("< {c} MINUS > (< {c})").into();
        }
        // The concepts with an active English description matching the
        // pattern, as a whole and case-sensitively.
        (SNOMED_URL, "display", "regex") => {
            let pattern = str_of(f, "value")
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            f["property"] = "constraint".into();
            f["op"] = "=".into();
            f["value"] =
                format!("* {{{{ D term = regex:\"{pattern}\", language = en, active = true }}}}")
                    .into();
        }
        // Concepts with (or without) an alternate identifier in a scheme
        // (`mapped:30051010000102`: a LOINC code).
        (SNOMED_URL, p, "exists") if p.strip_prefix("mapped:").is_some_and(is_numeric) => {
            let scheme = &p["mapped:".len()..];
            let ecl = match str_of(f, "value") {
                "true" => format!("{scheme}#*"),
                "false" => format!("* MINUS {scheme}#*"),
                _ => return,
            };
            f["property"] = "constraint".into();
            f["op"] = "=".into();
            f["value"] = ecl.into();
        }
        // Whether post-coordinated expressions are in the value set too: it
        // says nothing about the codes of the edition, so all of them pass.
        (SNOMED_URL, "expressions", "=") => {
            f["property"] = "concept".into();
            f["op"] = "exists".into();
            f["value"] = "true".into();
        }
        _ => {}
    }
}

fn op_is_answerable(f: &Value) -> bool {
    let property = str_of(f, "property");
    match str_of(f, "op") {
        "is-a" | "descendent-of" | "generalizes" | "child-of" | "is-not-a" => {
            matches!(property, "concept" | "code")
        }
        "=" => !property.is_empty(),
        "in" | "!=" | "not-in" | "exists" => !matches!(property, "" | "constraint"),
        "regex" => property != "constraint",
        _ => false,
    }
}

/// The R5 → R4 ValueSet converter (org.hl7.fhir.convertors) clears `op` when
/// the operator has no R4 code (`child-of`, `descendent-leaf`) and keeps the
/// original in a cross-version extension on `_op`; some clients put that
/// extension on the filter itself.
fn recover_op(f: &mut Value) {
    const EXT: &str =
        "http://hl7.org/fhir/5.0/StructureDefinition/extension-ValueSet.compose.include.filter.op";
    if !str_of(f, "op").is_empty() {
        return;
    }
    let code = [&f["_op"]["extension"], &f["extension"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .find(|e| e["url"].as_str() == Some(EXT))
        .and_then(|e| e["valueCode"].as_str())
        .map(str::to_owned);
    if let Some(code) = code {
        f["op"] = code.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(url: &str, property: &str, op: &str, value: &str) -> Result<Prepared, HtsError> {
        prepare(
            url,
            &json!({"filter": [{"property": property, "op": op, "value": value}]}),
        )
        .map(|p| p.expect("a filter"))
    }

    fn filter(p: &Prepared) -> (&str, &str, &str) {
        let f = &p.inc["filter"][0];
        (str_of(f, "property"), str_of(f, "op"), str_of(f, "value"))
    }

    #[test]
    fn operators_nothing_answers_are_errors() {
        for (property, op) in [
            ("concept", "nonsense"),
            ("concept", "descendent-leaf"),
            ("concept", ""),
            ("status", "is-a"),
            ("constraint", "in"),
            ("", "="),
        ] {
            let e = one("http://x", property, op, "v").unwrap_err();
            assert!(
                matches!(&e, HtsError::Coded(c) if c.code == "not-supported"),
                "{property} {op}: {e}"
            );
        }
    }

    #[test]
    fn filters_are_brought_into_the_form_the_evaluators_read() {
        let p = one("http://x", "concept", "=", "A").unwrap();
        assert_eq!(filter(&p), ("concept", "in", "A"));
        let p = one(LOINC_URL, "ancestor", "=", "LP1-1").unwrap();
        assert_eq!(filter(&p), ("concept", "descendent-of", "LP1-1"));
        let p = one(SNOMED_URL, "expressions", "=", "false").unwrap();
        assert_eq!(filter(&p), ("concept", "exists", "true"));
        let mut p = one(SNOMED_URL, "concept", "in", "723264001").unwrap();
        assert_eq!(p.refsets, [0]);
        p.use_members(0);
        assert_eq!(filter(&p), ("constraint", "=", "^ 723264001"));
    }

    #[test]
    fn naming_a_concept_is_not_naming_its_members() {
        let p = one(SNOMED_URL, "concept", "=", "723264001").unwrap();
        assert!(p.refsets.is_empty());
        let p = one(SNOMED_URL, "concept", "in", "1,2").unwrap();
        assert!(p.refsets.is_empty());
    }

    #[test]
    fn the_operator_an_r4_conversion_dropped_is_recovered() {
        let ext = json!([{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-ValueSet.compose.include.filter.op",
            "valueCode": "child-of"
        }]);
        for f in [
            json!({"property": "concept", "value": "A", "_op": {"extension": ext}}),
            json!({"property": "concept", "value": "A", "extension": ext}),
        ] {
            let p = prepare("http://x", &json!({"filter": [f]}))
                .unwrap()
                .unwrap();
            assert_eq!(filter(&p), ("concept", "child-of", "A"));
        }
    }

    #[test]
    fn properties_are_left_for_the_stored_rows_to_decide() {
        assert_eq!(
            one("http://x", "colour", "=", "red").unwrap().properties,
            [0]
        );
        assert!(
            one("http://x", "inactive", "=", "true")
                .unwrap()
                .properties
                .is_empty()
        );
        let cs = json!({"property": [{"code": "colour"}]});
        assert!(declares_property("http://x", &cs, "colour"));
        assert!(!declares_property("http://x", &cs, "shape"));
        assert!(!declares_property(SNOMED_URL, &cs, "colour"));
    }
}
