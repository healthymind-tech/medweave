//! LOINC part-property filters that name the part instead of coding it.
//!
//! The LOINC FHIR CodeSystem (<https://loinc.org/fhir/>) types the axis and
//! part-link properties (`COMPONENT`, `SCALE_TYP`, `CLASS`, `document-kind`,
//! `rad-modality-type`, …) as `Coding`: their values are part codes, and HTS
//! stores them so (see [`crate::import::loinc_csv`]). ValueSets in the field
//! use both spellings:
//!
//! * `SCALE_TYP = LP32888-7` (NHI CI `loinc-report-type`) — the part code;
//! * `SCALE_TYP = DOC` (US Core `us-core-documentreference-type`) — the
//!   `Loinc.csv` column value, i.e. the part's name, in any case.
//!
//! tx.fhir.org and the HL7 validator accept both. A filter value on a part
//! property that is not itself a part code therefore also matches the parts
//! whose display or a designation (the importer stores `PartName` and
//! `PartDisplayName` as designations) equals it case-insensitively. The
//! backends call [`wants_name_lookup`] and resolve the names with one query
//! per (system, value), memoised here until the next terminology write.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// The LOINC code system.
pub const LOINC_URL: &str = "http://loinc.org";

/// `true` for the LOINC properties whose values are parts (`Coding`).
pub fn is_part_property(property: &str) -> bool {
    matches!(
        property,
        "COMPONENT"
            | "PROPERTY"
            | "TIME_ASPCT"
            | "SYSTEM"
            | "SCALE_TYP"
            | "METHOD_TYP"
            | "CLASS"
            | "category"
            | "super-system"
            | "system-core"
            | "time-core"
            | "time-modifier"
            | "challenge"
            | "adjustment"
            | "count"
    ) || property.starts_with("analyte")
        || property.starts_with("document-")
        || property.starts_with("rad-")
}

/// Whether a `regex` filter on `property` is about part names: the stored value
/// is the part's code, the pattern (`COMPONENT regex .*Glucose.*`) its name.
pub fn names_parts(system_url: &str, property: &str) -> bool {
    crate::tx_resources::bare(system_url) == LOINC_URL && is_part_property(property)
}

/// `true` for a LOINC part code (`LP` + digits + `-` + check digit).
pub fn is_part_code(value: &str) -> bool {
    let Some((num, check)) = value.strip_prefix("LP").and_then(|r| r.split_once('-')) else {
        return false;
    };
    !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
        && check.len() == 1
        && check.bytes().all(|b| b.is_ascii_digit())
}

/// `true` when a filter `value` on LOINC `property` should also match the
/// parts it names.
pub fn wants_name_lookup(property: &str, value: &str) -> bool {
    is_part_property(property) && !value.trim().is_empty() && !is_part_code(value.trim())
}

type Cache = Mutex<HashMap<(String, String), Vec<String>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn key(system_id: &str, value: &str) -> (String, String) {
    (system_id.to_string(), value.trim().to_lowercase())
}

/// The part codes `value` was resolved to in `system_id`, if memoised.
pub fn cached(system_id: &str, value: &str) -> Option<Vec<String>> {
    cache().lock().ok()?.get(&key(system_id, value)).cloned()
}

/// Memoises the part codes `value` names in `system_id`.
pub fn remember(system_id: &str, value: &str, codes: &[String]) {
    if let Ok(mut c) = cache().lock() {
        // Bounded: a pathological client cannot grow it without limit.
        if c.len() > 10_000 {
            c.clear();
        }
        c.insert(key(system_id, value), codes.to_vec());
    }
}

/// Forgets every memoised resolution (any terminology write may change
/// part names).
pub fn clear() {
    if let Ok(mut c) = cache().lock() {
        c.clear();
    }
}

