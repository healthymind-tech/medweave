//! R4B endpoints next to R4 ones (FHIR server manager), and explained
//! failures.
//!
//! A build with R4 and R4B serves an R4B endpoint fully — CRUD, search and
//! Bundles of an R4B-only type (SubscriptionStatus), `metadata` at 4.3.0,
//! package installs into its release — while the default R4 endpoint keeps
//! refusing that type, now with an explained OperationOutcome
//! (`resource_type_not_in_version`, the releases that have it).
//!
//! The package cases use real files of `hl7.fhir.uv.subscriptions-backport`
//! 1.1.0 (`tests/fixtures/subscriptions-backport/`): its `.r4` edition ships
//! an R4B `SubscriptionStatus` example, which an R4 endpoint skips with a
//! warning (not an error), while the `.r4b` edition stores it in an R4B
//! endpoint. A fake terminology server that is down, then up, drives
//! "retry failed items".
#![cfg(all(feature = "R4", feature = "R4B", feature = "sqlite"))]

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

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

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/subscriptions-backport")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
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

/// The backport package's `edition` (`r4` / `r4b`): its real manifest, one
/// SearchParameter, the terminology, and the R4B SubscriptionStatus example
/// both editions ship under `example/`.
fn backport(edition: &str) -> Vec<u8> {
    let manifest = fixture(&format!("{edition}-package.json"));
    let sp = fixture("SearchParameter-Subscription-topic.json");
    let cs = fixture("CodeSystem-backport-content-code-system.json");
    let vs = fixture("ValueSet-backport-content-value-set.json");
    let status = fixture("SubscriptionStatus-r4b-notification-status.json");
    tgz(&[
        ("package/package.json", &manifest),
        ("package/SearchParameter-Subscription-topic.json", &sp),
        ("package/CodeSystem-backport-content-code-system.json", &cs),
        ("package/ValueSet-backport-content-value-set.json", &vs),
        (
            "package/example/SubscriptionStatus-r4b-notification-status.json",
            &status,
        ),
    ])
}

/// A tiny package for FHIR `fhir_version` with one profile.
fn small_package(name: &str, fhir_version: &str) -> Vec<u8> {
    let manifest = json!({
        "name": name, "version": "1.0.0", "fhirVersions": [fhir_version],
        "title": name, "canonical": "http://acme.org", "dependencies": {},
    })
    .to_string();
    let sd = json!({
        "resourceType": "StructureDefinition", "id": "acme-patient",
        "url": "http://acme.org/StructureDefinition/acme-patient", "version": "1.0.0",
        "name": "AcmePatient", "status": "active", "kind": "resource", "abstract": false,
        "type": "Patient", "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
        "derivation": "constraint",
        "differential": {"element": [{"id": "Patient", "path": "Patient"}]}
    })
    .to_string();
    tgz(&[
        ("package/package.json", manifest.as_bytes()),
        (
            "package/StructureDefinition-acme-patient.json",
            sd.as_bytes(),
        ),
    ])
}

struct Harness {
    server: TestServer,
    _tmp: tempfile::TempDir,
}

/// `default` (R4, tenant `default`) and `r4b` (R4B, served at `/r4b`,
/// tenant `r4b`); package admin on, registry off; `terminology` = the
/// terminology server packages send CodeSystems/ValueSets to.
async fn harness(terminology: Option<String>) -> Harness {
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
    let store = Arc::new(MemoryEndpointStore::new());
    ensure_default_endpoint(store.as_ref(), "default", FhirRelease::R4)
        .await
        .unwrap();
    let mut r4b = EndpointSpec::named(EndpointName::parse("r4b").unwrap(), "R4B sandbox");
    r4b.fhir_version = FhirRelease::R4B;
    store.create(r4b, &Actor::bootstrap()).await.unwrap();
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let runtime = EndpointRuntime::new(registry, Arc::clone(&store) as Arc<dyn EndpointStore>);
    let tmp = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        base_url: BASE.to_string(),
        default_tenant: "default".to_string(),
        terminology_server: terminology,
        packages: PackageConfig {
            admin_ui: true,
            registry: RegistryMode::Off,
            cache_dir: Some(tmp.path().to_path_buf()),
            core_terminology: false,
            ..PackageConfig::default()
        },
        ..ServerConfig::for_testing()
    };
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

fn tenant(t: &'static str) -> (HeaderName, HeaderValue) {
    (
        HeaderName::from_static("x-tenant-id"),
        HeaderValue::from_static(t),
    )
}

impl Harness {
    /// Uploads a package archive into `tenant`'s cache (a plan job).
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

