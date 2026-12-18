//! XML conformance tests for the FHIR REST API.
//!
//! Tests XML content negotiation, request parsing, and response formatting.
//! These tests verify that the server correctly handles XML when the `xml`
//! feature is enabled.

#![cfg(feature = "xml")]

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Bytes;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::TestServer;
use helios_fhir::FhirVersion;
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_persistence::core::ResourceStorage;
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use helios_rest::ServerConfig;
use helios_rest::config::{MultitenancyConfig, TenantRoutingMode};
use serde_json::{Value, json};

const X_TENANT_ID: HeaderName = HeaderName::from_static("x-tenant-id");
const CONTENT_TYPE: HeaderName = HeaderName::from_static("content-type");
const ACCEPT: HeaderName = HeaderName::from_static("accept");

/// Creates a test server with XML support.
async fn create_test_server() -> (TestServer, Arc<SqliteBackend>) {
    let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("data"))
        .unwrap_or_else(|| PathBuf::from("data"));

    let backend_config = SqliteBackendConfig {
        data_dir: Some(data_dir),
        ..Default::default()
    };
    let backend = SqliteBackend::with_config(":memory:", backend_config)
        .expect("Failed to create SQLite backend");
    backend.init_schema().expect("Failed to init schema");
    let backend = Arc::new(backend);

    let config = ServerConfig {
        multitenancy: MultitenancyConfig {
            routing_mode: TenantRoutingMode::HeaderOnly,
            ..Default::default()
        },
        base_url: "http://localhost:8080".to_string(),
        default_tenant: "test-tenant".to_string(),
        ..ServerConfig::for_testing()
    };

    let state = helios_rest::AppState::new(Arc::clone(&backend), config);
    let app = helios_rest::routing::fhir_routes::create_routes(state);
    let server = TestServer::new(app).expect("Failed to create test server");

    (server, backend)
}

/// Gets the test tenant context.
fn test_tenant() -> TenantContext {
    TenantContext::new(
        TenantId::new("test-tenant"),
        TenantPermissions::full_access(),
    )
}

/// Seeds a patient for testing.
async fn seed_patient(backend: &SqliteBackend, id: &str, family: &str) {
    let tenant = test_tenant();
    let patient = json!({
        "resourceType": "Patient",
        "id": id,
        "name": [{"family": family}],
        "active": true
    });

    backend
        .create(&tenant, "Patient", patient, FhirVersion::R4)
        .await
        .expect("Failed to seed patient");
}

/// A minimal FHIR Patient in XML format.
fn patient_xml(family: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Patient xmlns="http://hl7.org/fhir">
  <name>
    <family value="{}"/>
  </name>
  <active value="true"/>
</Patient>"#,
        family
    )
}

/// A minimal FHIR Patient in XML format with an ID.
fn patient_xml_with_id(id: &str, family: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Patient xmlns="http://hl7.org/fhir">
  <id value="{}"/>
  <name>
    <family value="{}"/>
  </name>
  <active value="true"/>
</Patient>"#,
        id, family
    )
}

// =============================================================================
// Content Negotiation Tests
// =============================================================================

mod content_negotiation {
    use super::*;

    #[tokio::test]
    async fn test_accept_xml_returns_xml_content_type() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("application/fhir+xml"),
            "Content-Type should be XML, got: {}",
            ct
        );
    }

    #[tokio::test]
    async fn test_format_param_xml_overrides_accept() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        // Accept says JSON but _format says XML
        let response = server
            .get("/Patient/patient-1?_format=xml")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("application/fhir+xml"),
            "Content-Type should be XML (from _format), got: {}",
            ct
        );
    }

    #[tokio::test]
    async fn test_no_accept_defaults_to_json() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("json"),
            "Default Content-Type should be JSON, got: {}",
            ct
        );
    }

    #[tokio::test]
    async fn test_wildcard_accept_defaults_to_json() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("*/*"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("json"),
            "Wildcard Accept should default to JSON, got: {}",
            ct
        );
    }

    #[tokio::test]
    async fn test_format_param_application_fhir_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1?_format=application/fhir%2Bxml")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("application/fhir+xml"),
            "Content-Type should be XML, got: {}",
            ct
        );
    }
}

