//! FHIR resource extractor.
//!
//! Extracts and validates FHIR resources from request bodies.

use axum::{
    body::Bytes,
    extract::{FromRequest, Request},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::Value;

use crate::error::RestError;
use crate::fhir_types::is_valid_resource_type;

/// Axum extractor for FHIR resources.
///
/// Extracts a FHIR resource from the request body, validating that
/// it has a resourceType field.
///
/// The second field holds what only an XML body can get wrong, which the
/// JSON form no longer shows: children out of the order the definitions
/// give ([`helios_fhir_validator::ErrorKind::ElementOrder`], paths into the
/// body as read). Always empty for JSON. Handlers that validate the body
/// hand these to validation, which reports them with its own issues.
///
/// # Example
///
/// ```rust,ignore
/// use helios_rest::extractors::FhirResource;
///
/// async fn create_handler(FhirResource(resource, _xml_issues): FhirResource) {
///     println!("Resource type: {}", resource["resourceType"]);
/// }
/// ```
#[derive(Debug)]
pub struct FhirResource(pub Value, pub Vec<helios_fhir_validator::ValidationError>);

impl FhirResource {
    /// Returns the resource type.
    pub fn resource_type(&self) -> Option<&str> {
        self.0.get("resourceType").and_then(|v| v.as_str())
    }

    /// Returns the resource ID if present.
    pub fn id(&self) -> Option<&str> {
        self.0.get("id").and_then(|v| v.as_str())
    }

    /// Consumes the extractor and returns the inner Value.
    pub fn into_inner(self) -> Value {
        self.0
    }

    /// Returns a reference to the inner Value.
    pub fn inner(&self) -> &Value {
        &self.0
    }
}

/// The server's default FHIR version, put in every request's extensions
/// (see `create_app_with_config`): the release an XML body without a
/// `fhirVersion` media-type parameter is read as.
#[derive(Debug, Clone, Copy)]
pub struct DefaultFhirVersion(pub helios_fhir::FhirVersion);

/// Error type for FHIR resource extraction failures.
#[derive(Debug)]
pub enum FhirResourceRejection {
    /// JSON parsing failed.
    InvalidJson(String),
    /// Request body exceeds the configured size limit.
    PayloadTooLarge(String),
    /// Missing resourceType field.
    MissingResourceType,
    /// Unsupported content type.
    UnsupportedMediaType(String),
    /// Invalid or unknown resource type.
    InvalidResourceType(String),
}

impl IntoResponse for FhirResourceRejection {
    fn into_response(self) -> Response {
        let error = match self {
            FhirResourceRejection::InvalidJson(msg) => RestError::BadRequest {
                message: format!("Invalid JSON: {}", msg),
            },
            FhirResourceRejection::PayloadTooLarge(msg) => {
                RestError::PayloadTooLarge { message: msg }
            }
            FhirResourceRejection::MissingResourceType => RestError::BadRequest {
                message: "Resource must contain resourceType".to_string(),
            },
            FhirResourceRejection::UnsupportedMediaType(ct) => {
                RestError::UnsupportedMediaType { content_type: ct }
            }
            FhirResourceRejection::InvalidResourceType(rt) => RestError::BadRequest {
                message: format!("Unknown or unsupported resource type: {}", rt),
            },
        };
        error.into_response()
    }
}

impl<S> FromRequest<S> for FhirResource
where
    S: Send + Sync,
{
    type Rejection = FhirResourceRejection;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        // The release an XML body is read as: the media type's
        // `fhirVersion`, else the endpoint's release, else the server
        // default (R4 when none was configured).
        #[cfg(feature = "xml")]
        let xml_version = {
            let endpoint_default = req
                .extensions()
                .get::<helios_endpoints::ResolvedEndpoint>()
                .and_then(|r| crate::endpoint::fhir_version_of(r.endpoint.spec.fhir_version));
            crate::endpoint::pin_to_endpoint(
                crate::middleware::content_type::get_content_type_fhir_version(req.headers()),
                endpoint_default,
            )
            .or(endpoint_default)
            .or_else(|| req.extensions().get::<DefaultFhirVersion>().map(|d| d.0))
            .unwrap_or_default()
        };
        // Check content type (must own the string before moving req)
        let content_type = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json")
            .to_string();

        // Extract body bytes. A length-limit rejection must keep its 413
        // status instead of collapsing into a generic 400 "invalid JSON".
        let bytes = Bytes::from_request(req, state).await.map_err(|e| {
            if e.status() == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
                FhirResourceRejection::PayloadTooLarge(e.body_text())
            } else {
                FhirResourceRejection::InvalidJson(e.body_text())
            }
        })?;

        // Parse body based on content type
        #[allow(unused_mut)]
        let mut xml_issues = Vec::new();
        let value: Value = if content_type.contains("xml") {
            #[cfg(feature = "xml")]
            {
                let xml_str = std::str::from_utf8(&bytes)
                    .map_err(|e| FhirResourceRejection::InvalidJson(e.to_string()))?;
                let read = crate::responses::format::read_xml_body(xml_str, xml_version)
                    .map_err(FhirResourceRejection::InvalidJson)?;
                xml_issues = read.issues;
                read.resource
            }
            #[cfg(not(feature = "xml"))]
            {
                return Err(FhirResourceRejection::UnsupportedMediaType(
                    content_type.to_string(),
                ));
            }
        } else if content_type.contains("json") || content_type == "application/json" {
            serde_json::from_slice(&bytes)
                .map_err(|e| FhirResourceRejection::InvalidJson(e.to_string()))?
        } else {
            return Err(FhirResourceRejection::UnsupportedMediaType(
                content_type.to_string(),
            ));
        };

        // Validate resourceType is present
        let resource_type = value
            .get("resourceType")
            .and_then(|v| v.as_str())
            .ok_or(FhirResourceRejection::MissingResourceType)?;

        // Validate resource type is known
        if !is_valid_resource_type(resource_type) {
            return Err(FhirResourceRejection::InvalidResourceType(
                resource_type.to_string(),
            ));
        }

        Ok(FhirResource(value, xml_issues))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resource_type() {
        let resource = FhirResource(
            serde_json::json!({
                "resourceType": "Patient",
                "id": "123"
            }),
            Vec::new(),
        );

        assert_eq!(resource.resource_type(), Some("Patient"));
        assert_eq!(resource.id(), Some("123"));
    }

    /// An XML body is read with the definitions of the server's release:
    /// an R5 `Composition.subject` repeats, an R4 one does not (official
    /// test case `bundle-local-refs`, R5: "subject is not array").
    #[cfg(all(feature = "xml", feature = "R5"))]
    #[tokio::test]
    async fn xml_bodies_are_read_with_the_server_release() {
        use helios_fhir::FhirVersion;
        let xml = r#"<Composition xmlns="http://hl7.org/fhir">
            <status value="final"/><subject><reference value="Patient/p"/></subject>
        </Composition>"#;
        let read = |version: Option<FhirVersion>, content_type: &'static str| async move {
            let mut request = Request::builder()
                .header(header::CONTENT_TYPE, content_type)
                .body(axum::body::Body::from(xml))
                .unwrap();
            if let Some(v) = version {
                request.extensions_mut().insert(DefaultFhirVersion(v));
            }
            FhirResource::from_request(request, &()).await.unwrap().0
        };
        let r5 = read(Some(FhirVersion::R5), "application/fhir+xml").await;
        assert!(r5["subject"].is_array(), "{r5}");
        let r4 = read(Some(FhirVersion::R4), "application/fhir+xml").await;
        assert!(r4["subject"].is_object(), "{r4}");
        // The media type's fhirVersion wins over the server default.
        let r5 = read(
            Some(FhirVersion::R4),
            "application/fhir+xml; fhirVersion=5.0",
        )
        .await;
        assert!(r5["subject"].is_array(), "{r5}");
    }

    /// An XML body's children out of order come with the resource; the
    /// same content as JSON has no order to get wrong.
    #[cfg(all(feature = "xml", feature = "R4"))]
    #[tokio::test]
    async fn xml_order_issues_come_with_the_resource() {
        let extract = |body: &'static str, content_type: &'static str| async move {
            let request = Request::builder()
                .header(header::CONTENT_TYPE, content_type)
                .body(axum::body::Body::from(body))
                .unwrap();
            FhirResource::from_request(request, &()).await.unwrap()
        };
        let FhirResource(resource, issues) = extract(
            r#"<Patient xmlns="http://hl7.org/fhir"><gender value="male"/><name><family value="D"/></name></Patient>"#,
            "application/fhir+xml",
        )
        .await;
        assert_eq!(resource["name"][0]["family"], "D");
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert_eq!(issues[0].path, "Patient.name.0");
        assert_eq!(
            issues[0].message,
            "As specified by profile http://hl7.org/fhir/StructureDefinition/Patient|4.0.1, \
             Element 'name' is out of order (found after gender)"
        );
        let FhirResource(_, issues) = extract(
            r#"{"resourceType":"Patient","gender":"male","name":[{"family":"D"}]}"#,
            "application/fhir+json",
        )
        .await;
        assert!(issues.is_empty());
    }

    #[test]
    fn test_into_inner() {
        let value = serde_json::json!({"resourceType": "Patient"});
        let resource = FhirResource(value.clone(), Vec::new());
        assert_eq!(resource.into_inner(), value);
    }
}
