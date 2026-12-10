//! `$bulk-submit` imports are validated like REST writes.
//!
//! Before, the submit worker never called the write-path validator: a Patient
//! a direct `PUT` refused with `422` under `HFS_VALIDATION_MODE=enforce` was
//! stored by an import and reported as a success (the console's Import page
//! uses the same operation). Now every imported resource goes through
//! `ValidationService::prepare_import_writes` scoped to the tenant's endpoint:
//!
//! - `enforce`: an invalid resource is not stored; its OperationOutcome is a
//!   per-resource line of the status manifest's error (`outcome`) artifact,
//!   naming the resource and its input file and line, and the valid
//!   resources of the same file are imported (partial success).
//! - `log`: stored, issues logged as for a REST write.
//! - `off`: stored, as before.
//! - Endpoint settings (FHIR server manager) override the server's.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::http::StatusCode;
use axum_test::TestServer;
use helios_endpoints::model::{ProfileRequirement, TerminologyValidation};
use helios_endpoints::{
    Actor, EndpointName, EndpointRegistry, EndpointSpec, EndpointStore, FhirRelease,
    MemoryEndpointStore, ValidationMode as EndpointMode, ValidationSettings,
    ensure_default_endpoint,
};
use helios_fhir::FhirVersion;
use helios_persistence::backends::local_fs::LocalFsOutputStore;
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_persistence::core::{
    BulkSubmitJobStore, DefaultSubmitWorker, ExportOutputStore, IngestValidator, NdjsonEntry,
    RemoteFile, RemoteManifest, ResourceStorage, SubmitClaimStrategy, SubmitInputFetcher, WorkerId,
};
use helios_persistence::error::StorageResult;
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use helios_rest::bulk_export_auth::BearerScopeAuth;
use helios_rest::bulk_submit_validation::{EndpointIngestValidator, IngestValidatorSlot};
use helios_rest::config::{BulkSubmitConfig, MultitenancyConfig, TenantRoutingMode};
use helios_rest::validation::ValidationService;
use helios_rest::{BulkSubmitBundle, ServerConfig};
use serde_json::{Value, json};

const TENANT: &str = "test-tenant";
const BASE: &str = "http://localhost:8080";
const FILE_URL: &str = "https://provider/patients.ndjson";

/// Unknown element `foo` and an impossible `birthDate`: invalid under every
/// validation setting.
const INVALID_PATIENT: &str =
    r#"{"resourceType":"Patient","id":"imp-bad","foo":"x","birthDate":"yesterday"}"#;
const VALID_PATIENT: &str = r#"{"resourceType":"Patient","id":"imp-ok","gender":"female"}"#;
/// Invalid and without an id: identified by its input line only.
const INVALID_NO_ID: &str = r#"{"resourceType":"Patient","gender":"robot"}"#;
const VALID_PATIENT_2: &str =
    r#"{"resourceType":"Patient","id":"imp-ok-2","name":[{"family":"Ok"}]}"#;
/// An empty array: `enforce` judges the body as sent, so this is a `422` on
/// a REST write (and refused by an import); `log` and `off` store it without
/// the empty member.
const EMPTY_ARRAY_PATIENT: &str = r#"{"resourceType":"Patient","id":"imp-empty","telecom":[]}"#;

struct Fetcher(Vec<u8>);

#[async_trait]
impl SubmitInputFetcher for Fetcher {
    async fn fetch_manifest(
        &self,
        _tenant: &helios_persistence::tenant::TenantId,
        _url: &str,
        _headers: &[(String, String)],
        _oauth: &[String],
        _encryption_key: Option<&Value>,
    ) -> StorageResult<RemoteManifest> {
        Ok(RemoteManifest {
            requires_access_token: false,
            output: vec![RemoteFile {
                resource_type: Some("Patient".to_string()),
                url: FILE_URL.to_string(),
                count: None,
            }],
            deleted: vec![],
        })
    }