// =============================================================================
// Read XML Tests
// =============================================================================

mod read_xml {
    use super::*;

    #[tokio::test]
    async fn test_read_xml_returns_valid_fhir_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let body = response.text();
        assert!(
            body.contains("<Patient"),
            "XML should contain <Patient> element, got: {}",
            &body[..body.len().min(500)]
        );
        assert!(
            body.contains("http://hl7.org/fhir"),
            "XML should contain FHIR namespace, got: {}",
            &body[..body.len().min(500)]
        );
        assert!(
            body.contains("Smith"),
            "XML should contain patient family name, got: {}",
            &body[..body.len().min(500)]
        );
    }

    #[tokio::test]
    async fn test_read_xml_roundtrip_data_integrity() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        // Read as JSON to get baseline
        let json_response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .await;
        json_response.assert_status_ok();
        let json_body: Value = json_response.json();

        // Read as XML
        let xml_response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;
        xml_response.assert_status_ok();
        let xml_body = xml_response.text();

        // Verify key data is present in XML
        assert_eq!(json_body["resourceType"], "Patient");
        assert!(
            xml_body.contains("Smith"),
            "XML should contain the same family name as JSON"
        );
        assert!(
            xml_body.contains("patient-1") || xml_body.contains("Patient"),
            "XML should contain identifying information"
        );
    }

    #[tokio::test]
    async fn test_read_xml_includes_fhir_version_in_content_type() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("fhirVersion="),
            "Content-Type should include fhirVersion, got: {}",
            ct
        );
    }

    #[tokio::test]
    async fn test_read_xml_preserves_etag() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let etag = response.headers().get("etag");
        assert!(etag.is_some(), "XML response should have ETag header");

        let etag_value = etag.unwrap().to_str().unwrap();
        assert!(
            etag_value.starts_with("W/\""),
            "ETag should be weak: {}",
            etag_value
        );
    }

    #[tokio::test]
    async fn test_read_not_found_with_xml_accept() {
        let (server, _backend) = create_test_server().await;

        let response = server
            .get("/Patient/nonexistent")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        // Error responses are currently always JSON (RestError doesn't negotiate format)
        // This tests that at least the correct status code is returned
        response.assert_status(StatusCode::NOT_FOUND);
    }
}

// =============================================================================
// Create with XML Body Tests
// =============================================================================

mod create_xml {
    use super::*;

    #[tokio::test]
    async fn test_create_with_xml_body() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml("XmlCreated");

        let response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        response.assert_status(StatusCode::CREATED);

        // Should have Location header
        let location = response.headers().get("location");
        assert!(
            location.is_some(),
            "Create response should have Location header"
        );
    }

    #[tokio::test]
    async fn test_create_xml_read_back_json() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml("XmlToJson");

        let create_response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        create_response.assert_status(StatusCode::CREATED);

        // Extract the created resource's location
        let location = create_response
            .headers()
            .get("location")
            .expect("Should have Location")
            .to_str()
            .unwrap()
            .to_string();

        // Extract path from location URL
        let path = location
            .strip_prefix("http://localhost:8080")
            .unwrap_or(&location);

        // Read back as JSON
        let read_response = server
            .get(path)
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .await;

        read_response.assert_status_ok();

        let body: Value = read_response.json();
        assert_eq!(body["resourceType"], "Patient");
        assert_eq!(body["name"][0]["family"], "XmlToJson");
    }

    #[tokio::test]
    async fn test_create_xml_read_back_xml() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml("XmlRoundtrip");

        let create_response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        create_response.assert_status(StatusCode::CREATED);

        let location = create_response
            .headers()
            .get("location")
            .expect("Should have Location")
            .to_str()
            .unwrap()
            .to_string();

        let path = location
            .strip_prefix("http://localhost:8080")
            .unwrap_or(&location);

        // Read back as XML
        let read_response = server
            .get(path)
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        read_response.assert_status_ok();

        let xml_result = read_response.text();
        assert!(
            xml_result.contains("XmlRoundtrip"),
            "XML roundtrip should preserve family name, got: {}",
            &xml_result[..xml_result.len().min(500)]
        );
        assert!(
            xml_result.contains("<Patient"),
            "Should be a Patient XML element"
        );
    }

    #[tokio::test]
    async fn test_create_xml_invalid_body_returns_400() {
        let (server, _backend) = create_test_server().await;

        let invalid_xml = "<not-valid-xml><<<<";

        let response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(invalid_xml))
            .await;

        response.assert_status(StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_create_xml_response_format_matches_accept() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml("AcceptXml");

        // POST XML body but request XML response via Accept
        let response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .bytes(Bytes::from(xml_body))
            .await;

        response.assert_status(StatusCode::CREATED);

        let ct = response
            .headers()
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default();

        // The response body should be XML if Accept was set
        if ct.contains("xml") {
            let body = response.text();
            assert!(
                body.contains("<Patient") || body.contains("<OperationOutcome"),
                "XML response should contain FHIR resource"
            );
        }
    }
}

