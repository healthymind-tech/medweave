//! `$validate` operation handlers.
//!
//! Implements the FHIR [Resource-validate operation](https://hl7.org/fhir/OperationDefinition/Resource-validate):
//!
//! - `POST [base]/[type]/$validate` — validate the body (a raw resource or
//!   a `Parameters` wrapper carrying `resource`/`mode`/`profile` parts)
//! - `GET  [base]/[type]/[id]/$validate` — validate the **stored** resource
//! - `POST [base]/[type]/[id]/$validate` — validate the body in the context
//!   of the addressed instance (update semantics)
//!
//! Per the operation definition, validation **always returns `200 OK`**
//! with an `OperationOutcome` — an invalid resource is a successful
//! validation with error issues. Non-200 responses are reserved for
//! malformed requests (unknown type, missing body, bad `Parameters`,
//! `mode=profile` without a profile).
//!
//! `mode=delete` performs no content validation (no referential-integrity
//! checking yet) and reports the all-clear outcome.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use helios_persistence::core::ResourceStorage;
use serde::Deserialize;
use serde_json::Value;
use tracing::debug;

use crate::error::{RestError, RestResult};
use crate::extractors::{FhirResource, FhirVersionExtractor, TenantExtractor};
use crate::middleware::content_type::negotiate_format;
use crate::responses::format_resource_response;
use crate::responses::operation_outcome::{IssueType, OperationOutcomeBuilder};
use crate::state::AppState;
use crate::validation::validation_outcome;
use helios_fhir_validator::ValidationError;

/// Query-string fallbacks for the operation inputs (GET, or POST without a
/// `Parameters` wrapper).
#[derive(Debug, Default, Deserialize)]
pub struct ValidateQuery {
    mode: Option<String>,
    profile: Option<String>,
}