/// `value` followed by the part codes it names, without duplicates.
pub fn with_codes(value: &str, codes: Vec<String>) -> Vec<String> {
    let mut out = vec![value.to_string()];
    for c in codes {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

/// The values of the LOINC `CLASSTYPE` property and their names.
pub const CLASSTYPES: &[(&str, &str)] = &[
    ("1", "Laboratory class"),
    ("2", "Clinical class"),
    ("3", "Claims attachment"),
    ("4", "Surveys"),
];

/// The values of the `Loinc.csv` columns whose values are a closed list, as
/// stored.
const CLOSED_VALUES: &[(&str, &[&str])] = &[
    ("ORDER_OBS", &["Order", "Observation", "Both", "Subset"]),
    ("STATUS", &["ACTIVE", "TRIAL", "DISCOURAGED", "DEPRECATED"]),
    ("PanelType", &["Panel", "Convenience group", "Organizer"]),
    ("UNITSREQUIRED", &["Y", "N"]),
];

/// A LOINC filter value as stored: a `CLASSTYPE` may be named
/// (`Claims attachment` is `3`), and the closed lists of `Loinc.csv` values
/// (`ORDER_OBS`, `STATUS`, …) match in any case, as tx.fhir.org matches
/// them. Rewrites the value of an `=` / `in` / `!=` / `not-in` filter.
pub fn canonical_values(system_url: &str, f: &mut serde_json::Value) {
    if crate::tx_resources::bare(system_url) != LOINC_URL
        || !matches!(
            f["op"].as_str().unwrap_or_default(),
            "=" | "in" | "!=" | "not-in"
        )
    {
        return;
    }
    let property = f["property"].as_str().unwrap_or_default().to_string();
    let canonical = |v: &str| -> String {
        let v = v.trim();
        if property == "CLASSTYPE" {
            return CLASSTYPES
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(v))
                .map_or(v, |(n, _)| n)
                .to_string();
        }
        CLOSED_VALUES
            .iter()
            .find(|(p, _)| *p == property)
            .and_then(|(_, values)| values.iter().find(|x| x.eq_ignore_ascii_case(v)))
            .map_or(v, |x| x)
            .to_string()
    };
    if property != "CLASSTYPE" && !CLOSED_VALUES.iter().any(|(p, _)| *p == property) {
        return;
    }
    let value = f["value"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(canonical)
        .collect::<Vec<_>>()
        .join(",");
    f["value"] = value.into();
}

/// A LOINC answer-list filter that needs the stored links before the
/// evaluators can read it (see [`answer_list_filter`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListLinks {
    /// The codes whose `property` values are wanted.
    pub codes: Vec<String>,
    /// `answer-list` (a term's answer lists) or `LIST` (the lists an answer
    /// is in).
    pub property: &'static str,
}

/// The value no LOINC code has: an answer-list filter that names no list.
const NO_LIST: &str = "-";

/// The LOINC answer-list filters, as the HL7 terminology tests define them
/// (and tx.fhir.org answers them):
///
/// * `answers-for = X` (or `in`): the answers of the answer list X, or of the
///   answer lists of the term X. The answers are stored with their lists as
///   `LIST`; a term with its lists as `answer-list`.
/// * `answer-list = LA…` (or `in`): the answer lists the answer is in (the
///   inverse of `answers-for`). A value that is not an answer code keeps the
///   term property `answer-list` (the terms that use the list).
///
/// Rewrites `f` into a filter the evaluators read and returns the links to
/// resolve into its value ([`resolve_list_links`]), or `None` for any other
/// filter.
pub fn answer_list_filter(system_url: &str, f: &mut serde_json::Value) -> Option<ListLinks> {
    if crate::tx_resources::bare(system_url) != LOINC_URL {
        return None;
    }
    let property = f["property"].as_str().unwrap_or_default();
    let op = f["op"].as_str().unwrap_or_default();
    if !matches!(op, "=" | "in") {
        return None;
    }
    let codes: Vec<String> = f["value"]
        .as_str()
        .unwrap_or_default()
        .split(',')
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect();
    match property {
        "answers-for" => {
            f["property"] = "LIST".into();
            f["op"] = "in".into();
            Some(ListLinks {
                codes,
                property: "answer-list",
            })
        }
        "answer-list" if !codes.is_empty() && codes.iter().all(|c| c.starts_with("LA")) => {
            f["property"] = "concept".into();
            f["op"] = "in".into();
            Some(ListLinks {
                codes,
                property: "LIST",
            })
        }
        _ => None,
    }
}

/// The value of a filter [`answer_list_filter`] rewrote, given the stored
/// `links.property` values of `links.codes`.
pub fn resolve_list_links(links: &ListLinks, found: Vec<String>) -> String {
    let mut out: Vec<String> = Vec::new();
    if links.property == "answer-list" {
        // An answer list code names its own answers.
        out.extend(links.codes.iter().cloned());
    }
    for v in found {
        if !out.contains(&v) {
            out.push(v);
        }
    }
    if out.is_empty() {
        out.push(NO_LIST.to_string());
    }
    out.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_values_match_in_any_case_and_classtypes_by_name() {
        let mut f = serde_json::json!({"property": "ORDER_OBS", "op": "in", "value": "order,BOTH"});
        canonical_values(LOINC_URL, &mut f);
        assert_eq!(f["value"], "Order,Both");
        let mut f = serde_json::json!({"property": "CLASSTYPE", "op": "in", "value": "Claims attachment,Surveys"});
        canonical_values(LOINC_URL, &mut f);
        assert_eq!(f["value"], "3,4");
        let mut f = serde_json::json!({"property": "COMPONENT", "op": "=", "value": "glucose"});
        canonical_values(LOINC_URL, &mut f);
        assert_eq!(f["value"], "glucose");
    }

    #[test]
    fn answer_list_filters_read_the_list_links() {
        let mut f = serde_json::json!({"property": "answers-for", "op": "=", "value": "LL361-7"});
        let links = answer_list_filter(LOINC_URL, &mut f).unwrap();
        assert_eq!(
            (f["property"].as_str(), f["op"].as_str()),
            (Some("LIST"), Some("in"))
        );
        assert_eq!(links.property, "answer-list");
        assert_eq!(resolve_list_links(&links, vec![]), "LL361-7");
        let mut f = serde_json::json!({"property": "answers-for", "op": "=", "value": "100002-5"});
        let links = answer_list_filter(LOINC_URL, &mut f).unwrap();
        assert_eq!(
            resolve_list_links(&links, vec!["LL1-1".into(), "LL1-1".into()]),
            "100002-5,LL1-1"
        );

        let mut f = serde_json::json!({"property": "answer-list", "op": "=", "value": "LA9040-2"});
        let links = answer_list_filter(LOINC_URL, &mut f).unwrap();
        assert_eq!(f["property"], "concept");
        assert_eq!(links.property, "LIST");
        assert_eq!(resolve_list_links(&links, vec![]), NO_LIST);
        // a list code: the terms that use it (the stored term property)
        let mut f = serde_json::json!({"property": "answer-list", "op": "=", "value": "LL361-7"});
        assert!(answer_list_filter(LOINC_URL, &mut f).is_none());
        let mut f = serde_json::json!({"property": "answers-for", "op": "=", "value": "LL361-7"});
        assert!(answer_list_filter("http://x", &mut f).is_none());
    }

    #[test]
    fn part_codes_are_recognised() {
        assert!(is_part_code("LP32888-7"));
        assert!(is_part_code("LP7057-5"));
        assert!(!is_part_code("LP32888"));
        assert!(!is_part_code("DOC"));
        assert!(!is_part_code("34133-9"));
        assert!(!is_part_code("LP12-34"));
    }

    #[test]
    fn only_part_properties_with_names_need_a_lookup() {
        assert!(wants_name_lookup("SCALE_TYP", "DOC"));
        assert!(wants_name_lookup("CLASS", "DOC.ONTOLOGY"));
        assert!(wants_name_lookup("document-kind", "Note"));
        assert!(wants_name_lookup("rad-modality-type", "CT"));
        assert!(!wants_name_lookup("SCALE_TYP", "LP32888-7"));
        assert!(!wants_name_lookup("STATUS", "ACTIVE"));
        assert!(!wants_name_lookup("CLASSTYPE", "2"));
        assert!(!wants_name_lookup("SCALE_TYP", " "));
    }

    #[test]
    fn memo_is_case_insensitive_and_clearable() {
        // The memo is process-global and the backends' write hooks call
        // `clear()`, so other tests running in parallel can empty it between
        // `remember` and `cached`. Check the normalisation directly, and retry
        // the round trip instead of assuming nothing ran in between.
        assert_eq!(
            key("loinc-test-memo", " DOC "),
            key("loinc-test-memo", "doc")
        );
        let found = (0..50).any(|_| {
            remember("loinc-test-memo", "Doc", &["LP32888-7".to_string()]);
            cached("loinc-test-memo", " DOC ") == Some(vec!["LP32888-7".to_string()])
        });
        assert!(
            found,
            "a remembered value must be readable case-insensitively"
        );
        assert_eq!(
            with_codes("DOC", vec!["LP1-1".into(), "LP1-1".into()]),
            vec!["DOC".to_string(), "LP1-1".to_string()]
        );
        clear();
        assert_eq!(cached("loinc-test-memo", "doc"), None);
    }
}