// =============================================================================
// Update with XML Body Tests
// =============================================================================

mod update_xml {
    use super::*;

    #[tokio::test]
    async fn test_update_with_xml_body() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let xml_body = patient_xml_with_id("patient-1", "UpdatedViaXml");

        let response = server
            .put("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        response.assert_status_ok();

        // Verify the update took effect
        let read_response = server
            .get("/Patient/patient-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .await;

        read_response.assert_status_ok();
        let body: Value = read_response.json();
        assert_eq!(body["name"][0]["family"], "UpdatedViaXml");
    }

    #[tokio::test]
    async fn test_upsert_with_xml_body() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml_with_id("xml-upsert-1", "UpsertXml");

        let response = server
            .put("/Patient/xml-upsert-1")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        response.assert_status(StatusCode::CREATED);
    }
}

// =============================================================================
// Patch Response Format Tests (#863)
// =============================================================================

/// `PATCH [type]/[id]` and `PATCH [type]?[criteria]` negotiate the response
/// format like every other write. The patch document stays JSON (RFC 6902 /
/// RFC 7386 / FHIRPath Patch carry no XML form); only the answer is negotiated.
mod patch_xml {
    use super::*;

    const JSON_PATCH: &str = "application/json-patch+json";
    const MERGE_PATCH: &str = "application/merge-patch+json";

    fn rename(family: &str) -> Value {
        json!([{ "op": "replace", "path": "/name/0/family", "value": family }])
    }

    /// A patch request carrying `body` in the patch format `content_type` names.
    fn patch_request(
        server: &TestServer,
        url: &str,
        content_type: &'static str,
        body: &Value,
    ) -> axum_test::TestRequest {
        server
            .patch(url)
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .bytes(Bytes::from(body.to_string()))
    }

    fn content_type_of(response: &axum_test::TestResponse) -> String {
        response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap()
            .to_string()
    }

    /// Reads the stored resource back as JSON: the patch must have been applied
    /// whatever format the answer was written in.
    async fn stored_family(server: &TestServer, id: &str) -> String {
        let response = server
            .get(&format!("/Patient/{id}"))
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .await;
        response.assert_status_ok();
        let body: Value = response.json();
        body["name"][0]["family"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn test_patch_accept_xml_returns_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient/patient-1",
            JSON_PATCH,
            &rename("PatchedXml"),
        )
        .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
        .await;

        response.assert_status_ok();

        let ct = content_type_of(&response);
        assert!(
            ct.starts_with("application/fhir+xml"),
            "XML body must not be labelled as JSON, got Content-Type: {ct}"
        );
        assert!(
            response.headers().get("etag").is_some(),
            "ETag is format-independent and must survive negotiation"
        );
        assert!(response.headers().get("last-modified").is_some());

        let body = response.text();
        assert!(
            body.trim_start().starts_with('<'),
            "body should be XML, got: {body}"
        );
        assert!(body.contains("<Patient"), "Should contain Patient element");
        assert!(
            body.contains("PatchedXml"),
            "XML should carry the patched value: {body}"
        );

        assert_eq!(stored_family(&server, "patient-1").await, "PatchedXml");
    }