    /// Runs a JSON install request in `tenant` to the end.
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

fn subscription_status() -> Value {
    serde_json::from_slice(&fixture("SubscriptionStatus-r4b-notification-status.json")).unwrap()
}

#[tokio::test]
async fn metadata_names_each_endpoints_release() {
    let h = harness(None).await;
    let d: Value = h.server.get("/metadata").await.json();
    assert_eq!(d["fhirVersion"], "4.0.1");
    let b: Value = h.server.get("/r4b/metadata").await.json();
    assert_eq!(b["fhirVersion"], "4.3.0");
    let types: Vec<&str> = b["rest"][0]["resource"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["type"].as_str())
        .collect();
    assert!(types.contains(&"SubscriptionStatus"), "{types:?}");
    assert!(
        !types.contains(&"MedicinalProduct"),
        "an R4-only type: {types:?}"
    );
}

#[tokio::test]
async fn r4b_endpoint_crud_search_and_bundle_of_an_r4b_only_type() {
    let h = harness(None).await;
    let mut body = subscription_status();
    body.as_object_mut().unwrap().remove("id");
    let r = h.server.post("/r4b/SubscriptionStatus").json(&body).await;
    assert_eq!(r.status_code(), StatusCode::CREATED, "{}", r.text());
    let created: Value = r.json();
    let id = created["id"].as_str().unwrap().to_string();

    let r = h.server.get(&format!("/r4b/SubscriptionStatus/{id}")).await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());

    let mut updated: Value = r.json();
    updated["status"] = json!("off");
    let r = h
        .server
        .put(&format!("/r4b/SubscriptionStatus/{id}"))
        .json(&updated)
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());

    let r = h.server.get("/r4b/SubscriptionStatus").await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let bundle: Value = r.json();
    assert_eq!(
        bundle["entry"].as_array().map(Vec::len),
        Some(1),
        "{bundle}"
    );

    // A transaction of the same type on the R4B endpoint.
    let tx = json!({
        "resourceType": "Bundle", "type": "transaction",
        "entry": [{"resource": body, "request": {"method": "POST", "url": "SubscriptionStatus"}}]
    });
    let r = h.server.post("/r4b").json(&tx).await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let out: Value = r.json();
    assert!(
        out["entry"][0]["response"]["status"]
            .as_str()
            .unwrap()
            .starts_with("201"),
        "{out}"
    );

    let r = h
        .server
        .delete(&format!("/r4b/SubscriptionStatus/{id}"))
        .await;
    assert!(r.status_code().is_success(), "{}", r.text());

    // An R4 type R4B dropped is refused on the R4B endpoint.
    let r = h
        .server
        .post("/r4b/MedicinalProduct")
        .json(&json!({"resourceType": "MedicinalProduct"}))
        .await;
    assert_eq!(r.status_code(), StatusCode::NOT_FOUND, "{}", r.text());
    let outcome: Value = r.json();
    assert_eq!(
        coded(&outcome["issue"][0]),
        Some("resource_type_not_in_version")
    );
    assert_eq!(facts(&outcome["issue"][0], "availableIn"), [json!("R4")]);
}

#[tokio::test]
async fn r4_endpoint_refuses_subscription_status_with_an_explanation() {
    let h = harness(None).await;
    let r = h
        .server
        .post("/SubscriptionStatus")
        .json(&subscription_status())
        .await;
    assert_eq!(r.status_code(), StatusCode::NOT_FOUND, "{}", r.text());
    let outcome: Value = r.json();
    let issue = &outcome["issue"][0];
    assert_eq!(issue["code"], "not-supported", "unchanged for old clients");
    assert!(
        issue["details"]["text"]
            .as_str()
            .unwrap()
            .contains("SubscriptionStatus"),
        "{outcome}"
    );
    assert_eq!(
        coded(issue),
        Some("resource_type_not_in_version"),
        "{outcome}"
    );
    assert_eq!(facts(issue, "resourceType"), [json!("SubscriptionStatus")]);
    assert_eq!(facts(issue, "fhirVersion"), [json!("R4")]);
    assert_eq!(
        facts(issue, "availableIn"),
        [json!("R4B"), json!("R5"), json!("R6")]
    );

    // A typo is an unknown type, not another release's.
    let r = h
        .server
        .post("/Patinet")
        .json(&json!({"resourceType": "Patinet"}))
        .await;
    let outcome: Value = r.json();
    assert_eq!(coded(&outcome["issue"][0]), Some("unknown_resource_type"));
}

