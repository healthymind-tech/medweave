//! Compose filters on the concept properties FHIR itself defines, and code
//! matching in case-insensitive CodeSystems.
//!
//! `notSelectable`, `status`, `inactive` and `deprecated`
//! (`http://hl7.org/fhir/concept-properties#…`) are not plain rows: a
//! CodeSystem may declare them under another local code, `inactive` and
//! `deprecated` have a value for every concept (absent means `false`) and
//! follow from `status`, and `status` follows from them. Looking only at the
//! stored rows made `inactive = false` select nothing in SNOMED CT, where only
//! inactive concepts carry a row. Both backends read the rows with their own
//! SQL and decide membership here.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::error::HtsError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KnownProperty {
    NotSelectable,
    Status,
    Inactive,
    Deprecated,
}

impl KnownProperty {
    pub(crate) fn of(property: &str) -> Option<Self> {
        match property {
            "notSelectable" => Some(Self::NotSelectable),
            "status" => Some(Self::Status),
            "inactive" => Some(Self::Inactive),
            "deprecated" => Some(Self::Deprecated),
            _ => None,
        }
    }
}

/// The canonical property codes whose stored rows decide the known filters.
pub(crate) const KNOWN_PROPERTY_CODES: [&str; 4] =
    ["notSelectable", "status", "inactive", "deprecated"];

/// `true` when `filter` is one this module answers.
pub(crate) fn is_known_filter(filter: &Value) -> bool {
    KnownProperty::of(filter["property"].as_str().unwrap_or("")).is_some()
        && matches!(
            filter["op"].as_str().unwrap_or(""),
            "=" | "in" | "!=" | "not-in" | "exists"
        )
        && filter["value"].as_str().is_some_and(|v| !v.is_empty())
}

/// What the stored rows say about one concept.
#[derive(Default, Debug)]
struct Facts {
    not_selectable: Vec<String>,
    status: Vec<String>,
    inactive: bool,
    deprecated: bool,
}

impl Facts {
    fn values(&self, property: KnownProperty) -> Vec<&str> {
        let flag = |b: bool| vec![if b { "true" } else { "false" }];
        let has_status = |wanted: &[&str]| self.status.iter().any(|s| wanted.contains(&s.as_str()));
        match property {
            KnownProperty::NotSelectable => {
                self.not_selectable.iter().map(String::as_str).collect()
            }
            KnownProperty::Inactive => flag(self.inactive || has_status(&["retired", "inactive"])),
            KnownProperty::Deprecated => flag(self.deprecated || has_status(&["deprecated"])),
            KnownProperty::Status if !self.status.is_empty() => {
                self.status.iter().map(String::as_str).collect()
            }
            KnownProperty::Status if self.inactive => vec!["inactive"],
            KnownProperty::Status if self.deprecated => vec!["deprecated"],
            KnownProperty::Status => vec![],
        }
    }
}

/// The local property codes a CodeSystem uses for each known property.
pub(crate) type Aliases = [Vec<String>; 4];

/// The known-property rows of one CodeSystem.
#[derive(Default, Debug)]
pub(crate) struct KnownFacts {
    by_code: HashMap<String, Facts>,
    displays: HashMap<String, Option<String>>,
}

/// `(code, display)` of a concept.
type CodeAndDisplay = (String, Option<String>);

impl KnownFacts {
    /// `rows`: `(code, display, property, value)`; `aliases` in the order of
    /// [`KNOWN_PROPERTY_CODES`].
    pub(crate) fn from_rows(
        rows: impl IntoIterator<Item = (String, Option<String>, String, String)>,
        aliases: &Aliases,
    ) -> Self {
        let mut out = Self::default();
        for (code, display, property, value) in rows {
            let facts = out.by_code.entry(code.clone()).or_default();
            if aliases[0].contains(&property) {
                facts.not_selectable.push(value);
            } else if aliases[1].contains(&property) {
                facts.status.push(value);
            } else if aliases[2].contains(&property) {
                facts.inactive |= value == "true";
            } else if aliases[3].contains(&property) {
                facts.deprecated |= value == "true";
            }
            out.displays.entry(code).or_insert(display);
        }
        out
    }