    #[tokio::test]
    async fn test_patch_default_accept_returns_json() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient/patient-1",
            JSON_PATCH,
            &rename("PatchedJson"),
        )
        .await;

        response.assert_status_ok();
        assert_eq!(content_type_of(&response), "application/fhir+json");
        let body: Value = response.json();
        assert_eq!(body["resourceType"], "Patient");
        assert_eq!(body["name"][0]["family"], "PatchedJson");
    }

    #[tokio::test]
    async fn test_patch_explicit_accept_json_returns_json() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient/patient-1",
            JSON_PATCH,
            &rename("ExplicitJson"),
        )
        .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
        .await;

        response.assert_status_ok();
        assert_eq!(content_type_of(&response), "application/fhir+json");
        let body: Value = response.json();
        assert_eq!(body["name"][0]["family"], "ExplicitJson");
    }

    #[tokio::test]
    async fn test_patch_return_operation_outcome_accept_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient/patient-1",
            JSON_PATCH,
            &rename("OutcomeXml"),
        )
        .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
        .add_header(
            HeaderName::from_static("prefer"),
            HeaderValue::from_static("return=OperationOutcome"),
        )
        .await;

        response.assert_status_ok();
        let ct = content_type_of(&response);
        assert!(
            ct.starts_with("application/fhir+xml"),
            "XML body must not be labelled as JSON, got Content-Type: {ct}"
        );
        let body = response.text();
        assert!(
            body.contains("<OperationOutcome"),
            "should be an XML OperationOutcome: {body}"
        );
        assert_eq!(stored_family(&server, "patient-1").await, "OutcomeXml");
    }

    #[tokio::test]
    async fn test_patch_return_minimal_has_no_body_whatever_the_accept() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient/patient-1",
            JSON_PATCH,
            &rename("MinimalXml"),
        )
        .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
        .add_header(
            HeaderName::from_static("prefer"),
            HeaderValue::from_static("return=minimal"),
        )
        .await;

        response.assert_status_ok();
        assert!(response.text().is_empty(), "return=minimal has no body");
        assert!(response.headers().get("etag").is_some());
        assert_eq!(stored_family(&server, "patient-1").await, "MinimalXml");
    }

    #[tokio::test]
    async fn test_conditional_patch_accept_xml_returns_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;
        seed_patient(&backend, "patient-2", "Jones").await;

        let response = patch_request(
            &server,
            "/Patient?family=Smith",
            MERGE_PATCH,
            &json!({ "name": [{ "family": "CondPatchedXml" }] }),
        )
        .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
        .await;

        response.assert_status_ok();

        let ct = content_type_of(&response);
        assert!(
            ct.starts_with("application/fhir+xml"),
            "XML body must not be labelled as JSON, got Content-Type: {ct}"
        );
        assert!(response.headers().get("etag").is_some());

        let body = response.text();
        assert!(
            body.trim_start().starts_with('<'),
            "body should be XML, got: {body}"
        );
        assert!(body.contains("<Patient"), "Should contain Patient element");
        assert!(
            body.contains("CondPatchedXml"),
            "XML should carry the patched value: {body}"
        );

        assert_eq!(stored_family(&server, "patient-1").await, "CondPatchedXml");
        assert_eq!(stored_family(&server, "patient-2").await, "Jones");
    }

    #[tokio::test]
    async fn test_conditional_patch_default_accept_returns_json() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = patch_request(
            &server,
            "/Patient?family=Smith",
            MERGE_PATCH,
            &json!({ "active": false }),
        )
        .await;

        response.assert_status_ok();
        assert_eq!(content_type_of(&response), "application/fhir+json");
        let body: Value = response.json();
        assert_eq!(body["resourceType"], "Patient");
        assert_eq!(body["active"], false);
    }
}