/// The owner's case: `subscriptions-backport.r4` with examples into the R4
/// endpoint. Its R4B SubscriptionStatus example is a skipped item with a
/// warning that names the type, the releases that have it, the file and
/// that it is an example — not an error, and the job succeeds.
#[tokio::test]
async fn backport_r4_examples_skip_the_r4b_example_with_a_warning() {
    let h = harness(None).await;
    h.upload("default", backport("r4")).await;
    let job = h
        .install(
            "default",
            json!({"package": "hl7.fhir.uv.subscriptions-backport.r4#1.1.0",
                   "options": {"includeExamples": true, "terminology": "hfs"}}),
        )
        .await;
    assert_eq!(job["status"], "succeeded", "{job:#}");
    assert_eq!(job["fhirVersion"], "R4");
    assert_eq!(job["errors"].as_array().unwrap().len(), 0, "{job:#}");
    let warnings: Vec<&Value> = job["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["code"] == "resource_type_not_in_version")
        .collect();
    assert_eq!(warnings.len(), 1, "{job:#}");
    let d = &warnings[0]["details"];
    assert_eq!(d["resourceType"], "SubscriptionStatus");
    assert_eq!(d["fhirVersion"], "R4");
    assert_eq!(d["availableIn"], json!(["R4B", "R5", "R6"]));
    assert_eq!(
        d["path"],
        "example/SubscriptionStatus-r4b-notification-status.json"
    );
    assert_eq!(d["example"], true);
    assert_eq!(warnings[0]["retryable"], Value::Null, "not an outage");
    let counts = &job["counts"]["hl7.fhir.uv.subscriptions-backport.r4#1.1.0"];
    assert_eq!(counts["SubscriptionStatus"]["skipped"], 1, "{counts}");
    assert_eq!(counts["SubscriptionStatus"]["failed"], 0, "{counts}");
    assert_eq!(counts["SearchParameter"]["written"], 1, "{counts}");

    // The plan names the skip before anything is written.
    let (k, v) = tenant("default");
    let plan: Value = h
        .server
        .post("/admin/packages?wait=30")
        .add_header(k, v)
        .json(
            &json!({"package": "hl7.fhir.uv.subscriptions-backport.r4#1.1.0", "dryRun": true,
                      "options": {"includeExamples": true}}),
        )
        .await
        .json();
    let report = &plan["result"]["packages"][0];
    assert_eq!(
        report["counts"]["otherVersionSkipped"]["SubscriptionStatus"], 1,
        "{plan:#}"
    );
    assert_eq!(
        report["otherVersionItems"][0]["availableIn"],
        json!(["R4B", "R5", "R6"])
    );
}

/// The `.r4b` edition into the R4B endpoint: the package installs into the
/// endpoint's release (not the server default) and the SubscriptionStatus
/// example is stored and readable there.
#[tokio::test]
async fn backport_r4b_installs_into_the_r4b_endpoint() {
    let h = harness(None).await;
    h.upload("r4b", backport("r4b")).await;
    let job = h
        .install(
            "r4b",
            json!({"package": "hl7.fhir.uv.subscriptions-backport.r4b#1.1.0",
                   "options": {"includeExamples": true, "terminology": "hfs"}}),
        )
        .await;
    assert_eq!(job["status"], "succeeded", "{job:#}");
    assert_eq!(job["fhirVersion"], "R4B");
    assert!(
        job["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|w| w["code"] != "resource_type_not_in_version"),
        "{job:#}"
    );
    let r = h
        .server
        .get("/r4b/SubscriptionStatus/r4b-notification-status")
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    // The default endpoint got nothing.
    let r = h.server.get("/SearchParameter/Subscription-topic").await;
    assert_eq!(r.status_code(), StatusCode::NOT_FOUND);

    // R4 ↔ R4B is allowed with a warning: the .r4 edition into R4B.
    h.upload("r4b", backport("r4")).await;
    let (k, v) = tenant("r4b");
    let plan: Value = h
        .server
        .post("/admin/packages?wait=30")
        .add_header(k, v)
        .json(&json!({"package": "hl7.fhir.uv.subscriptions-backport.r4#1.1.0", "dryRun": true}))
        .await
        .json();
    assert_eq!(plan["result"]["blocked"], Value::Null, "{plan:#}");
    assert_eq!(plan["result"]["packages"][0]["fhirFit"], "near");
    assert!(
        plan["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "package_fhir_version_mismatch"),
        "{plan:#}"
    );
}

/// An R5 package for an R4 endpoint is refused, explained.
#[tokio::test]
async fn a_package_of_a_far_release_is_blocked() {
    let h = harness(None).await;
    h.upload("default", small_package("acme.r5only", "5.0.0"))
        .await;
    let job = h
        .install("default", json!({"package": "acme.r5only#1.0.0"}))
        .await;
    assert_eq!(job["status"], "failed", "{job:#}");
    let e = &job["errors"][0];
    assert_eq!(e["code"], "package_fhir_version_incompatible", "{job:#}");
    assert_eq!(e["details"]["packageFhirVersions"], json!(["5.0.0"]));
    assert_eq!(e["details"]["fhirVersion"], "R4");
    let r = h.server.get("/StructureDefinition/acme-patient").await;
    assert_eq!(r.status_code(), StatusCode::NOT_FOUND, "nothing written");
}

/// A fake terminology server: `/import` answers 502 while `down`, else
/// imports everything; lookups find nothing.
async fn fake_terminology(down: Arc<AtomicBool>, imported: Arc<AtomicUsize>) -> String {
    use axum::{Json, Router, routing::get, routing::post};
    let app = Router::new()
        .route(
            "/import",
            post(move |Json(bundle): Json<Value>| {
                let down = down.clone();
                let imported = imported.clone();
                async move {
                    if down.load(Ordering::SeqCst) {
                        return (StatusCode::BAD_GATEWAY, Json(json!({})));
                    }
                    let entries = bundle["entry"].as_array().cloned().unwrap_or_default();
                    imported.fetch_add(entries.len(), Ordering::SeqCst);
                    let n = |t: &str| {
                        entries
                            .iter()
                            .filter(|e| e["resource"]["resourceType"] == t)
                            .count()
                    };
                    (
                        StatusCode::OK,
                        Json(json!({"code_systems": n("CodeSystem"), "value_sets": n("ValueSet")})),
                    )
                }
            }),
        )
        .route(
            "/{resource_type}",
            get(|| async {
                Json(json!({"resourceType": "Bundle", "type": "searchset", "entry": []}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    base
}

/// Terminology server down: the CodeSystem and ValueSet fail with
/// `terminology_unreachable` (retryable, with their package paths); the rest
/// installs. Once it is back, "retry failed items" sends only those two.
#[tokio::test]
async fn terminology_outage_is_explained_and_retry_sends_only_the_failed_items() {
    let down = Arc::new(AtomicBool::new(true));
    let imported = Arc::new(AtomicUsize::new(0));
    let tx = fake_terminology(down.clone(), imported.clone()).await;
    let h = harness(Some(tx)).await;
    h.upload("default", backport("r4")).await;
    let job = h
        .install(
            "default",
            json!({"package": "hl7.fhir.uv.subscriptions-backport.r4#1.1.0"}),
        )
        .await;
    assert_eq!(job["status"], "completed-with-errors", "{job:#}");
    let errors = job["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "one per terminology chunk: {job:#}");
    for e in errors {
        assert_eq!(e["code"], "terminology_unreachable", "{e}");
        assert_eq!(e["retryable"], true);
    }
    let mut paths: Vec<String> = errors
        .iter()
        .flat_map(|e| e["details"]["paths"].as_array().unwrap().clone())
        .map(|p| p.as_str().unwrap().to_string())
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            "CodeSystem-backport-content-code-system.json",
            "ValueSet-backport-content-value-set.json"
        ]
    );
    assert_eq!(job["result"]["retryable"], 2);
    let r = h.server.get("/SearchParameter/Subscription-topic").await;
    assert_eq!(r.status_code(), StatusCode::OK, "the rest installed");

    down.store(false, Ordering::SeqCst);
    let id = job["id"].as_str().unwrap();
    let r = h
        .server
        .post(&format!("/admin/packages/jobs/{id}/retry?wait=60"))
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let retry: Value = r.json();
    assert_eq!(retry["status"], "succeeded", "{retry:#}");
    assert_eq!(retry["retryOf"], id);
    assert_eq!(
        retry["resourcesTotal"], 2,
        "only the failed items: {retry:#}"
    );
    assert_eq!(imported.load(Ordering::SeqCst), 2);

    // The package record no longer counts them as failures.
    let detail: Value = h
        .server
        .get("/admin/packages/hl7.fhir.uv.subscriptions-backport.r4/1.1.0")
        .await
        .json();
    assert_eq!(detail["failures"], 0, "{detail:#}");

    // Nothing left to retry.
    let r = h
        .server
        .post(&format!(
            "/admin/packages/jobs/{}/retry",
            retry["id"].as_str().unwrap()
        ))
        .await;
    assert_eq!(r.status_code(), StatusCode::CONFLICT, "{}", r.text());
}
