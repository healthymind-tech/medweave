//! The stored Questionnaires a QuestionnaireResponse is validated against
//! (`helios_fhir_validator::questionnaire`).
//!
//! Looked up by canonical URL in the request's tenant for every response, so
//! a Questionnaire that was just stored, changed or deleted counts at once,
//! on every instance of a cluster.

use async_trait::async_trait;
use helios_fhir::FhirVersion;
use helios_persistence::core::SearchProvider;
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use helios_persistence::types::{
    SearchParamType, SearchParameter, SearchPrefix, SearchQuery, SearchValue,
};
use serde_json::Value;
use std::cmp::Ordering;
use std::sync::Arc;

/// The most Questionnaires with one URL that are looked through for the
/// version asked for.
const MAX_VERSIONS: u32 = 200;

/// Finds stored Questionnaires, whatever the storage backend.
#[async_trait]
pub trait StoredQuestionnaires: Send + Sync {
    /// The tenant's Questionnaires with this `url`.
    async fn with_url(
        &self,
        tenant: &str,
        version: FhirVersion,
        url: &str,
    ) -> Result<Vec<Value>, String>;
}

/// [`StoredQuestionnaires`] over the server's storage.
pub struct FromStorage<S>(pub Arc<S>);

#[async_trait]
impl<S: SearchProvider + Send + Sync + 'static> StoredQuestionnaires for FromStorage<S> {
    async fn with_url(
        &self,
        tenant: &str,
        version: FhirVersion,
        url: &str,
    ) -> Result<Vec<Value>, String> {
        let tenant = TenantContext::new(TenantId::new(tenant), TenantPermissions::full_access());
        let query = SearchQuery::new("Questionnaire")
            .with_parameter(SearchParameter {
                name: "url".to_string(),
                param_type: SearchParamType::Uri,
                values: vec![SearchValue::new(SearchPrefix::Eq, url)],
                ..Default::default()
            })
            .with_count(MAX_VERSIONS);
        let found = self
            .0
            .search(&tenant, &query)
            .await
            .map_err(|e| e.to_string())?;
        Ok(found
            .resources
            .items
            .into_iter()
            .filter(|r| r.fhir_version() == version)
            .map(|r| r.content().clone())
            .collect())
    }
}

/// The Questionnaires of one request's tenant.
pub(crate) struct ForTenant<'a> {
    pub store: Arc<dyn StoredQuestionnaires>,
    /// `None` when the endpoint does not validate against stored definitions.
    pub tenant: Option<&'a str>,
    pub version: FhirVersion,
}

#[async_trait]
impl helios_fhir_validator::QuestionnaireSource for ForTenant<'_> {
    async fn questionnaire(&self, canonical: &str) -> Result<Option<Value>, String> {
        let Some(tenant) = self.tenant else {
            return Ok(None);
        };
        // A fragment would name something inside the Questionnaire.
        let canonical = canonical.split('#').next().unwrap_or_default();
        let (url, version) = match canonical.split_once('|') {
            Some((url, version)) => (url, Some(version)),
            None => (canonical, None),
        };
        let found = self.store.with_url(tenant, self.version, url).await?;
        Ok(pick(found, url, version))
    }
}

/// The Questionnaire with this version, or the latest one.
fn pick(found: Vec<Value>, url: &str, version: Option<&str>) -> Option<Value> {
    let text = |q: &Value, key: &str| q.get(key).and_then(Value::as_str).map(str::to_string);
    found
        .into_iter()
        .filter(|q| text(q, "url").as_deref() == Some(url))
        .filter(|q| version.is_none() || text(q, "version").as_deref() == version)
        .max_by(|a, b| {
            let version = |q| text(q, "version").unwrap_or_default();
            let updated = |q: &Value| {
                q.pointer("/meta/lastUpdated")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            compare_versions(&version(a), &version(b)).then_with(|| updated(a).cmp(&updated(b)))
        })
}

/// Versions part by part, numbers by value: 1.10 is later than 1.9.
fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |v: &str| -> Vec<(u64, String)> {
        v.split(['.', '-'])
            .map(|p| match p.parse() {
                Ok(n) => (n, String::new()),
                Err(_) => (0, p.to_string()),
            })
            .collect()
    };
    parts(a).cmp(&parts(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_named_version_or_the_latest_is_used() {
        let all = || {
            ["1.9", "1.10", "1.2"]
                .map(|v| json!({"resourceType": "Questionnaire", "url": "http://q", "version": v}))
                .to_vec()
        };
        let version = |v| pick(all(), "http://q", v).map(|q| q["version"].clone());
        assert_eq!(version(None), Some(json!("1.10")));
        assert_eq!(version(Some("1.2")), Some(json!("1.2")));
        assert_eq!(version(Some("3")), None);
        assert_eq!(pick(all(), "http://other", None), None);
    }
}