// =============================================================================
// Search XML Tests
// =============================================================================

mod search_xml {
    use super::*;

    #[tokio::test]
    async fn test_search_returns_xml_bundle() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let body = response.text();
        assert!(
            body.contains("<Bundle") || body.contains("Bundle"),
            "Search response should contain a Bundle, got: {}",
            &body[..body.len().min(500)]
        );
    }

    #[tokio::test]
    async fn test_search_format_param_xml() {
        let (server, backend) = create_test_server().await;
        seed_patient(&backend, "patient-1", "Smith").await;

        let response = server
            .get("/Patient?_format=xml")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .await;

        response.assert_status_ok();

        let body = response.text();
        assert!(
            body.contains("<Bundle") || body.contains("<"),
            "Search response with _format=xml should be XML, got: {}",
            &body[..body.len().min(500)]
        );
    }
}

// =============================================================================
// Capabilities (Metadata) XML Tests
// =============================================================================

mod metadata_xml {
    use super::*;

    #[tokio::test]
    async fn test_metadata_xml() {
        let (server, _backend) = create_test_server().await;

        let response = server
            .get("/metadata")
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        response.assert_status_ok();

        let ct = response
            .headers()
            .get("content-type")
            .expect("Should have Content-Type")
            .to_str()
            .unwrap();
        assert!(
            ct.contains("xml"),
            "Metadata Content-Type should be XML, got: {}",
            ct
        );

        let body = response.text();
        assert!(
            body.contains("<CapabilityStatement") || body.contains("CapabilityStatement"),
            "Metadata should contain CapabilityStatement, got: {}",
            &body[..body.len().min(500)]
        );
    }
}

// =============================================================================
// Mixed Format Tests (cross-format interoperability)
// =============================================================================

mod mixed_format {
    use super::*;

    #[tokio::test]
    async fn test_create_json_read_xml() {
        let (server, _backend) = create_test_server().await;

        let patient = json!({
            "resourceType": "Patient",
            "name": [{"family": "JsonToXml"}],
            "active": true
        });

        let create_response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+json"),
            )
            .json(&patient)
            .await;

        create_response.assert_status(StatusCode::CREATED);

        let location = create_response
            .headers()
            .get("location")
            .expect("Should have Location")
            .to_str()
            .unwrap()
            .to_string();

        let path = location
            .strip_prefix("http://localhost:8080")
            .unwrap_or(&location);

        // Read back as XML
        let read_response = server
            .get(path)
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+xml"))
            .await;

        read_response.assert_status_ok();

        let xml = read_response.text();
        assert!(
            xml.contains("JsonToXml"),
            "XML should contain the family name"
        );
        assert!(xml.contains("<Patient"), "Should contain Patient element");
    }

    #[tokio::test]
    async fn test_create_xml_read_json_data_consistency() {
        let (server, _backend) = create_test_server().await;

        let xml_body = patient_xml("ConsistencyTest");

        let create_response = server
            .post("/Patient")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .bytes(Bytes::from(xml_body))
            .await;

        create_response.assert_status(StatusCode::CREATED);

        let location = create_response
            .headers()
            .get("location")
            .expect("Should have Location")
            .to_str()
            .unwrap()
            .to_string();

        let path = location
            .strip_prefix("http://localhost:8080")
            .unwrap_or(&location);

        // Read back as JSON
        let read_response = server
            .get(path)
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .await;

        read_response.assert_status_ok();

        let body: Value = read_response.json();
        assert_eq!(body["resourceType"], "Patient");
        assert_eq!(body["name"][0]["family"], "ConsistencyTest");
        assert_eq!(body["active"], true);
    }
}

// =============================================================================
// Lossless XML parsing (HL7 validator test cases patient-extension-bad*)
// =============================================================================

mod lossless_parsing {
    use super::*;

