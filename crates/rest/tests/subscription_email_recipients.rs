//! The fail-closed email recipient domains (upstream #3327): with
//! `HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS` unset every email
//! Subscription is refused, and with it set only the listed domains are
//! accepted. The REST layer refuses such a write before it is stored, with a
//! `422` that names the setting, so the writer sees why instead of a stored
//! Subscription that never delivers. A Subscription written `off` is not
//! judged, so a refused one can still be switched off.
#![cfg(all(feature = "subscriptions", feature = "R4"))]

use std::path::PathBuf;
use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum_test::{TestResponse, TestServer};
use chrono::Utc;
use helios_fhir::FhirVersion;
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_persistence::core::ResourceStorage;
use helios_persistence::tenant::TenantId;
use helios_rest::{AppState, ServerConfig};
use helios_subscriptions::config::{SmtpEncryption, SmtpSettings};
use helios_subscriptions::{
    ResourceEvent, ResourceEventType, SubscriptionConfig, SubscriptionEngine,
    SubscriptionWriteObserver,
};
use serde_json::{Value, json};

/// `ServerConfig::for_testing().default_tenant`.
const TENANT: &str = "test-tenant";
const TOPIC_URL: &str = "http://example.org/topics/encounter-start";

fn topic() -> Value {
    json!({
        "resourceType": "Basic", "id": "topic-1",
        "code": {"coding": [{"system": "http://hl7.org/fhir/fhir-types", "code": "SubscriptionTopic"}]},
        "extension": [{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-SubscriptionTopic.url",
            "valueUri": TOPIC_URL
        }, {
            "url": "http://hl7.org/fhir/4.3/StructureDefinition/extension-SubscriptionTopic.resourceTrigger",
            "extension": [
                {"url": "resource", "valueUri": "http://hl7.org/fhir/StructureDefinition/Encounter"},
                {"url": "supportedInteraction", "valueCode": "create"}
            ]
        }]
    })
}

/// An R4 backport email Subscription to `to`.
fn email_subscription(status: &str, to: &str) -> Value {
    json!({
        "resourceType": "Subscription", "status": status,
        "reason": "notify the ward",
        "criteria": TOPIC_URL,
        "channel": {"type": "email", "endpoint": format!("mailto:{to}"), "payload": "application/fhir+json"}
    })
}

/// A server whose email channel may send to `allowed`
/// (`HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS`).
async fn server(allowed: &[&str]) -> TestServer {
    let data_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("data"));
    let backend = Arc::new(
        SqliteBackend::with_config(
            ":memory:",
            SqliteBackendConfig {
                data_dir,
                ..Default::default()
            },
        )
        .unwrap(),
    );
    backend.init_schema().unwrap();
    let engine = Arc::new(
        SubscriptionEngine::new(
            SubscriptionConfig {
                supported_channel_types: vec!["email".to_string()],
                smtp: Some(SmtpSettings {
                    host: "localhost".into(),
                    port: 25,
                    username: None,
                    password: None,
                    encryption: SmtpEncryption::None,
                    from_address: "hfs@hospital.example".into(),
                    allow_from_override: false,
                    default_subject: None,
                    timeout_secs: 5,
                    allowed_recipient_domains: allowed.iter().map(|d| d.to_string()).collect(),
                }),
                ..Default::default()
            },
            "https://public.example/fhir".to_string(),
        )
        .with_status_store(Arc::clone(&backend) as Arc<dyn ResourceStorage>),
    );
    engine
        .on_resource_event(ResourceEvent {
            tenant_id: TenantId::new(TENANT),
            fhir_version: FhirVersion::R4,
            resource_type: "Basic".to_string(),
            resource_id: "topic-1".to_string(),
            version_id: "1".to_string(),
            event_type: ResourceEventType::Create,
            resource: Some(topic()),
            previous_resource: None,
            timestamp: Utc::now(),
        })
        .await;
    let state = AppState::new(backend, ServerConfig::for_testing())
        .with_subscription_engine(Arc::clone(&engine));
    state
        .write_observer()
        .subscribe(Arc::new(SubscriptionWriteObserver::new(Arc::clone(
            &engine,
        ))));
    TestServer::new(helios_rest::routing::fhir_routes::create_routes(state)).unwrap()
}

async fn post(server: &TestServer, body: Value) -> TestResponse {
    server
        .post("/Subscription")
        .add_header(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/fhir+json; fhirVersion=4.0"),
        )
        .bytes(body.to_string().into())
        .await
}

fn diagnostics(response: &TestResponse) -> String {
    let body: Value = response.json();
    body["issue"][0]["diagnostics"]
        .as_str()
        .or_else(|| body["issue"][0]["details"]["text"].as_str())
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn unset_domains_refuse_every_email_subscription_with_the_setting_named() {
    let server = server(&[]).await;
    for status in ["requested", "active"] {
        let response = post(
            &server,
            email_subscription(status, "nurse@hospital.example"),
        )
        .await;
        assert_eq!(
            response.status_code(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{status}: {}",
            response.text()
        );
        let message = diagnostics(&response);
        assert!(
            message.contains("HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS is not set"),
            "{status}: {message}"
        );
    }
    // Nothing was stored.
    let search: Value = server.get("/Subscription").await.json();
    assert!(
        search["entry"].as_array().is_none_or(Vec::is_empty),
        "{search}"
    );
}

#[tokio::test]
async fn only_listed_domains_are_accepted() {
    let server = server(&["hospital.example"]).await;
    let refused = post(
        &server,
        email_subscription("requested", "someone@elsewhere.example"),
    )
    .await;
    assert_eq!(
        refused.status_code(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "{}",
        refused.text()
    );
    let message = diagnostics(&refused);
    assert!(
        message.contains("elsewhere.example")
            && message.contains("HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS"),
        "{message}"
    );

    let accepted = post(
        &server,
        email_subscription("requested", "nurse@hospital.example"),
    )
    .await;
    assert_eq!(
        accepted.status_code(),
        StatusCode::CREATED,
        "{}",
        accepted.text()
    );
}

#[tokio::test]
async fn a_subscription_written_off_is_not_judged() {
    let server = server(&[]).await;
    let response = post(&server, email_subscription("off", "nurse@hospital.example")).await;
    assert_eq!(
        response.status_code(),
        StatusCode::CREATED,
        "{}",
        response.text()
    );
}