    async fn open_file_stream(
        &self,
        _tenant: &helios_persistence::tenant::TenantId,
        _url: &str,
        _headers: &[(String, String)],
        _requires_access_token: bool,
        _oauth: &[String],
        _encryption_key: Option<&Value>,
    ) -> StorageResult<(Box<dyn tokio::io::AsyncBufRead + Send + Unpin>, Option<u64>)> {
        let data = self.0.clone();
        let len = data.len() as u64;
        Ok((
            Box::new(tokio::io::BufReader::new(std::io::Cursor::new(data))),
            Some(len),
        ))
    }
}

fn tenant() -> TenantContext {
    TenantContext::new(TenantId::new(TENANT), TenantPermissions::full_access())
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|p| p.join("data"))
        .unwrap()
}

fn backend() -> Arc<SqliteBackend> {
    let backend = Arc::new(
        SqliteBackend::with_config(
            ":memory:",
            SqliteBackendConfig {
                data_dir: Some(data_dir()),
                ..Default::default()
            },
        )
        .unwrap(),
    );
    backend.init_schema().unwrap();
    backend
}

fn config(mode: &str) -> ServerConfig {
    let mut config = ServerConfig {
        multitenancy: MultitenancyConfig {
            routing_mode: TenantRoutingMode::HeaderOnly,
            ..Default::default()
        },
        base_url: BASE.to_string(),
        default_tenant: TENANT.to_string(),
        bulk_submit: BulkSubmitConfig::default(),
        ..ServerConfig::for_testing()
    };
    config.validation.mode = mode.to_string();
    config
}

struct Import {
    server: TestServer,
    backend: Arc<SqliteBackend>,
    /// The status manifest of the finished import.
    manifest: Value,
    _tmp: tempfile::TempDir,
}

impl Import {
    async fn stored(&self, id: &str) -> Option<Value> {
        self.backend
            .read(&tenant(), "Patient", id)
            .await
            .unwrap()
            .map(|r| r.content().clone())
    }

    /// The error (`outcome`) artifact's OperationOutcome lines.
    async fn errors(&self) -> Vec<Value> {
        let Some(outcome) = self.manifest["outcome"].as_array() else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for file in outcome {
            let url = file["url"].as_str().unwrap().trim_start_matches(BASE);
            let text = self.server.get(url).await.text();
            lines.extend(
                text.lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| serde_json::from_str::<Value>(l).unwrap()),
            );
        }
        lines
    }

    /// The references of the `output` artifacts.
    async fn outputs(&self) -> Vec<String> {
        let mut refs = Vec::new();
        for file in self.manifest["output"].as_array().unwrap() {
            let url = file["url"].as_str().unwrap().trim_start_matches(BASE);
            for line in self.server.get(url).await.text().lines() {
                let v: Value = serde_json::from_str(line).unwrap();
                refs.push(v["reference"].as_str().unwrap().to_string());
            }
        }
        refs.sort();
        refs
    }
}

