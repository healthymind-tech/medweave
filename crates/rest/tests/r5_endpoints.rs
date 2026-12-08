//! R5 endpoints next to R4 ones (FHIR server manager).
//!
//! A build with R4, R4B and R5 serves an R5 endpoint fully: CRUD, search and
//! Bundles of an R5-only type (`ActorDefinition`), `metadata` at 5.0.0, the
//! R5 SearchParameter registry for *every* type (shared types such as
//! `MedicationRequest` search with R5 expressions, not R4's), native
//! topic-based Subscriptions that notify with a `subscription-notification`
//! Bundle — also after a restart, where the endpoint's release, not the shape
//! of the stored resource, decides how a subscription is read — and package
//! installs into its release. The default R4 endpoint keeps refusing R5-only
//! types with an explained OperationOutcome and keeps searching with R4's
//! definitions.
#![cfg(all(feature = "R4", feature = "R5", feature = "sqlite"))]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::TestServer;
use helios_endpoints::{
    Actor, EndpointName, EndpointRegistry, EndpointSpec, EndpointStore, FhirRelease,
    MemoryEndpointStore, ensure_default_endpoint,
};
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_rest::config::{PackageConfig, RegistryMode};
use helios_rest::endpoint::EndpointRuntime;
use helios_rest::{OperationsBundle, ServerConfig};
use serde_json::{Value, json};

const BASE: &str = "https://hfs.example/fhir";
const CODE_SYSTEM: &str = "https://medweave.healthymind.tech/fhir/CodeSystem/error-code";

fn data_dir() -> Option<PathBuf> {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("data"))
}

fn tar_bytes(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, body) in members {
        let mut h = [0u8; 512];
        h[..path.len()].copy_from_slice(path.as_bytes());
        h[100..108].copy_from_slice(b"0000644\0");
        h[108..116].copy_from_slice(b"0000000\0");
        h[116..124].copy_from_slice(b"0000000\0");
        h[124..136].copy_from_slice(format!("{:011o}\0", body.len()).as_bytes());
        h[136..148].copy_from_slice(b"00000000000\0");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(body);
        out.extend(std::iter::repeat_n(0u8, (512 - body.len() % 512) % 512));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

fn tgz(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&tar_bytes(members)).unwrap();
    gz.finish().unwrap()
}

/// A tiny IG for FHIR `fhir_version`: a profile on ActorDefinition (an
/// R5-only type) and a SearchParameter on it, with `dependencies`.
fn r5_package(name: &str, fhir_version: &str, dependencies: Value) -> Vec<u8> {
    let manifest = json!({
        "name": name, "version": "1.0.0", "fhirVersions": [fhir_version],
        "title": name, "canonical": "http://acme.org", "dependencies": dependencies,
    })
    .to_string();
    let sd = json!({
        "resourceType": "StructureDefinition", "id": "acme-actor",
        "url": "http://acme.org/StructureDefinition/acme-actor", "version": "1.0.0",
        "name": "AcmeActor", "status": "active", "kind": "resource", "abstract": false,
        "fhirVersion": "5.0.0",
        "type": "ActorDefinition",
        "baseDefinition": "http://hl7.org/fhir/StructureDefinition/ActorDefinition",
        "derivation": "constraint",
        "differential": {"element": [{"id": "ActorDefinition", "path": "ActorDefinition"}]}
    })
    .to_string();
    let sp = json!({
        "resourceType": "SearchParameter", "id": "acme-actor-title",
        "url": "http://acme.org/SearchParameter/acme-actor-title", "version": "1.0.0",
        "name": "AcmeActorTitle", "status": "active", "code": "acme-title",
        "base": ["ActorDefinition"], "type": "string",
        "expression": "ActorDefinition.title",
        "description": "Title of an actor"
    })
    .to_string();
    tgz(&[
        ("package/package.json", manifest.as_bytes()),
        ("package/StructureDefinition-acme-actor.json", sd.as_bytes()),
        (
            "package/SearchParameter-acme-actor-title.json",
            sp.as_bytes(),
        ),
    ])
}

struct Harness {
    server: TestServer,
    _tmp: tempfile::TempDir,
}