/// The operation inputs after unwrapping body/query.
struct ValidateInputs {
    resource: Option<Value>,
    mode: ValidateMode,
    profiles: Vec<String>,
    /// The index of the `Parameters.parameter` the resource came from, when
    /// the body was the operation's wrapper.
    resource_part: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ValidateMode {
    General,
    Create,
    Update,
    Delete,
    Profile,
}

impl ValidateMode {
    fn parse(raw: Option<&str>) -> Result<Self, RestError> {
        match raw {
            None => Ok(ValidateMode::General),
            Some("create") => Ok(ValidateMode::Create),
            Some("update") => Ok(ValidateMode::Update),
            Some("delete") => Ok(ValidateMode::Delete),
            Some("profile") => Ok(ValidateMode::Profile),
            Some(other) => Err(RestError::BadRequest {
                message: format!(
                    "Invalid $validate mode '{other}' (expected create | update | delete | profile)"
                ),
            }),
        }
    }
}

/// Whether a `Parameters` body is the operation's input wrapper rather than
/// the resource to validate. Outside `Parameters/$validate` it always is.
/// On `Parameters/$validate` the body is only a wrapper when it carries a
/// `resource` part holding a `Parameters` resource; anything else — a
/// Parameters resource with ordinary parts, or one whose `resource` part
/// holds e.g. a Patient — is itself what the client wants validated.
fn is_operation_wrapper(body: &Value, resource_type: Option<&str>) -> bool {
    if body.get("resourceType").and_then(Value::as_str) != Some("Parameters") {
        return false;
    }
    if resource_type != Some("Parameters") {
        return true;
    }
    body.get("parameter")
        .and_then(Value::as_array)
        .is_some_and(|params| {
            params.iter().any(|p| {
                p.get("name").and_then(Value::as_str) == Some("resource")
                    && p.pointer("/resource/resourceType").and_then(Value::as_str)
                        == Some("Parameters")
            })
        })
}

/// Unwrap the request body: either a raw resource, or a `Parameters`
/// carrying `resource` / `mode` / `profile` parts. Query parameters fill in
/// whatever the body did not provide. `resource_type` is the type the
/// request addresses (see [`is_operation_wrapper`]).
fn unwrap_inputs(
    body: Option<Value>,
    query: &ValidateQuery,
    resource_type: Option<&str>,
) -> Result<ValidateInputs, RestError> {
    let mut resource = None;
    let mut resource_part = None;
    let mut mode_raw: Option<String> = None;
    let mut profiles: Vec<String> = Vec::new();

    if let Some(body) = body {
        if is_operation_wrapper(&body, resource_type) {
            for (index, param) in body
                .get("parameter")
                .and_then(Value::as_array)
                .map(|a| a.as_slice())
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                match param.get("name").and_then(Value::as_str) {
                    Some("resource") => {
                        resource = param.get("resource").cloned();
                        resource_part = Some(index);
                    }
                    Some("mode") => {
                        mode_raw = param
                            .get("valueCode")
                            .or_else(|| param.get("valueString"))
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                    Some("profile") => {
                        if let Some(p) = param
                            .get("valueUri")
                            .or_else(|| param.get("valueCanonical"))
                            .or_else(|| param.get("valueString"))
                            .and_then(Value::as_str)
                        {
                            profiles.push(p.to_string());
                        }
                    }
                    _ => {}
                }
            }
        } else {
            resource = Some(body);
        }
    }

    if mode_raw.is_none() {
        mode_raw = query.mode.clone();
    }
    if let Some(p) = &query.profile
        && !profiles.iter().any(|existing| existing == p)
    {
        profiles.push(p.clone());
    }

    let mode = ValidateMode::parse(mode_raw.as_deref())?;
    if mode == ValidateMode::Profile && profiles.is_empty() {
        return Err(RestError::BadRequest {
            message: "$validate mode=profile requires a profile parameter".to_string(),
        });
    }

    Ok(ValidateInputs {
        resource,
        mode,
        profiles,
        resource_part,
    })
}

/// The issues of reading an XML body ([`FhirResource`]'s second field) that
/// concern the resource being validated, with paths rooted at it: those
/// inside the wrapper's `resource` part when the body was a `Parameters`
/// wrapper (the wrapper's own are not the resource's), else all of them.
fn xml_issues_of_resource(
    issues: Vec<ValidationError>,
    inputs: &ValidateInputs,
) -> Vec<ValidationError> {
    let Some(part) = inputs.resource_part else {
        return issues;
    };
    let Some(root) = inputs
        .resource
        .as_ref()
        .and_then(|r| r.get("resourceType"))
        .and_then(Value::as_str)
    else {
        return Vec::new();
    };
    let prefix = format!("Parameters.parameter.{part}.resource");
    issues
        .into_iter()
        .filter_map(|mut issue| {
            let rest = issue.path.strip_prefix(&prefix)?;
            if !rest.is_empty() && !rest.starts_with('.') {
                return None;
            }
            issue.path = format!("{root}{rest}");
            Some(issue)
        })
        .collect()
}

/// Shared tail: run validation and shape the 200 OperationOutcome response.
///
/// `xml_issues` are the problems reading an XML body found (elements out of
/// order), already rooted at the resource: reported before the validator's.
async fn respond<S>(
    state: &AppState<S>,
    fhir_version: helios_fhir::FhirVersion,
    inputs: ValidateInputs,
    xml_issues: Vec<ValidationError>,
    resource_type: &str,
    tenant_id: &str,
    req_headers: &HeaderMap,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync,
{
    let negotiated = negotiate_format(req_headers, None);

    // Delete validation: no content checks yet (no referential integrity).
    if inputs.mode == ValidateMode::Delete {
        let outcome = OperationOutcomeBuilder::new()
            .information(
                IssueType::Informational,
                "Delete validation not performed: no checks configured",
            )
            .build();
        return format_resource_response(
            StatusCode::OK,
            HeaderMap::new(),
            &outcome,
            negotiated.format,
        );
    }

    let Some(resource) = inputs.resource else {
        return Err(RestError::BadRequest {
            message: "$validate requires a resource (in the body or as the 'resource' parameter)"
                .to_string(),
        });
    };

    // The resource must be of the addressed type.
    if let Some(body_type) = resource.get("resourceType").and_then(Value::as_str)
        && body_type != resource_type
    {
        return Err(RestError::BadRequest {
            message: format!(
                "Resource type in body ({body_type}) does not match URL ({resource_type})"
            ),
        });
    }

    let validated = state
        .validation()
        .validate_resource(fhir_version, &resource, inputs.profiles, Some(tenant_id))
        .await;
    let issues: Vec<ValidationError> = state
        .validation()
        .xml_parse_issues(xml_issues)
        .into_iter()
        .chain(validated)
        .collect();

    debug!(
        resource_type = %resource_type,
        issue_count = issues.len(),
        "$validate completed"
    );

    let outcome = validation_outcome(&issues);
    format_resource_response(
        StatusCode::OK,
        HeaderMap::new(),
        &outcome,
        negotiated.format,
    )
}

/// `POST [base]/[type]/$validate`
pub async fn validate_type_handler<S>(
    State(state): State<AppState<S>>,
    Path(resource_type): Path<String>,
    tenant: TenantExtractor,
    version: FhirVersionExtractor,
    Query(query): Query<ValidateQuery>,
    req_headers: HeaderMap,
    FhirResource(body, xml_issues): FhirResource,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync,
{
    let inputs = unwrap_inputs(Some(body), &query, Some(&resource_type))?;
    let xml_issues = xml_issues_of_resource(xml_issues, &inputs);
    respond(
        &state,
        version.storage_version_or(state.config().default_fhir_version),
        inputs,
        xml_issues,
        &resource_type,
        tenant.tenant_id(),
        &req_headers,
    )
    .await
}

/// `GET [base]/[type]/[id]/$validate` — validate the stored resource.
pub async fn validate_instance_get_handler<S>(
    State(state): State<AppState<S>>,
    Path((resource_type, id)): Path<(String, String)>,
    tenant: TenantExtractor,
    version: FhirVersionExtractor,
    Query(query): Query<ValidateQuery>,
    req_headers: HeaderMap,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync,
{
    let stored = state
        .storage()
        .read(tenant.context(), &resource_type, &id)
        .await?
        .ok_or_else(|| RestError::NotFound {
            resource_type: resource_type.clone(),
            id: id.clone(),
        })?;

    let mut inputs = unwrap_inputs(None, &query, Some(&resource_type))?;
    inputs.resource = Some(stored.content().clone());
    respond(
        &state,
        version.storage_version_or(state.config().default_fhir_version),
        inputs,
        Vec::new(),
        &resource_type,
        tenant.tenant_id(),
        &req_headers,
    )
    .await
}

/// `POST [base]/[type]/[id]/$validate` — validate the body in the context
/// of the addressed instance (update semantics).
pub async fn validate_instance_post_handler<S>(
    State(state): State<AppState<S>>,
    Path((resource_type, _id)): Path<(String, String)>,
    tenant: TenantExtractor,
    version: FhirVersionExtractor,
    Query(query): Query<ValidateQuery>,
    req_headers: HeaderMap,
    FhirResource(body, xml_issues): FhirResource,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync,
{
    let inputs = unwrap_inputs(Some(body), &query, Some(&resource_type))?;
    let xml_issues = xml_issues_of_resource(xml_issues, &inputs);
    respond(
        &state,
        version.storage_version_or(state.config().default_fhir_version),
        inputs,
        xml_issues,
        &resource_type,
        tenant.tenant_id(),
        &req_headers,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inputs(body: Value, resource_type: &str) -> ValidateInputs {
        unwrap_inputs(Some(body), &ValidateQuery::default(), Some(resource_type)).unwrap()
    }

    #[test]
    fn parameters_wrapper_is_unwrapped_for_other_types() {
        let body = json!({"resourceType": "Parameters", "parameter": [
            {"name": "resource", "resource": {"resourceType": "Patient"}},
            {"name": "profile", "valueUri": "http://example.org/p"}]});
        let got = inputs(body, "Patient");
        assert_eq!(got.resource.unwrap()["resourceType"], "Patient");
        assert_eq!(got.profiles, vec!["http://example.org/p".to_string()]);
    }

    #[test]
    fn a_parameters_resource_is_validated_as_itself() {
        // Parameters/$validate with ordinary parts: the body is the resource.
        let body = json!({"resourceType": "Parameters", "parameter": [
            {"name": "attachment", "valueAttachment": {"contentType": "text/plain"}}]});
        let got = inputs(body.clone(), "Parameters");
        assert_eq!(got.resource.unwrap(), body);
        // ... also when a part named `resource` holds some other resource.
        let body = json!({"resourceType": "Parameters", "parameter": [
            {"name": "resource", "resource": {"resourceType": "Patient"}}]});
        let got = inputs(body.clone(), "Parameters");
        assert_eq!(got.resource.unwrap(), body);
        // An empty Parameters is a resource too.
        let body = json!({"resourceType": "Parameters"});
        assert_eq!(inputs(body.clone(), "Parameters").resource.unwrap(), body);
    }

    #[test]
    fn xml_issues_are_rooted_at_the_unwrapped_resource() {
        use helios_fhir_validator::ErrorKind;
        let issue =
            |path: &str| ValidationError::new(ErrorKind::ElementOrder, path.into(), "m".into());
        let body = json!({"resourceType": "Parameters", "parameter": [
            {"name": "mode", "valueCode": "create"},
            {"name": "resource", "resource": {"resourceType": "Patient"}}]});
        let wrapped = inputs(body, "Patient");
        let got = xml_issues_of_resource(
            vec![
                issue("Parameters.parameter.1.resource.name.0"),
                issue("Parameters.parameter.1.resource"),
                issue("Parameters.parameter.0.valueCode"),
                issue("Parameters.parameter.1.resourceX"),
            ],
            &wrapped,
        );
        let paths: Vec<_> = got.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(paths, ["Patient.name.0", "Patient"]);
        // An unwrapped body keeps every issue as it is.
        let raw = inputs(json!({"resourceType": "Patient"}), "Patient");
        let got = xml_issues_of_resource(vec![issue("Patient.name.0")], &raw);
        assert_eq!(got[0].path, "Patient.name.0");
    }

    #[test]
    fn parameters_wrapping_a_parameters_resource_is_unwrapped() {
        let inner =
            json!({"resourceType": "Parameters", "parameter": [{"name": "x", "valueString": "y"}]});
        let body = json!({"resourceType": "Parameters", "parameter": [
            {"name": "resource", "resource": inner.clone()},
            {"name": "mode", "valueCode": "create"}]});
        let got = inputs(body, "Parameters");
        assert_eq!(got.resource.unwrap(), inner);
        assert_eq!(got.mode, ValidateMode::Create);
    }
}
