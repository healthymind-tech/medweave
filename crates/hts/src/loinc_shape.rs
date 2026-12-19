//! How LOINC is presented: the shapes tx.fhir.org (the reference the HL7
//! terminology tests are written against) gives LOINC answers, kept here so
//! the shared operations only call small hooks.
//!
//! * a concept's `status` in an expansion is its `STATUS` (`DISCOURAGED`, …);
//! * the implicit value sets `http://loinc.org/vs` and `http://loinc.org/vs/LP…`
//!   carry their url, and draw on LOINC (`system-version` is theirs);
//! * `$lookup` reports the LOINC properties as LOINC defines them
//!   ([`lookup_properties`]).

use serde_json::{Value, json};

use crate::loinc_filters::LOINC_URL;

/// `properties` plus `STATUS` when the status of a LOINC concept is wanted.
pub(crate) fn with_status_property(system: &str, properties: &[String]) -> Vec<String> {
    let mut out = properties.to_vec();
    if system == LOINC_URL
        && properties.iter().any(|p| p == "status")
        && !properties.iter().any(|p| p == "STATUS")
    {
        out.push("STATUS".into());
    }
    out
}

/// The `STATUS` of a LOINC concept from its property rows, removing the row
/// when only `status` was asked for ([`with_status_property`]).
pub(crate) fn take_status(
    system: &str,
    properties: &[String],
    rows: &mut Vec<(String, String)>,
) -> Option<String> {
    if system != LOINC_URL {
        return None;
    }
    let status = rows
        .iter()
        .find(|(code, _)| code == "STATUS")
        .map(|(_, v)| v.clone());
    if !properties.iter().any(|p| p == "STATUS") {
        rows.retain(|(code, _)| code != "STATUS");
    }
    status
}

/// The concept property that holds a concept's status: LOINC's `STATUS`.
pub(crate) fn status_property(system: &str) -> &'static str {
    if crate::tx_resources::bare(system) == LOINC_URL {
        "STATUS"
    } else {
        "status"
    }
}

/// Whether the status of a concept of `system` is what makes it inactive
/// (LOINC: DISCOURAGED, DEPRECATED), so a warning names the status alone.
pub(crate) fn status_means_inactive(system: &str) -> bool {
    crate::tx_resources::bare(system) == LOINC_URL
}

/// `http://loinc.org` for a LOINC implicit value set url.
pub(crate) fn implicit_vs_system(url: &str) -> Option<&'static str> {
    crate::implicit_vs::parse_implicit_vs_url(url)
        .filter(|(system, _)| system == LOINC_URL)
        .map(|_| LOINC_URL)
}

/// The metadata of a LOINC implicit value set's expansion.
pub(crate) fn implicit_vs_metadata(url: &str, response: &mut Value) {
    if implicit_vs_system(url).is_none() {
        return;
    }
    response["url"] = json!(url);
    response["status"] = json!("active");
}

/// A LOINC code's display in another language does not bring its English
/// display along as a designation unless designations were asked for
/// (`includeDesignations`, `designation`): tx.fhir.org lists none then.
pub(crate) fn drop_unasked_designations(
    contains: &mut [crate::types::ExpansionContains],
    designations_asked: bool,
) {
    if designations_asked {
        return;
    }
    for c in contains.iter_mut() {
        if c.system == LOINC_URL {
            c.designations.clear();
        }
        drop_unasked_designations(&mut c.contains, false);
    }
}

/// Whether a LOINC designation of this use is a display of the concept: its
/// names (`LONG_COMMON_NAME`, `SHORTNAME`, a translation's
/// `LinguisticVariantDisplayName`, a part's `PartName` and `DisplayName`
/// (`Blood` for `Bld`)), not the consumer name (tx.fhir.org does not accept
/// a consumer name as a display).
pub(crate) fn is_display_use(use_system: Option<&str>, use_code: &str) -> bool {
    use_system == Some(LOINC_URL)
        && matches!(
            use_code,
            "LONG_COMMON_NAME"
                | "SHORTNAME"
                | "LinguisticVariantDisplayName"
                | "PartName"
                | "DisplayName"
        )
}