/// `default` (R4, tenant `default`), `r4b` (R4B) and `r5` (R5, served at
/// `/r5`, tenant `r5`); package admin on, registry off. `db` is the SQLite
/// file (`None`: in memory); `subscriptions` turns the engine on.
async fn harness_at(db: Option<&Path>, subscriptions: bool) -> Harness {
    let backend = Arc::new(
        SqliteBackend::with_config(
            db.map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| ":memory:".to_string()),
            SqliteBackendConfig {
                data_dir: data_dir(),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    backend.init_schema().unwrap();
    let store = Arc::new(MemoryEndpointStore::new());
    ensure_default_endpoint(store.as_ref(), "default", FhirRelease::R4)
        .await
        .unwrap();
    for (name, release) in [("r4b", FhirRelease::R4B), ("r5", FhirRelease::R5)] {
        let mut spec = EndpointSpec::named(EndpointName::parse(name).unwrap(), name);
        spec.fhir_version = release;
        store.create(spec, &Actor::bootstrap()).await.unwrap();
    }
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let runtime = EndpointRuntime::new(registry, Arc::clone(&store) as Arc<dyn EndpointStore>);
    let tmp = tempfile::tempdir().unwrap();
    let mut config = ServerConfig {
        base_url: BASE.to_string(),
        default_tenant: "default".to_string(),
        packages: PackageConfig {
            admin_ui: true,
            registry: RegistryMode::Off,
            cache_dir: Some(tmp.path().to_path_buf()),
            core_terminology: false,
            ..PackageConfig::default()
        },
        ..ServerConfig::for_testing()
    };
    if subscriptions {
        config.subscriptions_enabled = "true".to_string();
    }
    let app = helios_rest::create_app_with_auth_bulk_settings_and_ops(
        backend,
        config,
        helios_auth::AuthConfig::default(),
        None,
        None,
        None,
        None,
        None,
        OperationsBundle {
            endpoints: Some(runtime),
            ..Default::default()
        },
    );
    Harness {
        server: TestServer::new(app).unwrap(),
        _tmp: tmp,
    }
}

async fn harness() -> Harness {
    harness_at(None, false).await
}

fn tenant(t: &'static str) -> (HeaderName, HeaderValue) {
    (
        HeaderName::from_static("x-tenant-id"),
        HeaderValue::from_static(t),
    )
}

impl Harness {
    async fn upload(&self, t: &'static str, bytes: Vec<u8>) -> Value {
        let (k, v) = tenant(t);
        let r = self
            .server
            .post("/admin/packages?wait=30")
            .add_header(k, v)
            .add_header(
                axum::http::header::CONTENT_TYPE,
                HeaderValue::from_static("application/gzip"),
            )
            .bytes(bytes.into())
            .await;
        assert!(r.status_code().is_success(), "{}", r.text());
        r.json()
    }

    async fn install(&self, t: &'static str, body: Value) -> Value {
        let (k, v) = tenant(t);
        let r = self
            .server
            .post("/admin/packages?wait=60")
            .add_header(k, v)
            .json(&body)
            .await;
        assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
        r.json()
    }

    async fn create(&self, path: &str, body: Value) -> Value {
        let r = self.server.post(path).json(&body).await;
        assert_eq!(r.status_code(), StatusCode::CREATED, "{path}: {}", r.text());
        r.json()
    }

    /// The ids a search returns (match entries only).
    async fn ids(&self, path: &str) -> Vec<String> {
        let r = self.server.get(path).await;
        assert_eq!(r.status_code(), StatusCode::OK, "{path}: {}", r.text());
        let b: Value = r.json();
        b["entry"]
            .as_array()
            .map(|es| {
                es.iter()
                    .filter(|e| e["search"]["mode"] != "outcome")
                    .filter_map(|e| e["resource"]["id"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn coded(issue: &Value) -> Option<&str> {
    issue["details"]["coding"]
        .as_array()?
        .iter()
        .find(|c| c["system"] == CODE_SYSTEM)?["code"]
        .as_str()
}

fn facts(issue: &Value, name: &str) -> Vec<Value> {
    issue["extension"][0]["extension"]
        .as_array()
        .map(|f| {
            f.iter()
                .filter(|x| x["url"] == name)
                .map(|x| x["valueString"].clone())
                .collect()
        })
        .unwrap_or_default()
}

fn actor() -> Value {
    json!({"resourceType": "ActorDefinition", "status": "active", "type": "person",
           "name": "Clinician", "title": "Clinician",
           "url": "http://example.org/ActorDefinition/clinician"})
}

#[tokio::test]
async fn metadata_names_the_r5_release() {
    let h = harness().await;
    let d: Value = h.server.get("/metadata").await.json();
    assert_eq!(d["fhirVersion"], "4.0.1");
    let r5: Value = h.server.get("/r5/metadata").await.json();
    assert_eq!(r5["fhirVersion"], "5.0.0");
    let resources = r5["rest"][0]["resource"].as_array().unwrap();
    let types: Vec<&str> = resources
        .iter()
        .filter_map(|r| r["type"].as_str())
        .collect();
    for t in [
        "ActorDefinition",
        "Requirements",
        "InventoryItem",
        "Transport",
    ] {
        assert!(types.contains(&t), "{t}: {types:?}");
    }
    assert!(!types.contains(&"MedicinalProduct"), "R4-only: {types:?}");
    assert!(!types.contains(&"Media"), "renamed in R5: {types:?}");
    // The R5 SearchParameters of a shared type are advertised.
    let mr = resources
        .iter()
        .find(|r| r["type"] == "MedicationRequest")
        .unwrap();
    let code = mr["searchParam"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "code")
        .unwrap();
    assert_eq!(
        code["definition"],
        "http://hl7.org/fhir/SearchParameter/clinical-code"
    );
}

#[tokio::test]
async fn r5_endpoint_crud_search_and_bundle_of_an_r5_only_type() {
    let h = harness().await;
    let created = h.create("/r5/ActorDefinition", actor()).await;
    let id = created["id"].as_str().unwrap().to_string();

    let r = h.server.get(&format!("/r5/ActorDefinition/{id}")).await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let mut updated: Value = r.json();
    updated["status"] = json!("retired");
    let r = h
        .server
        .put(&format!("/r5/ActorDefinition/{id}"))
        .json(&updated)
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());

    // R5 SearchParameters of an R5-only type, including the multi-base
    // `url` / `status` definitions it shares with conformance resources.
    for q in [
        "type=person",
        "status=retired",
        "url=http://example.org/ActorDefinition/clinician",
    ] {
        assert_eq!(
            h.ids(&format!("/r5/ActorDefinition?{q}")).await,
            std::slice::from_ref(&id),
            "{q}"
        );
    }
    assert!(h.ids("/r5/ActorDefinition?status=active").await.is_empty());

    // A transaction: a conditional create on the shared `url` parameter, an
    // R5-only type referencing a new Patient, and a search entry.
    let tx = json!({"resourceType": "Bundle", "type": "transaction", "entry": [
        {"fullUrl": "urn:uuid:7e2a3c1e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient", "name": [{"family": "Tx"}]},
         "request": {"method": "POST", "url": "Patient"}},
        {"resource": {"resourceType": "Transport", "status": "in-progress", "intent": "order",
                      "for": {"reference": "urn:uuid:7e2a3c1e-0000-4000-8000-000000000001"}},
         "request": {"method": "POST", "url": "Transport"}},
        {"resource": actor(), "request": {"method": "POST", "url": "ActorDefinition",
            "ifNoneExist": "url=http://example.org/ActorDefinition/clinician"}},
        {"request": {"method": "GET", "url": "ActorDefinition?type=person"}}
    ]});
    let r = h.server.post("/r5").json(&tx).await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let out: Value = r.json();
    let statuses: Vec<&str> = out["entry"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["response"]["status"].as_str().unwrap())
        .collect();
    assert!(statuses[0].starts_with("201"), "{statuses:?}");
    assert!(statuses[1].starts_with("201"), "{statuses:?}");
    assert!(
        statuses[2].starts_with("200"),
        "matched, not created: {statuses:?}"
    );
    assert!(statuses[3].starts_with("200"), "{statuses:?}");
    let patient = out["entry"][0]["response"]["location"]
        .as_str()
        .unwrap()
        .split('/')
        .nth(1)
        .unwrap()
        .to_string();
    // The urn:uuid reference was rewritten to the created Patient.
    let transport = out["entry"][1]["response"]["location"].as_str().unwrap();
    let transport: Value = h
        .server
        .get(&format!(
            "/r5/{}",
            transport.split("/_history").next().unwrap()
        ))
        .await
        .json();
    assert_eq!(transport["for"]["reference"], format!("Patient/{patient}"));

    let r = h.server.delete(&format!("/r5/ActorDefinition/{id}")).await;
    assert!(r.status_code().is_success(), "{}", r.text());
}

#[tokio::test]
async fn each_release_refuses_the_others_types_with_an_explanation() {
    let h = harness().await;
    for path in ["/ActorDefinition", "/r4b/ActorDefinition"] {
        let r = h.server.post(path).json(&actor()).await;
        assert_eq!(
            r.status_code(),
            StatusCode::NOT_FOUND,
            "{path}: {}",
            r.text()
        );
        let outcome: Value = r.json();
        let issue = &outcome["issue"][0];
        assert_eq!(
            coded(issue),
            Some("resource_type_not_in_version"),
            "{outcome}"
        );
        assert_eq!(facts(issue, "availableIn"), [json!("R5"), json!("R6")]);
    }
    for t in ["MedicinalProduct", "Media", "DeviceUseStatement"] {
        let r = h
            .server
            .post(&format!("/r5/{t}"))
            .json(&json!({"resourceType": t}))
            .await;
        assert_eq!(r.status_code(), StatusCode::NOT_FOUND, "{t}: {}", r.text());
        let outcome: Value = r.json();
        assert_eq!(
            coded(&outcome["issue"][0]),
            Some("resource_type_not_in_version")
        );
        assert_eq!(facts(&outcome["issue"][0], "fhirVersion"), [json!("R5")]);
    }
}

/// Shared types index and search with the R5 definitions on the R5 endpoint
/// (`MedicationRequest.medication.concept`, `Encounter.reason.value.concept`),
/// and with R4's on the R4 endpoint.
#[tokio::test]
async fn shared_types_search_with_their_releases_definitions() {
    let h = harness().await;
    let p = h
        .create(
            "/r5/Patient",
            json!({"resourceType": "Patient", "name": [{"family": "Five"}]}),
        )
        .await;
    let pid = p["id"].as_str().unwrap();
    let mr = h
        .create(
            "/r5/MedicationRequest",
            json!({"resourceType": "MedicationRequest", "status": "active", "intent": "order",
                   "medication": {"concept": {"coding": [{"system": "http://www.nlm.nih.gov/research/umls/rxnorm", "code": "1049502"}]}},
                   "subject": {"reference": format!("Patient/{pid}")}}),
        )
        .await;
    let enc = h
        .create(
            "/r5/Encounter",
            json!({"resourceType": "Encounter", "status": "in-progress",
                   "subject": {"reference": format!("Patient/{pid}")},
                   "class": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "IMP"}]}],
                   "reason": [{"value": [{"concept": {"coding": [{"system": "http://snomed.info/sct", "code": "386661006"}]}}]}]}),
        )
        .await;
    assert_eq!(
        h.ids("/r5/MedicationRequest?code=1049502").await,
        [mr["id"].as_str().unwrap()]
    );
    assert_eq!(
        h.ids("/r5/Encounter?reason-code=386661006").await,
        [enc["id"].as_str().unwrap()]
    );
    assert_eq!(h.ids("/r5/Encounter?class=IMP").await.len(), 1);
    assert_eq!(
        h.ids("/r5/Patient?_has:MedicationRequest:subject:code=1049502")
            .await,
        [pid]
    );

    // The R4 endpoint keeps R4's expression for the same parameter.
    let r4 = h
        .create(
            "/MedicationRequest",
            json!({"resourceType": "MedicationRequest", "status": "active", "intent": "order",
                   "medicationCodeableConcept": {"coding": [{"system": "http://www.nlm.nih.gov/research/umls/rxnorm", "code": "1049502"}]},
                   "subject": {"reference": "Patient/x"}}),
        )
        .await;
    assert_eq!(
        h.ids("/MedicationRequest?code=1049502").await,
        [r4["id"].as_str().unwrap()]
    );
}

/// An R5 IG installs into the R5 endpoint (its R5-only profile and
/// SearchParameter included); an R4 package is refused there, and the R5 IG
/// is refused on the R4 endpoint — each explained.
#[tokio::test]
async fn packages_install_into_the_r5_endpoint_by_release() {
    let h = harness().await;
    h.upload(
        "r5",
        r5_package(
            "acme.actors.r5",
            "5.0.0",
            json!({"hl7.fhir.r5.core": "5.0.0"}),
        ),
    )
    .await;
    let job = h
        .install("r5", json!({"package": "acme.actors.r5#1.0.0"}))
        .await;
    assert_eq!(job["status"], "succeeded", "{job:#}");
    assert_eq!(job["fhirVersion"], "R5");
    assert_eq!(job["errors"].as_array().unwrap().len(), 0, "{job:#}");
    let r = h.server.get("/r5/StructureDefinition/acme-actor").await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let r = h.server.get("/r5/SearchParameter/acme-actor-title").await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    // The installed SearchParameter is used by the R5 endpoint.
    let a = h.create("/r5/ActorDefinition", actor()).await;
    assert_eq!(
        h.ids("/r5/ActorDefinition?acme-title=Clinician").await,
        [a["id"].as_str().unwrap()]
    );

    // An R4 package into R5: refused.
    h.upload(
        "r5",
        r5_package(
            "acme.actors.r4",
            "4.0.1",
            json!({"hl7.fhir.r4.core": "4.0.1"}),
        ),
    )
    .await;
    let job = h
        .install("r5", json!({"package": "acme.actors.r4#1.0.0"}))
        .await;
    assert_eq!(job["status"], "failed", "{job:#}");
    let e = &job["errors"][0];
    assert_eq!(e["code"], "package_fhir_version_incompatible", "{job:#}");
    assert_eq!(e["details"]["packageFhirVersions"], json!(["4.0.1"]));
    assert_eq!(e["details"]["fhirVersion"], "R5");

    // The R5 package into the R4 default: refused.
    h.upload(
        "default",
        r5_package(
            "acme.actors.r5",
            "5.0.0",
            json!({"hl7.fhir.r5.core": "5.0.0"}),
        ),
    )
    .await;
    let job = h
        .install("default", json!({"package": "acme.actors.r5#1.0.0"}))
        .await;
    assert_eq!(job["status"], "failed", "{job:#}");
    assert_eq!(
        job["errors"][0]["code"],
        "package_fhir_version_incompatible"
    );
    let r = h.server.get("/StructureDefinition/acme-actor").await;
    assert_eq!(r.status_code(), StatusCode::NOT_FOUND, "nothing written");
}

#[cfg(feature = "subscriptions")]
mod subscriptions {
    use super::*;
    use std::time::Duration;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const TOPIC: &str = "http://example.org/r5/topic/encounter";

    /// The notification Bundles the receiver got, with their status entry.
    async fn notifications(hook: &MockServer) -> Vec<(Value, Value)> {
        hook.received_requests()
            .await
            .unwrap_or_default()
            .iter()
            .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
            .map(|b| {
                let status = b["entry"][0]["resource"].clone();
                (b, status)
            })
            .collect()
    }

    async fn wait_for_events(hook: &MockServer, n: usize) -> Vec<(Value, Value)> {
        for _ in 0..200 {
            let events: Vec<_> = notifications(hook)
                .await
                .into_iter()
                .filter(|(_, s)| s["type"] == "event-notification")
                .collect();
            if events.len() >= n {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "expected {n} event notifications, got {:#?}",
            notifications(hook).await
        );
    }

    fn encounter(status: &str) -> Value {
        json!({"resourceType": "Encounter", "status": status,
               "class": [{"coding": [{"code": "AMB"}]}]})
    }

    /// A native R5 Subscription on the R5 endpoint: handshake and event
    /// notifications are R5 `subscription-notification` Bundles with a
    /// SubscriptionStatus, `filterBy` is honoured; after a restart the
    /// subscription is rehydrated as R5 (its endpoint's release) and keeps
    /// notifying in R5 shape.
    #[tokio::test]
    async fn r5_subscription_notifies_natively_and_after_a_restart() {
        // SAFETY: set before any server of this test binary reads it; the
        // only value is a constant.
        unsafe { std::env::set_var("HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS", "true") };
        let hook = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&hook)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("fhir.db");

        let sub_id = {
            let h = harness_at(Some(&db), true).await;
            h.create(
                "/r5/SubscriptionTopic",
                json!({"resourceType": "SubscriptionTopic", "url": TOPIC, "status": "active",
                       "resourceTrigger": [{"resource": "http://hl7.org/fhir/StructureDefinition/Encounter",
                                            "supportedInteraction": ["create"]}],
                       "canFilterBy": [{"resource": "Encounter", "filterParameter": "status"}]}),
            )
            .await;
            let sub = h
                .create(
                    "/r5/Subscription",
                    json!({"resourceType": "Subscription", "status": "requested", "topic": TOPIC,
                           "channelType": {"system": "http://terminology.hl7.org/CodeSystem/subscription-channel-type",
                                           "code": "rest-hook"},
                           "endpoint": format!("{}/hook", hook.uri()),
                           "contentType": "application/fhir+json", "content": "id-only",
                           "filterBy": [{"resourceType": "Encounter", "filterParameter": "status",
                                         "value": "planned"}]}),
                )
                .await;
            let id = sub["id"].as_str().unwrap().to_string();
            // The handshake, in R5 shape.
            for _ in 0..200 {
                if notifications(&hook)
                    .await
                    .iter()
                    .any(|(_, s)| s["type"] == "handshake")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let (bundle, status) = notifications(&hook)
                .await
                .into_iter()
                .find(|(_, s)| s["type"] == "handshake")
                .expect("handshake");
            assert_eq!(bundle["type"], "subscription-notification", "{bundle:#}");
            assert_eq!(status["resourceType"], "SubscriptionStatus");

            h.create("/r5/Encounter", encounter("in-progress")).await; // filtered out
            h.create("/r5/Encounter", encounter("planned")).await;
            let events = wait_for_events(&hook, 1).await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(
                wait_for_events(&hook, 1).await.len(),
                1,
                "filterBy honoured"
            );
            let (bundle, status) = &events[0];
            assert_eq!(bundle["type"], "subscription-notification", "{bundle:#}");
            assert_eq!(status["topic"], TOPIC);
            assert!(
                bundle["entry"][1]["fullUrl"]
                    .as_str()
                    .unwrap()
                    .contains("/r5/Encounter/"),
                "{bundle:#}"
            );
            id
        };

        // Restart on the same database. Rehydration runs in the background
        // after startup, so writes are repeated until one notifies.
        let h = harness_at(Some(&db), true).await;
        let mut delivered = false;
        for _ in 0..40 {
            h.create("/r5/Encounter", encounter("planned")).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
            let n = notifications(&hook)
                .await
                .iter()
                .filter(|(_, s)| s["type"] == "event-notification")
                .count();
            if n >= 2 {
                delivered = true;
                break;
            }
        }
        assert!(delivered, "the rehydrated subscription notifies");
        let events = wait_for_events(&hook, 2).await;
        let (bundle, status) = &events[1];
        assert_eq!(
            bundle["type"], "subscription-notification",
            "read as R5 after the restart, not as the R4B shape: {bundle:#}"
        );
        assert_eq!(status["resourceType"], "SubscriptionStatus");
        assert_eq!(status["topic"], TOPIC);
        let st: Value = h
            .server
            .get(&format!("/r5/Subscription/{sub_id}/$status"))
            .await
            .json();
        assert_eq!(st["resourceType"], "SubscriptionStatus", "{st}");
        assert_eq!(st["status"], "active", "{st}");
    }
}
