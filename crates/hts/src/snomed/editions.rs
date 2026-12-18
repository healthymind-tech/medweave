//! SNOMED CT editions known by name: `(module id, name, short code)`, keyed
//! by the edition module of a version URI
//! (`http://snomed.info/sct/[module]/version/[date]`, `…/xsct/…` for an
//! unpublished release). Names as tx.fhir.org gives them, for the edition
//! named in unknown-code messages and the code system's name.

pub const EDITIONS: [(&str, &str, &str); 31] = [
    ("900000000000207008", "International Edition", "Intl"),
    ("31000003106", "Test Edition", "Test"),
    ("449081005", "International Spanish Edition", "es"),
    ("11000221109", "Argentinian Edition", "AR-es"),
    (
        "32506021000036107",
        "Australian Edition (with drug extension)",
        "AU+",
    ),
    ("11000234105", "Austrian Edition", "AT"),
    ("11000172109", "Belgian Edition", "BE"),
    ("20621000087109", "Canadian English Edition", "CA-en"),
    (
        "20611000087101",
        "Canadian Canadian French Edition",
        "CA-fr",
    ),
    ("554471000005108", "Danish Edition", "DK"),
    ("11000279109", "Czech Edition", "CZ"),
    ("11000181102", "Estonian Edition", "ET"),
    ("11000229106", "Finnish Edition", "FI"),
    ("11000274103", "German Edition", "DE"),
    ("1121000189102", "Indian Edition", "IN"),
    ("827022005", "IPS Terminology", "IPS"),
    ("11000220105", "Irish Edition", "IE"),
    ("11000146104", "Netherlands Edition", "NL"),
    ("21000210109", "New Zealand Edition", "NZ"),
    ("51000202101", "Norwegian Edition", "NO"),
    (
        "11000267109",
        "Republic of Korea Edition (South Korea)",
        "KR",
    ),
    ("900000001000122104", "Spanish National Edition", "ES-es"),
    ("45991000052106", "Swedish Edition", "SE"),
    ("2011000195101", "Swiss Edition", "CH"),
    ("83821000000107", "UK Edition", "UK"),
    ("999000021000000109", "UK Clinical Edition", "UK-Clinical"),
    ("5631000179106", "Uruguay Edition", "UY"),
    ("731000124108", "US Edition", "US"),
    ("21000325107", "Chilean Edition", "CL"),
    ("5991000124107", "US Edition (with ICD-10-CM maps)", "US+"),
    ("11010000107", "LOINC Module", "LOINC"),
];

/// The edition module of a version URI.
pub fn module_of(version: &str) -> Option<&str> {
    let rest = version
        .strip_prefix("http://snomed.info/sct/")
        .or_else(|| version.strip_prefix("http://snomed.info/xsct/"))?;
    let module = rest.split('/').next()?;
    (!module.is_empty() && module.bytes().all(|b| b.is_ascii_digit())).then_some(module)
}

/// The name of the edition `version` names (`Test Edition`).
pub fn edition_name(version: &str) -> Option<&'static str> {
    let m = module_of(version)?;
    EDITIONS
        .iter()
        .find(|(id, _, _)| *id == m)
        .map(|(_, n, _)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editions_are_named_from_the_version_uri() {
        assert_eq!(
            edition_name("http://snomed.info/xsct/31000003106/version/20250909"),
            Some("Test Edition")
        );
        assert_eq!(
            edition_name("http://snomed.info/sct/900000000000207008"),
            Some("International Edition")
        );
        assert_eq!(edition_name("20250909"), None);
    }
}