/// The properties of a LOINC concept in `$lookup`, as LOINC's FHIR
/// CodeSystem defines them: a part link (`COMPONENT`, `SCALE_TYP`, …) is the
/// part's code (`valueCode`), `CLASS` is the class name (the part link to the
/// class is left out when the name is there), and `CLASSTYPE` is described
/// (`3` "Claims attachment").
pub(crate) fn lookup_properties(system: &str, properties: &mut Vec<crate::types::PropertyValue>) {
    if crate::tx_resources::bare(system) != LOINC_URL {
        return;
    }
    let class_named = properties
        .iter()
        .any(|p| p.code == "CLASS" && p.value_type != "coding");
    properties.retain(|p| !(class_named && p.code == "CLASS" && p.value_type == "coding"));
    for p in properties.iter_mut() {
        if p.value_type == "coding" {
            p.value_type = "code".into();
        }
        if p.code == "CLASSTYPE" && p.description.is_none() {
            p.description = crate::loinc_filters::CLASSTYPES
                .iter()
                .find(|(digit, _)| *digit == p.value)
                .map(|(_, label)| (*label).to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loinc_status_is_its_status_property() {
        let asked = vec!["status".to_string()];
        assert_eq!(
            with_status_property(LOINC_URL, &asked),
            vec!["status".to_string(), "STATUS".to_string()]
        );
        assert_eq!(with_status_property("http://x", &asked), asked);
        let mut rows = vec![("STATUS".to_string(), "DISCOURAGED".to_string())];
        assert_eq!(
            take_status(LOINC_URL, &asked, &mut rows).as_deref(),
            Some("DISCOURAGED")
        );
        assert!(rows.is_empty());
    }

    #[test]
    fn lookup_properties_are_shaped_as_loinc_defines_them() {
        use crate::types::PropertyValue;
        let prop = |code: &str, ty: &str, value: &str| PropertyValue {
            code: code.into(),
            value_type: ty.into(),
            value: value.into(),
            description: None,
        };
        let mut props = vec![
            prop("CLASS", "string", "CHEM"),
            prop("CLASS", "coding", "LP7786-9"),
            prop("COMPONENT", "coding", "LP14635-4"),
            prop("CLASSTYPE", "string", "3"),
        ];
        lookup_properties(LOINC_URL, &mut props);
        assert_eq!(props.len(), 3);
        assert_eq!(props[0].value, "CHEM");
        assert_eq!(props[1].value_type, "code");
        assert_eq!(props[2].description.as_deref(), Some("Claims attachment"));

        let mut other = vec![prop("COMPONENT", "coding", "X")];
        lookup_properties("http://example.org", &mut other);
        assert_eq!(other[0].value_type, "coding");
    }

    #[test]
    fn loinc_names_are_displays() {
        assert!(is_display_use(Some(LOINC_URL), "LONG_COMMON_NAME"));
        assert!(is_display_use(Some(LOINC_URL), "SHORTNAME"));
        assert!(!is_display_use(Some(LOINC_URL), "ConsumerName"));
        assert!(is_display_use(Some(LOINC_URL), "DisplayName"));
        assert!(!is_display_use(None, "SHORTNAME"));
    }

    #[test]
    fn designations_only_when_asked() {
        use crate::types::{ExpansionContains, ExpansionContainsDesignation};
        let designation = ExpansionContainsDesignation {
            language: Some("en-US".into()),
            use_system: None,
            use_code: Some("preferredForLanguage".into()),
            value: "Glucose".into(),
            extensions: vec![],
        };
        let mut contains: Vec<ExpansionContains> = [LOINC_URL, "http://example.org"]
            .into_iter()
            .map(|system| ExpansionContains {
                system: system.into(),
                code: "c".into(),
                ..Default::default()
            })
            .collect();
        for c in &mut contains {
            c.designations.push(designation.clone());
        }
        drop_unasked_designations(&mut contains, true);
        assert!(contains.iter().all(|c| c.designations.len() == 1));
        drop_unasked_designations(&mut contains, false);
        assert!(contains[0].designations.is_empty());
        assert_eq!(contains[1].designations.len(), 1);
    }

    #[test]
    fn implicit_value_sets() {
        assert_eq!(
            implicit_vs_system("http://loinc.org/vs/LP100039-9"),
            Some(LOINC_URL)
        );
        assert_eq!(implicit_vs_system("http://loinc.org/vs"), Some(LOINC_URL));
        assert_eq!(implicit_vs_system("http://snomed.info/sct?fhir_vs"), None);
        let mut r = json!({"resourceType": "ValueSet"});
        implicit_vs_metadata("http://loinc.org/vs/LP100039-9", &mut r);
        assert_eq!(r["url"], "http://loinc.org/vs/LP100039-9");
    }
}