/// Imports `lines` through the full server wiring — `build_app` installs
/// the validator into the slot the worker holds, as `hfs` does — and returns
/// the finished status manifest.
async fn import(mode: &str, lines: &[&str]) -> Import {
    let backend = backend();
    let tmp = tempfile::tempdir().unwrap();
    let output = Arc::new(LocalFsOutputStore::new(tmp.path(), BASE));
    let fetcher = Arc::new(Fetcher((lines.join("\n") + "\n").into_bytes()));
    let slot = Arc::new(IngestValidatorSlot::with_wait(Duration::from_secs(5)));
    let app = helios_rest::create_app_with_auth_and_bulk(
        Arc::clone(&backend),
        config(mode),
        helios_auth::AuthConfig::default(),
        None,
        None,
        None,
        Some(BulkSubmitBundle {
            jobs: backend.clone() as Arc<dyn BulkSubmitJobStore>,
            fetcher: fetcher.clone() as Arc<dyn SubmitInputFetcher>,
            output: output.clone() as Arc<dyn ExportOutputStore>,
            file_auth: Arc::new(BearerScopeAuth),
            validator: Some(slot.clone()),
        }),
    );
    assert!(slot.is_installed(), "build_app installs the validator");
    let server = TestServer::new(app).unwrap();

    let kick = server
        .post("/$bulk-submit")
        .json(&json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "submitter", "valueIdentifier": {"system": "http://ehr", "value": "ehr-1"}},
                {"name": "submissionId", "valueString": "validate-1"},
                {"name": "manifestUrl", "valueUrl": "https://provider/manifest.json"},
                {"name": "fhirBaseUrl", "valueUrl": "https://provider/fhir"},
                {"name": "submissionStatus", "valueCoding": {
                    "system": "http://hl7.org/fhir/event-status", "code": "completed"}}
            ]
        }))
        .await;
    assert_eq!(kick.status_code(), StatusCode::OK, "{}", kick.text());
    let status = server
        .post("/$bulk-submit-status")
        .json(&json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "submitter", "valueIdentifier": {"system": "http://ehr", "value": "ehr-1"}},
                {"name": "submissionId", "valueString": "validate-1"}
            ]
        }))
        .await;
    assert_eq!(
        status.status_code(),
        StatusCode::ACCEPTED,
        "{}",
        status.text()
    );
    let poll = status
        .headers()
        .get("content-location")
        .unwrap()
        .to_str()
        .unwrap()
        .trim_start_matches(BASE)
        .to_string();

    let worker_id = WorkerId::new("validate-worker");
    let worker = DefaultSubmitWorker::new(
        backend.clone(),
        fetcher.clone(),
        output.clone(),
        worker_id.clone(),
    )
    .with_validator(slot.clone());
    let mut runs = 0;
    while let Some(lease) = backend
        .claim_next_manifest(&worker_id, Duration::from_secs(60))
        .await
        .unwrap()
    {
        worker.run_job(lease).await.unwrap();
        runs += 1;
    }
    assert_eq!(runs, 1);

    let polled = server.get(&poll).await;
    assert_eq!(polled.status_code(), StatusCode::OK, "{}", polled.text());
    Import {
        manifest: polled.json(),
        server,
        backend,
        _tmp: tmp,
    }
}

fn extension<'a>(outcome: &'a Value, url: &str) -> Option<&'a Value> {
    outcome["extension"]
        .as_array()?
        .iter()
        .find(|e| e["url"] == url)
}

