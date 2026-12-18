//! Implicit SNOMED CT value sets named by edition
//! (`http://snomed.info/sct/<module>[/version/<date>]?fhir_vs…`).

use super::SNOMED_URL;
use crate::error::HtsError;
use crate::state::AppState;
use crate::traits::TerminologyBackend;

/// Whether `url` is an implicit SNOMED CT value set, named by system or by
/// edition.
pub fn is_implicit_url(url: &str) -> bool {
    url.starts_with(SNOMED_URL) && url.contains("?fhir_vs")
}

/// `(the same value set named by system, the edition URI)` for an implicit
/// value set named by edition; `None` for any other url.
pub fn by_edition(url: &str) -> Option<(String, String)> {
    let (base, query) = url.split_once("?fhir_vs")?;
    let rest = base.strip_prefix(SNOMED_URL)?.strip_prefix('/')?;
    let (module, version) = match rest.split_once("/version/") {
        Some((m, v)) => (m, Some(v)),
        None => (rest, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(module) || version.is_some_and(|v| !digits(v)) {
        return None;
    }
    Some((format!("{SNOMED_URL}?fhir_vs{query}"), base.to_string()))
}

/// The url to expand for `url`: an implicit value set named by edition is
/// the one named by system, when the edition (and version, when named) is
/// the one the server expands SNOMED CT with; one of another edition is not
/// found rather than answered from the wrong edition.
pub async fn resolve<B: TerminologyBackend>(
    state: &AppState<B>,
    url: Option<String>,
) -> Result<Option<String>, HtsError> {
    let Some((generic, edition)) = url.as_deref().and_then(by_edition) else {
        return Ok(url);
    };
    let ctx = helios_persistence::tenant::TenantContext::system();
    let stored = crate::traits::CodeSystemOperations::search(
        state.backend(),
        &ctx,
        crate::types::ResourceSearchQuery {
            url: Some(SNOMED_URL.to_string()),
            ..Default::default()
        },
    )
    .await?;
    let mut versions: Vec<String> = stored
        .iter()
        .filter_map(|cs| cs["version"].as_str())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
        .collect();
    versions.sort();
    versions.dedup();
    // `http://snomed.info/sct/X` names the edition whether its versions are
    // spelled `sct` or `xsct`.
    let tail = |s: &str| {
        s.strip_prefix("http://snomed.info/xsct/")
            .or_else(|| s.strip_prefix("http://snomed.info/sct/"))
            .map(str::to_string)
    };
    let want = tail(&edition).unwrap_or_default();
    let of_edition =
        |v: &str| tail(v).is_some_and(|h| h == want || h.starts_with(&format!("{want}/version/")));
    // The value set named by system is expanded with the edition the server
    // holds; it is this one only when every stored version is of it (and,
    // when a version is named, that version is the latest).
    let latest = versions.iter().filter(|v| of_edition(v)).max().cloned();
    let answers = match &latest {
        Some(l) => {
            versions.iter().all(|v| of_edition(v))
                && (!edition.contains("/version/") || tail(l).as_deref() == Some(want.as_str()))
        }
        None => false,
    };
    if !answers {
        return Err(HtsError::NotFound(format!(
            "A definition for the value Set '{}' could not be found: the SNOMED CT edition {edition} is not the one this server expands",
            url.unwrap_or_default()
        )));
    }
    Ok(Some(generic))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edition_urls_name_the_system_value_set() {
        assert_eq!(
            by_edition("http://snomed.info/sct/31000003106/version/20250909?fhir_vs=isa/16763008"),
            Some((
                "http://snomed.info/sct?fhir_vs=isa/16763008".into(),
                "http://snomed.info/sct/31000003106/version/20250909".into()
            ))
        );
        assert_eq!(
            by_edition("http://snomed.info/sct?fhir_vs=isa/16763008"),
            None
        );
        assert_eq!(by_edition("http://snomed.info/sct/abc?fhir_vs"), None);
        assert!(is_implicit_url("http://snomed.info/sct/1?fhir_vs"));
    }
}