    fn facts_match(facts: &Facts, filter: &Value) -> Result<bool, HtsError> {
        let Some(property) = KnownProperty::of(filter["property"].as_str().unwrap_or("")) else {
            return Ok(true);
        };
        let op = filter["op"].as_str().unwrap_or("");
        let value = filter["value"].as_str().unwrap_or("");
        let have = facts.values(property);
        Ok(match op {
            "=" => have.contains(&value),
            "!=" => !have.contains(&value),
            "in" | "not-in" => {
                let listed = value.split(',').map(str::trim).any(|v| have.contains(&v));
                listed == (op == "in")
            }
            "exists" => match value.trim() {
                "true" => !have.is_empty(),
                "false" => have.is_empty(),
                other => {
                    return Err(HtsError::VsInvalid(format!(
                        "ValueSet compose filter with op='exists' requires value 'true' or \
                         'false', got '{other}'"
                    )));
                }
            },
            _ => true,
        })
    }

    /// Does `code` pass every one of `filters`?
    pub(crate) fn matches(&self, code: &str, filters: &[Value]) -> Result<bool, HtsError> {
        let none = Facts::default();
        let facts = self.by_code.get(code).unwrap_or(&none);
        for filter in filters {
            if !Self::facts_match(facts, filter)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The matching concepts, when only concepts with a known-property row can
    /// match; `None` when a concept without any passes too, so that the caller
    /// has to look at the whole CodeSystem.
    pub(crate) fn bounded_matches(
        &self,
        filters: &[Value],
    ) -> Result<Option<Vec<CodeAndDisplay>>, HtsError> {
        // No code is the empty string, so this asks about a concept without rows.
        if self.matches("", filters)? {
            return Ok(None);
        }
        let mut out = Vec::new();
        for (code, display) in &self.displays {
            if self.matches(code, filters)? {
                out.push((code.clone(), display.clone()));
            }
        }
        out.sort();
        Ok(Some(out))
    }
}

/// Filters whose value is a code of the system (or a list of them).
fn filter_value_is_code(filter: &Value) -> bool {
    matches!(
        filter["property"].as_str().unwrap_or(""),
        "concept" | "code"
    ) && matches!(
        filter["op"].as_str().unwrap_or(""),
        "=" | "!="
            | "in"
            | "not-in"
            | "is-a"
            | "descendent-of"
            | "descendent-leaf"
            | "is-not-a"
            | "generalizes"
            | "child-of"
    )
}

/// The codes an include (or exclude) clause names: `concept[].code` and the
/// values of filters on the code.
pub(crate) fn codes_in_include(inc: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |code: &str| {
        if !code.is_empty() && seen.insert(code.to_owned()) {
            out.push(code.to_owned());
        }
    };
    for c in inc["concept"].as_array().into_iter().flatten() {
        push(c["code"].as_str().unwrap_or(""));
    }
    for f in inc["filter"].as_array().into_iter().flatten() {
        if filter_value_is_code(f) {
            for v in f["value"].as_str().unwrap_or("").split(',') {
                push(v.trim());
            }
        }
    }
    out
}

/// Rewrite the codes `inc` names into the CodeSystem's own spelling.
/// `stored` maps a lower-cased code to the stored one.
pub(crate) fn respell_include(inc: &mut Value, stored: &HashMap<String, String>) {
    let respell = |code: &str| {
        stored
            .get(&code.to_lowercase())
            .cloned()
            .unwrap_or_else(|| code.to_owned())
    };
    for c in inc["concept"].as_array_mut().into_iter().flatten() {
        if let Some(code) = c["code"].as_str().map(respell) {
            c["code"] = Value::String(code);
        }
    }
    for f in inc["filter"].as_array_mut().into_iter().flatten() {
        if filter_value_is_code(f)
            && let Some(value) = f["value"].as_str()
        {
            let respelled: Vec<String> = value.split(',').map(|v| respell(v.trim())).collect();
            f["value"] = Value::String(respelled.join(","));
        }
    }
}

/// Drop repeated `(system, version, code)` entries, keeping the first: an
/// expansion is a set, and two includes may select the same code.
pub(crate) fn dedupe_contains(contains: &mut Vec<crate::types::ExpansionContains>) {
    let mut seen: HashSet<(String, Option<String>, String)> =
        HashSet::with_capacity(contains.len());
    contains.retain(|c| seen.insert((c.system.clone(), c.version.clone(), c.code.clone())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn facts() -> (KnownFacts, Vec<&'static str>) {
        let aliases: Aliases = [
            vec!["notSelectable".into(), "abstract".into()],
            vec!["status".into()],
            vec!["inactive".into()],
            vec!["deprecated".into()],
        ];
        let row = |c: &str, p: &str, v: &str| (c.to_owned(), None, p.to_owned(), v.to_owned());
        let rows = vec![
            row("active", "abstract", "false"),
            row("active", "status", "active"),
            row("abstract", "abstract", "true"),
            row("abstract", "status", "active"),
            row("retired", "status", "retired"),
            row("deprecated", "status", "deprecated"),
            row("flagged-inactive", "inactive", "true"),
            row("flagged-deprecated", "deprecated", "true"),
        ];
        (
            KnownFacts::from_rows(rows, &aliases),
            vec![
                "abstract",
                "active",
                "deprecated",
                "flagged-deprecated",
                "flagged-inactive",
                "plain",
                "retired",
            ],
        )
    }

    fn select(property: &str, op: &str, value: &str) -> Vec<&'static str> {
        let (facts, all) = facts();
        let f = [json!({"property": property, "op": op, "value": value})];
        let picked: Vec<&str> = all
            .into_iter()
            .filter(|c| facts.matches(c, &f).unwrap())
            .collect();
        if let Some(bounded) = facts.bounded_matches(&f).unwrap() {
            let bounded: Vec<String> = bounded.into_iter().map(|(c, _)| c).collect();
            assert_eq!(bounded, picked);
        }
        picked
    }

    /// The HL7 tx-ecosystem `known-properties` suite.
    #[test]
    fn known_properties_follow_the_fhir_definitions() {
        assert_eq!(select("notSelectable", "=", "true"), ["abstract"]);
        assert_eq!(
            select("notSelectable", "exists", "true"),
            ["abstract", "active"]
        );
        assert_eq!(select("notSelectable", "not-in", "true").len(), 6);
        assert_eq!(
            select("inactive", "=", "true"),
            ["flagged-inactive", "retired"]
        );
        assert!(select("inactive", "=", "TRUE").is_empty());
        assert_eq!(select("inactive", "=", "false").len(), 5);
        assert_eq!(select("inactive", "in", "true,false").len(), 7);
        assert_eq!(select("inactive", "exists", "true").len(), 7);
        assert!(select("inactive", "exists", "false").is_empty());
        assert_eq!(
            select("deprecated", "=", "true"),
            ["deprecated", "flagged-deprecated"]
        );
        assert_eq!(
            select("status", "in", "active,deprecated"),
            ["abstract", "active", "deprecated", "flagged-deprecated"]
        );
        assert_eq!(select("status", "exists", "false"), ["plain"]);
        assert_eq!(select("status", "not-in", "active").len(), 5);
    }

    #[test]
    fn respelling_covers_lists_and_code_filters_only() {
        let mut inc = json!({
            "concept": [{"code": "AB"}],
            "filter": [
                {"property": "concept", "op": "in", "value": "ab, zz"},
                {"property": "kind", "op": "=", "value": "AB"}
            ]
        });
        assert_eq!(codes_in_include(&inc), ["AB", "ab", "zz"]);
        let stored = HashMap::from([("ab".to_owned(), "Ab".to_owned())]);
        respell_include(&mut inc, &stored);
        assert_eq!(inc["concept"][0]["code"], "Ab");
        assert_eq!(inc["filter"][0]["value"], "Ab,zz");
        assert_eq!(inc["filter"][1]["value"], "AB");
    }
}