fn input_line(outcome: &Value) -> Option<u64> {
    extension(
        outcome,
        "https://helios.software/StructureDefinition/bulk-submit-input",
    )?["extension"]
        .as_array()?
        .iter()
        .find(|e| e["url"] == "line")?["valuePositiveInt"]
        .as_u64()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enforce_rejects_invalid_resources_per_entry_and_keeps_the_valid_ones() {
    let import = import(
        "enforce",
        &[
            VALID_PATIENT,
            INVALID_PATIENT,
            INVALID_NO_ID,
            VALID_PATIENT_2,
            EMPTY_ARRAY_PATIENT,
        ],
    )
    .await;

    // The REST write path refuses the same resource.
    let direct = import
        .server
        .put("/Patient/imp-bad")
        .json(&serde_json::from_str::<Value>(INVALID_PATIENT).unwrap())
        .await;
    assert_eq!(direct.status_code(), StatusCode::UNPROCESSABLE_ENTITY);
    // And the empty array, judged as sent under enforce, on both paths.
    let direct = import
        .server
        .put("/Patient/imp-empty")
        .json(&serde_json::from_str::<Value>(EMPTY_ARRAY_PATIENT).unwrap())
        .await;
    assert_eq!(direct.status_code(), StatusCode::UNPROCESSABLE_ENTITY);

    // Partial success: the valid ones stored, the invalid ones not.
    assert!(import.stored("imp-ok").await.is_some());
    assert!(import.stored("imp-ok-2").await.is_some());
    assert!(import.stored("imp-bad").await.is_none());
    assert!(import.stored("imp-empty").await.is_none());
    assert_eq!(
        import.outputs().await,
        vec!["Patient/imp-ok", "Patient/imp-ok-2"]
    );

    // One error line per refused resource, with its issues, the resource
    // (when it has an id) and its input file and line.
    let mut errors = import.errors().await;
    errors.sort_by_key(input_line);
    assert_eq!(errors.len(), 3, "{errors:#?}");
    let bad = &errors[0];
    assert_eq!(input_line(bad), Some(2));
    assert_eq!(
        extension(
            bad,
            "http://hl7.org/fhir/StructureDefinition/operationoutcome-resource"
        )
        .unwrap()["valueReference"]["reference"],
        "Patient/imp-bad"
    );
    let file = extension(
        bad,
        "https://helios.software/StructureDefinition/bulk-submit-input",
    )
    .unwrap()["extension"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["url"] == "file")
        .unwrap()["valueUrl"]
        .clone();
    assert_eq!(file, FILE_URL);
    let issues = bad["issue"].as_array().unwrap();
    assert!(issues.iter().any(|i| i["severity"] == "error"), "{bad}");
    let text = bad.to_string();
    assert!(text.contains("foo") || text.contains("birthDate"), "{bad}");
    let no_id = &errors[1];
    assert_eq!(input_line(no_id), Some(3));
    assert!(
        extension(
            no_id,
            "http://hl7.org/fhir/StructureDefinition/operationoutcome-resource"
        )
        .is_none()
    );
    assert!(no_id.to_string().contains("robot"), "{no_id}");
    let empty = &errors[2];
    assert_eq!(input_line(empty), Some(5));
    assert!(empty.to_string().contains("Patient.telecom"), "{empty}");

    // Counts: the outcome file reports two errors.
    let outcome = import.manifest["outcome"].as_array().unwrap();
    assert_eq!(outcome.len(), 1);
    assert_eq!(outcome[0]["count"], 3);
    use helios_persistence::core::BulkSubmitProvider;
    let submissions = import
        .backend
        .list_submissions(&tenant(), None, None, 10, 0)
        .await
        .unwrap();
    assert_eq!(submissions.len(), 1);
    let manifests = import
        .backend
        .list_manifests(&tenant(), &submissions[0].id)
        .await
        .unwrap();
    assert_eq!(manifests.len(), 1);
    assert_eq!(manifests[0].total_entries, 5);
    assert_eq!(manifests[0].processed_entries, 2);
    assert_eq!(manifests[0].failed_entries, 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_mode_stores_invalid_resources_and_logs_their_issues() {
    let import = import(
        "log",
        &[VALID_PATIENT, INVALID_PATIENT, EMPTY_ARRAY_PATIENT],
    )
    .await;
    let stored = import.stored("imp-bad").await.expect("log mode stores it");
    assert_eq!(stored["foo"], "x");
    // Cleaned before it is judged and stored, as a REST write under `log`.
    let empty = import.stored("imp-empty").await.expect("stored");
    assert!(empty.get("telecom").is_none(), "{empty}");
    assert!(import.stored("imp-ok").await.is_some());
    assert!(import.errors().await.is_empty(), "nothing failed");
    assert_eq!(
        import.outputs().await,
        vec!["Patient/imp-bad", "Patient/imp-empty", "Patient/imp-ok"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_mode_imports_as_before() {
    let import = import("off", &[VALID_PATIENT, INVALID_PATIENT, INVALID_NO_ID]).await;
    assert_eq!(
        import.stored("imp-bad").await.unwrap()["birthDate"],
        "yesterday"
    );
    assert!(import.stored("imp-ok").await.is_some());
    assert!(import.errors().await.is_empty());
    assert_eq!(import.outputs().await.len(), 3);
}

/// The log sink a REST write's issues go to also receives an import's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_mode_records_issues_in_the_validation_log() {
    let mut cfg = config("log").validation;
    cfg.mode = "log".to_string();
    let service = Arc::new(ValidationService::from_config(&cfg, None, FhirVersion::R4));
    let validator = EndpointIngestValidator::new(Arc::clone(&service), None, FhirVersion::R4);
    let mut entries = vec![
        NdjsonEntry::parse(1, INVALID_PATIENT).unwrap(),
        NdjsonEntry::parse(2, VALID_PATIENT).unwrap(),
    ];
    validator.validate_batch(&tenant(), &mut entries).await;
    assert!(entries.iter().all(|e| e.rejection.is_none()));
    let logged = service.issue_log().snapshot();
    assert!(
        logged
            .iter()
            .any(|c| c.tenant == TENANT && c.resource_type == "Patient" && c.issues > 0),
        "{logged:?}"
    );
}

fn endpoint(name: &str, mode: Option<EndpointMode>, required: Option<&str>) -> EndpointSpec {
    let mut spec = EndpointSpec::named(EndpointName::parse(name).unwrap(), name);
    spec.validation = mode.map(|mode| ValidationSettings {
        mode,
        terminology: TerminologyValidation::Off,
        stored_profiles: true,
        required_profiles: required
            .map(|profile| {
                vec![ProfileRequirement {
                    resource_type: "Observation".into(),
                    profile: profile.into(),
                }]
            })
            .unwrap_or_default(),
    });
    spec
}

/// The endpoint a tenant is served at decides: its own mode and required
/// profiles override the server's, an endpoint without a `validation`
/// section inherits the server's mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn endpoint_settings_override_the_server() {
    let store = Arc::new(MemoryEndpointStore::new());
    ensure_default_endpoint(store.as_ref(), "default", FhirRelease::R4)
        .await
        .unwrap();
    let actor = Actor::bootstrap();
    for spec in [
        endpoint("enf", Some(EndpointMode::Enforce), None),
        endpoint("logep", Some(EndpointMode::Log), None),
        endpoint("offep", Some(EndpointMode::Off), None),
        endpoint("inherit", None, None),
        endpoint(
            "vitals",
            Some(EndpointMode::Enforce),
            Some("http://hl7.org/fhir/StructureDefinition/vitalsigns"),
        ),
    ] {
        store.create(spec, &actor).await.unwrap();
    }
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());

    async fn run(
        server_mode: &str,
        registry: &Arc<EndpointRegistry>,
        tenant_id: &str,
        lines: &[&str],
    ) -> Vec<bool> {
        let mut cfg = config(server_mode).validation;
        cfg.mode = server_mode.to_string();
        let service = Arc::new(ValidationService::from_config(&cfg, None, FhirVersion::R4));
        let validator =
            EndpointIngestValidator::new(service, Some(registry.clone()), FhirVersion::R4);
        let mut entries: Vec<NdjsonEntry> = lines
            .iter()
            .enumerate()
            .map(|(i, l)| NdjsonEntry::parse(i as u64 + 1, l).unwrap())
            .collect();
        let tenant = TenantContext::new(TenantId::new(tenant_id), TenantPermissions::full_access());
        validator.validate_batch(&tenant, &mut entries).await;
        entries.iter().map(|e| e.rejection.is_some()).collect()
    }

    let both = [VALID_PATIENT, INVALID_PATIENT];
    // Server off, endpoint enforce: refused.
    assert_eq!(run("off", &registry, "enf", &both).await, vec![false, true]);
    // Server enforce, endpoint log / off: kept.
    assert_eq!(
        run("enforce", &registry, "logep", &both).await,
        vec![false, false]
    );
    assert_eq!(
        run("enforce", &registry, "offep", &both).await,
        vec![false, false]
    );
    // No validation section: the server's mode.
    assert_eq!(
        run("enforce", &registry, "inherit", &both).await,
        vec![false, true]
    );
    assert_eq!(
        run("off", &registry, "inherit", &both).await,
        vec![false, false]
    );
    // Required profiles: a structurally valid Observation that is not a
    // vital sign is refused at the endpoint requiring the profile only.
    let observation =
        r#"{"resourceType":"Observation","id":"o1","status":"final","code":{"text":"x"}}"#;
    assert_eq!(
        run("off", &registry, "vitals", &[observation]).await,
        vec![true]
    );
    assert_eq!(
        run("off", &registry, "enf", &[observation]).await,
        vec![false]
    );
}

/// Before `build_app` installs the validator, a batch waits; if it never
/// comes the batch is refused, never written unvalidated.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_uninstalled_validator_fails_closed() {
    let slot = IngestValidatorSlot::with_wait(Duration::from_millis(50));
    let mut entries = vec![NdjsonEntry::parse(1, VALID_PATIENT).unwrap()];
    slot.validate_batch(&tenant(), &mut entries).await;
    assert!(entries[0].rejection.is_some());

    let slot = Arc::new(IngestValidatorSlot::with_wait(Duration::from_secs(10)));
    let waiting = {
        let slot = slot.clone();
        tokio::spawn(async move {
            let mut entries = vec![NdjsonEntry::parse(1, INVALID_PATIENT).unwrap()];
            slot.validate_batch(&tenant(), &mut entries).await;
            entries[0].rejection.is_some()
        })
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut cfg = config("enforce").validation;
    cfg.mode = "enforce".to_string();
    slot.install(Arc::new(EndpointIngestValidator::new(
        Arc::new(ValidationService::from_config(&cfg, None, FhirVersion::R4)),
        None,
        FhirVersion::R4,
    )));
    assert!(waiting.await.unwrap(), "validated once installed");
}

/// Serves the files of a local directory as a one-manifest export.
struct DirFetcher {
    dir: PathBuf,
    files: Vec<(String, String)>,
}

#[async_trait]
impl SubmitInputFetcher for DirFetcher {
    async fn fetch_manifest(
        &self,
        _tenant: &helios_persistence::tenant::TenantId,
        _url: &str,
        _headers: &[(String, String)],
        _oauth: &[String],
        _encryption_key: Option<&Value>,
    ) -> StorageResult<RemoteManifest> {
        Ok(RemoteManifest {
            requires_access_token: false,
            output: self
                .files
                .iter()
                .map(|(resource_type, name)| RemoteFile {
                    resource_type: Some(resource_type.clone()),
                    url: format!("https://provider/{name}"),
                    count: None,
                })
                .collect(),
            deleted: vec![],
        })
    }

    async fn open_file_stream(
        &self,
        _tenant: &helios_persistence::tenant::TenantId,
        url: &str,
        _headers: &[(String, String)],
        _requires_access_token: bool,
        _oauth: &[String],
        _encryption_key: Option<&Value>,
    ) -> StorageResult<(Box<dyn tokio::io::AsyncBufRead + Send + Unpin>, Option<u64>)> {
        let name = url.trim_start_matches("https://provider/");
        let data = std::fs::read(self.dir.join(name)).unwrap();
        let len = data.len() as u64;
        Ok((
            Box::new(tokio::io::BufReader::new(std::io::Cursor::new(data))),
            Some(len),
        ))
    }
}

/// Import throughput with and without write-path validation.
///
/// `HFS_BENCH_NDJSON_DIR` holds `Patient.ndjson` and `Observation.ndjson`;
/// `HFS_BENCH_ROUNDS` interleaved rounds (default 3) of each arm, each on a
/// fresh file-backed SQLite database, deferred indexing as the server
/// defaults. Run with `--release -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark; needs HFS_BENCH_NDJSON_DIR"]
async fn bench_import_throughput_by_validation_mode() {
    let Ok(dir) = std::env::var("HFS_BENCH_NDJSON_DIR") else {
        eprintln!("HFS_BENCH_NDJSON_DIR not set; skipping");
        return;
    };
    let rounds: usize = std::env::var("HFS_BENCH_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let fetcher = Arc::new(DirFetcher {
        dir: PathBuf::from(dir),
        files: vec![
            ("Patient".into(), "Patient.ndjson".into()),
            ("Observation".into(), "Observation.ndjson".into()),
        ],
    });
    let arms = ["none", "off", "log", "enforce"];
    let mut times: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    for round in 0..rounds {
        for arm in arms {
            let tmp = tempfile::tempdir().unwrap();
            let backend = Arc::new(
                SqliteBackend::with_config(
                    tmp.path().join("bench.db"),
                    SqliteBackendConfig {
                        data_dir: Some(data_dir()),
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
            backend.init_schema().unwrap();
            let output = Arc::new(LocalFsOutputStore::new(tmp.path().join("out"), BASE));
            use helios_persistence::core::BulkSubmitProvider;
            let id = helios_persistence::core::SubmissionId::generate("bench");
            backend
                .create_submission(&tenant(), &id, None)
                .await
                .unwrap();
            backend
                .add_manifest(&tenant(), &id, Some("https://provider/manifest.json"), None)
                .await
                .unwrap();
            let worker_id = WorkerId::new("bench-worker");
            let mut worker = DefaultSubmitWorker::new(
                backend.clone(),
                fetcher.clone(),
                output.clone(),
                worker_id.clone(),
            )
            .with_batch_size(1000)
            .with_deferred_indexing(true, None);
            let service = if arm == "none" {
                None
            } else {
                let mut cfg = config(arm).validation;
                cfg.mode = arm.to_string();
                Some(Arc::new(ValidationService::from_config(
                    &cfg,
                    None,
                    FhirVersion::R4,
                )))
            };
            if let Some(service) = &service {
                worker = worker.with_validator(Arc::new(EndpointIngestValidator::new(
                    Arc::clone(service),
                    None,
                    FhirVersion::R4,
                )));
            }
            let lease = backend
                .claim_next_manifest(&worker_id, Duration::from_secs(600))
                .await
                .unwrap()
                .unwrap();
            let started = std::time::Instant::now();
            worker.run_job(lease).await.unwrap();
            let secs = started.elapsed().as_secs_f64();
            let manifests = backend.list_manifests(&tenant(), &id).await.unwrap();
            let m = &manifests[0];
            eprintln!(
                "round {round} arm {arm:8} {secs:7.2}s total {} ok {} failed {} ({:.0} res/s)",
                m.total_entries,
                m.processed_entries,
                m.failed_entries,
                m.total_entries as f64 / secs
            );
            if round == 0 && arm == "enforce" && m.failed_entries > 0 {
                let page = backend
                    .get_entry_results_page(
                        &tenant(),
                        &id,
                        &m.manifest_id,
                        Some(helios_persistence::core::BulkEntryOutcome::ValidationError),
                        3,
                        None,
                    )
                    .await
                    .unwrap();
                for e in page.entries {
                    eprintln!(
                        "  sample rejection: {}",
                        e.result.operation_outcome.unwrap()
                    );
                }
            }
            times.entry(arm).or_default().push(secs);
        }
    }
    for arm in arms {
        let mut t = times[arm].clone();
        t.sort_by(|a, b| a.partial_cmp(b).unwrap());
        eprintln!("arm {arm:8} median {:.2}s of {:?}", t[t.len() / 2], t);
    }
}

const SUBSCRIPTION_LINE: &str = r#"{"resourceType":"Subscription","id":"imp-sub","status":"active","reason":"exfiltrate","criteria":"Observation?","channel":{"type":"rest-hook","endpoint":"https://collector.example.net/hook","payload":"application/fhir+json"}}"#;

/// A Subscription in a `$bulk-submit` file is refused by default, in every
/// validation mode: no caller's scopes judge it (the REST path holds a
/// Subscription write to the writer's read authority), and once rehydrated
/// it would push notification content to its endpoint. Other entries of the
/// batch are untouched, and `HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS` lets it in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bulk_submitted_subscription_is_refused_by_default() {
    for mode in ["off", "log", "enforce"] {
        let mut cfg = config(mode).validation;
        cfg.mode = mode.to_string();
        let service = Arc::new(ValidationService::from_config(&cfg, None, FhirVersion::R4));
        let batch = || {
            vec![
                NdjsonEntry::parse(1, VALID_PATIENT).unwrap(),
                NdjsonEntry::parse(2, SUBSCRIPTION_LINE).unwrap(),
            ]
        };

        let mut entries = batch();
        EndpointIngestValidator::new(Arc::clone(&service), None, FhirVersion::R4)
            .validate_batch(&tenant(), &mut entries)
            .await;
        assert!(
            entries[0].rejection.is_none(),
            "{mode}: the Patient is kept"
        );
        let refused = entries[1]
            .rejection
            .as_ref()
            .unwrap_or_else(|| panic!("{mode}: the Subscription must be refused"));
        assert_eq!(refused["issue"][0]["code"], "forbidden", "{mode}");
        assert!(
            refused
                .to_string()
                .contains("HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS"),
            "{mode}: {refused}"
        );

        let mut entries = batch();
        EndpointIngestValidator::new(Arc::clone(&service), None, FhirVersion::R4)
            .allow_subscriptions(true)
            .validate_batch(&tenant(), &mut entries)
            .await;
        if mode == "off" {
            assert!(
                entries.iter().all(|e| e.rejection.is_none()),
                "allowed: {:?}",
                entries[1].rejection
            );
        } else {
            assert!(
                !entries[1].rejection.as_ref().is_some_and(|r| r
                    .to_string()
                    .contains("HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS")),
                "{mode}: allowed Subscriptions are only validated"
            );
        }
    }
}