    /// `$validate` judges the XML as sent: an unknown element and an
    /// extension without a url are reported instead of vanishing in the
    /// typed model, and a value the model cannot hold is a validation issue,
    /// not a parse failure.
    #[tokio::test]
    async fn validate_sees_unknown_elements_and_bad_values() {
        let (server, _backend) = create_test_server().await;
        let xml = r#"<Patient xmlns="http://hl7.org/fhir">
              <extension><valueString value="no url"/></extension>
              <active value="yes"/>
              <bogus value="1"/>
            </Patient>"#;
        let response = server
            .post("/Patient/$validate")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .bytes(Bytes::from(xml))
            .await;
        response.assert_status_ok();
        let outcome: Value = response.json();
        let errors: Vec<String> = outcome["issue"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["severity"] == "error")
            .map(|i| i["expression"][0].as_str().unwrap_or_default().to_string())
            .collect();
        for expected in [
            "Patient.bogus",
            "Patient.active",
            "Patient.extension[0].url",
        ] {
            assert!(
                errors.iter().any(|e| e == expected),
                "{expected} not reported: {outcome:#}"
            );
        }
    }
}

// =============================================================================
// Element order (XML only)
// =============================================================================

mod element_order {
    use super::*;
    use helios_rest::config::ValidationConfig;

    const MISORDERED: &str = r#"<Patient xmlns="http://hl7.org/fhir">
  <gender value="male"/>
  <name><given value="J"/><family value="Doe"/></name>
</Patient>"#;

    async fn validate(server: &TestServer, content_type: &'static str, body: String) -> Value {
        let response = server
            .post("/Patient/$validate")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .bytes(Bytes::from(body))
            .await;
        response.assert_status_ok();
        response.json()
    }

    /// `(severity, code, expression, text)` of the out-of-order issues.
    fn order_issues(outcome: &Value) -> Vec<(String, String, String, String)> {
        outcome["issue"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| {
                i["details"]["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("is out of order"))
            })
            .map(|i| {
                let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
                (
                    s(&i["severity"]),
                    s(&i["code"]),
                    s(&i["expression"][0]),
                    s(&i["details"]["text"]),
                )
            })
            .collect()
    }

    /// The HL7 validator's issues for the same document: one per misplaced
    /// child, error, `invalid`, naming the definition that orders it.
    #[tokio::test]
    async fn validate_reports_xml_elements_out_of_order() {
        let (server, _backend) = create_test_server().await;
        let outcome = validate(&server, "application/fhir+xml", MISORDERED.to_string()).await;
        assert_eq!(
            order_issues(&outcome),
            [
                (
                    "error".into(),
                    "invalid".into(),
                    "Patient.name[0]".into(),
                    "As specified by profile http://hl7.org/fhir/StructureDefinition/Patient|4.0.1, \
                     Element 'name' is out of order (found after gender)"
                        .into()
                ),
                (
                    "error".into(),
                    "invalid".into(),
                    "Patient.name[0].family".into(),
                    "As specified by profile http://hl7.org/fhir/StructureDefinition/HumanName|4.0.1, \
                     Element 'family' is out of order (found after given)"
                        .into()
                ),
            ],
            "{outcome:#}"
        );
        // The same content as JSON: JSON has no element order.
        let json =
            r#"{"resourceType":"Patient","gender":"male","name":[{"given":["J"],"family":"Doe"}]}"#;
        let outcome = validate(&server, "application/fhir+json", json.to_string()).await;
        assert!(order_issues(&outcome).is_empty(), "{outcome:#}");
    }

    /// Wrapped in the operation's `Parameters`, the issues are the
    /// resource's, with paths rooted at it.
    #[tokio::test]
    async fn validate_roots_wrapped_resource_issues_at_the_resource() {
        let (server, _backend) = create_test_server().await;
        let body = format!(
            r#"<Parameters xmlns="http://hl7.org/fhir"><parameter><name value="resource"/><resource>{}</resource></parameter></Parameters>"#,
            MISORDERED.replace(r#" xmlns="http://hl7.org/fhir""#, "")
        );
        let outcome = validate(&server, "application/fhir+xml", body).await;
        let paths: Vec<String> = order_issues(&outcome)
            .into_iter()
            .map(|(_, _, path, _)| path)
            .collect();
        assert_eq!(
            paths,
            ["Patient.name[0]", "Patient.name[0].family"],
            "{outcome:#}"
        );
    }

    /// Real-world XML in the canonical order: the spec's own examples
    /// report no order issue.
    #[tokio::test]
    async fn spec_examples_in_xml_have_no_order_issue() {
        let (server, _backend) = create_test_server().await;
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fhir/tests/data/xml/R4");
        if !dir.is_dir() {
            return; // corpus not checked out
        }
        let mut validated = 0;
        for name in [
            "patient-example(example).xml",
            "patient-example-f201-roel(f201).xml",
            "observation-example-bloodpressure(blood-pressure).xml",
            "bundle-transaction(bundle-transaction).xml",
            "medicationrequest0301(medrx0301).xml",
        ] {
            let xml = std::fs::read_to_string(dir.join(name)).unwrap();
            let resource_type = xml
                .split('<')
                .find_map(|t| {
                    let tag = t.split([' ', '>', '/']).next()?;
                    (tag.starts_with(|c: char| c.is_ascii_uppercase())).then(|| tag.to_string())
                })
                .unwrap();
            let response = server
                .post(&format!("/{resource_type}/$validate"))
                .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
                .add_header(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/fhir+xml"),
                )
                .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
                .bytes(Bytes::from(xml))
                .await;
            response.assert_status_ok();
            let outcome: Value = response.json();
            assert!(order_issues(&outcome).is_empty(), "{name}: {outcome:#}");
            validated += 1;
        }
        assert_eq!(validated, 5);
    }

    async fn server_in(mode: &str) -> TestServer {
        server_with(mode, "error").await
    }

    /// A server with `HFS_VALIDATION_MODE=mode` and
    /// `HFS_VALIDATION_XML_ELEMENT_ORDER=order`.
    async fn server_with(mode: &str, order: &str) -> TestServer {
        let backend = SqliteBackend::with_config(":memory:", SqliteBackendConfig::default())
            .expect("Failed to create SQLite backend");
        backend.init_schema().expect("Failed to init schema");
        let config = ServerConfig {
            multitenancy: MultitenancyConfig {
                routing_mode: TenantRoutingMode::HeaderOnly,
                ..Default::default()
            },
            base_url: "http://localhost:8080".to_string(),
            default_tenant: "test-tenant".to_string(),
            validation: ValidationConfig {
                mode: mode.to_string(),
                xml_element_order: order.to_string(),
                ..Default::default()
            },
            ..ServerConfig::for_testing()
        };
        let state = helios_rest::AppState::new(Arc::new(backend), config);
        TestServer::new(helios_rest::routing::fhir_routes::create_routes(state))
            .expect("Failed to create test server")
    }

    const MISORDERED_P1: &str = r#"<Patient xmlns="http://hl7.org/fhir"><id value="p1"/><gender value="male"/><active value="true"/></Patient>"#;

    async fn write(server: &TestServer, put: bool, xml: &'static str) -> axum_test::TestResponse {
        let request = if put {
            server.put("/Patient/p1")
        } else {
            server.post("/Patient")
        };
        request
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml"),
            )
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .bytes(Bytes::from(xml))
            .await
    }

    /// Under `enforce` an XML body with children out of order is refused
    /// like any other error, with the issue in the outcome; in order it is
    /// stored. `log` and `off` store both.
    #[tokio::test]
    async fn enforce_refuses_xml_writes_out_of_order() {
        const ORDERED_P1: &str = r#"<Patient xmlns="http://hl7.org/fhir"><id value="p1"/><active value="true"/><gender value="male"/></Patient>"#;
        let server = server_in("enforce").await;
        for put in [false, true] {
            let response = write(&server, put, MISORDERED_P1).await;
            response.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
            let outcome: Value = response.json();
            assert_eq!(
                order_issues(&outcome)
                    .into_iter()
                    .map(|(_, _, path, _)| path)
                    .collect::<Vec<_>>(),
                ["Patient.active"],
                "{outcome:#}"
            );
            let response = write(&server, put, ORDERED_P1).await;
            assert!(response.status_code().is_success(), "{}", response.text());
        }
        for mode in ["log", "off"] {
            let server = server_in(mode).await;
            write(&server, false, MISORDERED_P1)
                .await
                .assert_status(StatusCode::CREATED);
        }
    }

    /// `HFS_VALIDATION_XML_ELEMENT_ORDER` under `enforce`: `error` refuses a
    /// misordered XML write (422) and `$validate` reports errors; `warning`
    /// stores it and `$validate` reports the same issues as warnings; `off`
    /// stores it and reports nothing.
    #[tokio::test]
    async fn xml_element_order_setting_under_enforce() {
        for (order, status, severity) in [
            ("error", StatusCode::UNPROCESSABLE_ENTITY, Some("error")),
            ("warning", StatusCode::CREATED, Some("warning")),
            ("off", StatusCode::CREATED, None),
        ] {
            let server = server_with("enforce", order).await;
            let response = write(&server, false, MISORDERED_P1).await;
            response.assert_status(status);
            if status == StatusCode::CREATED {
                // Stored as sent, order aside.
                let stored: Value = response.json();
                assert_eq!(stored["gender"], "male", "{order}: {stored:#}");
                assert_eq!(stored["active"], true, "{order}: {stored:#}");
                // An update goes the same way: created by PUT, then a new
                // version.
                for expected in [StatusCode::CREATED, StatusCode::OK] {
                    write(&server, true, MISORDERED_P1)
                        .await
                        .assert_status(expected);
                }
            } else {
                let outcome: Value = response.json();
                assert_eq!(order_issues(&outcome).len(), 1, "{order}: {outcome:#}");
            }

            let outcome = validate(&server, "application/fhir+xml", MISORDERED.to_string()).await;
            let issues = order_issues(&outcome);
            match severity {
                Some(severity) => {
                    let paths: Vec<&str> = issues.iter().map(|i| i.2.as_str()).collect();
                    assert_eq!(
                        paths,
                        ["Patient.name[0]", "Patient.name[0].family"],
                        "{order}: {outcome:#}"
                    );
                    assert!(
                        issues.iter().all(|i| i.0 == severity && i.1 == "invalid"),
                        "{order}: {outcome:#}"
                    );
                }
                None => assert!(issues.is_empty(), "{order}: {outcome:#}"),
            }
        }
    }

    /// `warning` under `log` stores the write too (nothing changes there).
    #[tokio::test]
    async fn xml_element_order_warning_under_log() {
        let server = server_with("log", "warning").await;
        write(&server, false, MISORDERED_P1)
            .await
            .assert_status(StatusCode::CREATED);
    }

    /// R5: the official test case `list-wrong-order`, read with the R5
    /// definitions the media type names.
    #[cfg(feature = "R5")]
    #[tokio::test]
    async fn r5_list_wrong_order() {
        let (server, _backend) = create_test_server().await;
        let xml = r#"<List xmlns="http://hl7.org/fhir">
  <id value="val1"/>
  <mode value="changes"/>
  <status value="current"/>
</List>"#;
        let response = server
            .post("/List/$validate")
            .add_header(X_TENANT_ID, HeaderValue::from_static("test-tenant"))
            .add_header(
                CONTENT_TYPE,
                HeaderValue::from_static("application/fhir+xml; fhirVersion=5.0"),
            )
            .add_header(ACCEPT, HeaderValue::from_static("application/fhir+json"))
            .bytes(Bytes::from(xml))
            .await;
        response.assert_status_ok();
        let outcome: Value = response.json();
        assert_eq!(
            order_issues(&outcome),
            [(
                "error".into(),
                "invalid".into(),
                "List.status".into(),
                "As specified by profile http://hl7.org/fhir/StructureDefinition/List|5.0.0, \
                 Element 'status' is out of order (found after mode)"
                    .into()
            )],
            "{outcome:#}"
        );
    }
}
