//! `$reindex` job records: every rebuild is a recorded job (mode, scope,
//! per-type table, what it cleared), listed by
//! `GET /$reindex-status?_history=true`, kept across a restart, reported as
//! interrupted when its process stopped, and audited in the tenant when no
//! audit sink is configured.
//!
//! The full app over SQLite (in memory, or a file for the restart case), as
//! `hfs` wires it: freshness and job records in the backend's database.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::TestServer;
use flate2::{Compression, write::GzEncoder};
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_persistence::core::ResourceStorage;
use helios_persistence::search::ReindexOperation;
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use helios_rest::config::{PackageConfig, RegistryMode};
use helios_rest::{OperationsBundle, ServerConfig};
use serde_json::{Value, json};

const CONTENT_TYPE: HeaderName = HeaderName::from_static("content-type");

#[allow(dead_code)]
fn tar_bytes(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, body) in members {
        let mut header = [0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", body.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(body);
        out.extend(std::iter::repeat_n(0u8, (512 - body.len() % 512) % 512));
    }
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

/// A package shipping `resources` (`(file name, resource)`).
#[allow(dead_code)]
fn package(name: &str, version: &str, resources: &[(&str, Value)]) -> Vec<u8> {
    let manifest = json!({
        "name": name, "version": version, "fhirVersions": ["4.0.1"],
        "title": format!("{name} title"), "canonical": "http://acme.org",
        "dependencies": {"hl7.fhir.r4.core": "4.0.1"},
    })
    .to_string();
    let bodies: Vec<(String, String)> = resources
        .iter()
        .map(|(p, r)| (format!("package/{p}"), r.to_string()))
        .collect();
    let mut members: Vec<(&str, &[u8])> = vec![("package/package.json", manifest.as_bytes())];
    for (p, b) in &bodies {
        members.push((p.as_str(), b.as_bytes()));
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(&tar_bytes(&members)).unwrap();
    gz.finish().unwrap()
}

fn search_parameter(id: &str, code: &str, base: &[&str], expression: &str) -> Value {
    json!({
        "resourceType": "SearchParameter", "id": id,
        "url": format!("http://acme.org/SearchParameter/{id}"),
        "name": code, "status": "active", "code": code, "base": base,
        "type": "token", "expression": expression,
        "description": format!("{code} search")
    })
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../data")
        .canonicalize()
        .expect("repo data dir")
}

fn backend(path: &str) -> Arc<SqliteBackend> {
    let backend = SqliteBackend::with_config(
        path,
        SqliteBackendConfig {
            data_dir: Some(data_dir()),
            ..Default::default()
        },
    )
    .expect("sqlite");
    backend.init_schema().expect("schema");
    Arc::new(backend)
}

struct Harness {
    server: TestServer,
    op: Arc<ReindexOperation>,
    _cache: tempfile::TempDir,
}

fn server_with(backend: Arc<SqliteBackend>, stale_after: Duration) -> Harness {
    let cache = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        seed_conformance: false,
        request_timeout: 60,
        packages: PackageConfig {
            admin_ui: true,
            registry: RegistryMode::Off,
            cache_dir: Some(cache.path().to_path_buf()),
            ..PackageConfig::default()
        },
        ..ServerConfig::for_testing()
    };
    // As `hfs` wires it: the record persists in the backend's own database.
    let op = Arc::new(
        ReindexOperation::new(backend.clone(), backend.tenant_registries().clone())
            .with_freshness_store(backend.reindex_freshness_store())
            .with_stale_after(stale_after)
            .with_job_store(backend.reindex_job_store()),
    );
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
            reindex: Some(op.clone()),
            ..OperationsBundle::default()
        },
    );
    Harness {
        server: TestServer::new(app).unwrap(),
        op,
        _cache: cache,
    }
}

fn server(backend: Arc<SqliteBackend>) -> Harness {
    server_with(backend, Duration::from_secs(20))
}

#[allow(dead_code)]
fn default_tenant() -> TenantContext {
    TenantContext::new(
        TenantId::new(ServerConfig::for_testing().default_tenant),
        TenantPermissions::full_access(),
    )
}

async fn put(server: &TestServer, resource: Value) {
    let path = format!(
        "/{}/{}",
        resource["resourceType"].as_str().unwrap(),
        resource["id"].as_str().unwrap()
    );
    let r = server
        .put(&path)
        .add_header(
            CONTENT_TYPE,
            HeaderValue::from_static("application/fhir+json"),
        )
        .json(&resource)
        .await;
    assert!(
        r.status_code().is_success(),
        "PUT {path}: {} {}",
        r.status_code(),
        r.text()
    );
}

async fn seed(server: &TestServer, resource_type: &str, n: usize) {
    for i in 0..n {
        let id = format!("{}-{i}", resource_type.to_lowercase());
        let resource = match resource_type {
            "Patient" => json!({"resourceType": "Patient", "id": id, "gender": "female"}),
            "Observation" => json!({"resourceType": "Observation", "id": id,
                                    "status": "final", "code": {"text": "x"}}),
            "Condition" => json!({"resourceType": "Condition", "id": id,
                                  "subject": {"reference": "Patient/patient-0"}}),
            other => json!({"resourceType": other, "id": id}),
        };
        put(server, resource).await;
    }
}

async fn status(server: &TestServer) -> Value {
    let r = server.get("/$reindex-status").await;
    r.assert_status_ok();
    r.json()
}

fn part<'a>(p: &'a Value, name: &str) -> Vec<&'a Value> {
    p.get("parameter")
        .or_else(|| p.get("part"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x["name"] == name)
        .collect()
}

fn pending(body: &Value) -> Option<&Value> {
    part(body, "pending").into_iter().next()
}

/// `(resourceType, resources)` of the pending types.
#[allow(dead_code)]
fn pending_types(body: &Value) -> Vec<(String, i64)> {
    pending(body)
        .map(|p| {
            part(p, "type")
                .into_iter()
                .map(|t| {
                    (
                        part(t, "resourceType")[0]["valueCode"]
                            .as_str()
                            .unwrap()
                            .to_string(),
                        part(t, "resources")[0]["valueInteger"].as_i64().unwrap(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `(package, kind, count, codes)` of the pending reasons.
#[allow(dead_code)]
fn reasons(body: &Value) -> Vec<(Option<String>, String, i64, Vec<String>)> {
    pending(body)
        .map(|p| {
            part(p, "reason")
                .into_iter()
                .map(|r| {
                    (
                        part(r, "package")
                            .first()
                            .map(|x| x["valueString"].as_str().unwrap().to_string()),
                        part(r, "kind")[0]["valueCode"]
                            .as_str()
                            .unwrap()
                            .to_string(),
                        part(r, "count")[0]["valueInteger"].as_i64().unwrap(),
                        part(r, "code")
                            .into_iter()
                            .map(|c| c["valueCode"].as_str().unwrap().to_string())
                            .collect(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Waits for a job to end; returns its final status body.
async fn wait(server: &TestServer, job_id: &str) -> Value {
    for _ in 0..300 {
        let r = server.get(&format!("/$reindex-status/{job_id}")).await;
        let body: Value = r.json();
        let state = part(&body, "status")[0]["valueCode"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !matches!(state.as_str(), "queued" | "inprogress") {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("reindex job {job_id} did not end");
}

async fn kickoff(server: &TestServer, path: &str, body: Option<Value>) -> String {
    let mut request = server.post(path);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let r = request.await;
    r.assert_status(StatusCode::ACCEPTED);
    let body: Value = r.json();
    part(&body, "jobId")[0]["valueString"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn rebuild_pending(server: &TestServer) -> Value {
    let id = kickoff(
        server,
        "/$reindex",
        Some(json!({"resourceType": "Parameters", "parameter": [{"name": "pending", "valueBoolean": true}]})),
    )
    .await;
    let done = wait(server, &id).await;
    assert_eq!(part(&done, "status")[0]["valueCode"], "completed", "{done}");
    done
}

fn value(p: &Value, name: &str) -> Value {
    let found = part(p, name);
    let x = found.first().unwrap_or_else(|| panic!("no {name} in {p}"));
    x.as_object()
        .unwrap()
        .iter()
        .find(|(k, _)| k.starts_with("value"))
        .map(|(_, v)| v.clone())
        .unwrap()
}

async fn history(server: &TestServer) -> Vec<Value> {
    let r = server.get("/$reindex-status?_history=true").await;
    r.assert_status_ok();
    let body: Value = r.json();
    part(&body, "job").into_iter().cloned().collect()
}

#[tokio::test]
async fn every_rebuild_is_a_job_listed_newest_first_with_its_record() {
    let h = server(backend(":memory:"));
    seed(&h.server, "Patient", 2).await;
    seed(&h.server, "Observation", 1).await;
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
    )
    .await;
    assert!(history(&h.server).await.is_empty());

    // The head button's rebuild: mode pending, scope = the pending types.
    let pending_job = rebuild_pending(&h.server).await;
    assert_eq!(value(&pending_job, "jobStatus"), "succeeded");
    assert_eq!(value(&pending_job, "mode"), "pending");
    assert_eq!(value(&pending_job, "scopeType"), "Patient");
    assert!(
        part(&pending_job, "startedBy").is_empty(),
        "no auth: nobody"
    );
    let types = part(&pending_job, "type");
    assert_eq!(types.len(), 1);
    assert_eq!(value(types[0], "resourceType"), "Patient");
    assert_eq!(value(types[0], "status"), "completed");
    assert_eq!(value(types[0], "processed"), 2);
    let cleared = part(&pending_job, "cleared");
    assert_eq!(value(cleared[0], "resourceType"), "Patient");

    // A whole rebuild clears the tenant.
    let id = kickoff(&h.server, "/$reindex", None).await;
    let whole = wait(&h.server, &id).await;
    assert_eq!(value(&whole, "mode"), "whole");
    assert!(part(&whole, "scopeType").is_empty());
    assert_eq!(value(part(&whole, "cleared")[0], "tenant"), true);
    // Every type with data (the rebuilds' own AuditEvents included).
    let names: Vec<Value> = part(&whole, "type")
        .iter()
        .map(|t| value(t, "resourceType"))
        .collect();
    assert!(
        names.contains(&json!("Patient")) && names.contains(&json!("Observation")),
        "{whole}"
    );

    // A type route and an id range.
    let id = kickoff(&h.server, "/Observation/$reindex", None).await;
    let typed = wait(&h.server, &id).await;
    assert_eq!(value(&typed, "mode"), "types");
    let id = kickoff(
        &h.server,
        "/Patient/$reindex",
        Some(json!({"resourceType": "Parameters", "parameter": [{"name": "idStart", "valueString": "patient-1"}]})),
    )
    .await;
    let range = wait(&h.server, &id).await;
    assert_eq!(value(&range, "mode"), "range");
    assert!(
        part(&range, "cleared").is_empty(),
        "a partial rebuild clears nothing"
    );

    // The history: newest first, light (no per-type table or errors).
    let jobs = history(&h.server).await;
    let modes: Vec<Value> = jobs.iter().map(|j| value(j, "mode")).collect();
    assert_eq!(modes, ["range", "types", "whole", "pending"]);
    for j in &jobs {
        assert!(
            part(j, "type").is_empty() && part(j, "error").is_empty(),
            "{j}"
        );
        assert!(!part(j, "createdAt").is_empty());
    }
    let r = h
        .server
        .get("/$reindex-status?_history=true&_count=2")
        .await;
    let body: Value = r.json();
    assert_eq!(part(&body, "job").len(), 2);
    h.server
        .get("/$reindex-status?_history=maybe")
        .await
        .assert_status(StatusCode::BAD_REQUEST);

    // Without `_history` the answer keeps its shape: the latest job.
    let current = status(&h.server).await;
    assert_eq!(value(&current, "mode"), "range");
    assert!(part(&current, "job").is_empty());
}

#[tokio::test]
async fn the_job_history_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hfs.db");
    let path = path.to_str().unwrap();
    let id;
    {
        let h = server(backend(path));
        seed(&h.server, "Patient", 2).await;
        id = kickoff(&h.server, "/$reindex", None).await;
        wait(&h.server, &id).await;
        // The final record is written after the job reads completed.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let h = server(backend(path));
    let jobs = history(&h.server).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(value(&jobs[0], "jobId"), id.as_str());
    let r = h.server.get(&format!("/$reindex-status/{id}")).await;
    r.assert_status_ok();
    let job: Value = r.json();
    assert_eq!(value(&job, "jobStatus"), "succeeded");
    assert!(
        part(&job, "type")
            .iter()
            .any(|t| value(t, "resourceType") == "Patient"),
        "{job}"
    );
    // The latest job is the current one after a restart too.
    assert_eq!(value(&status(&h.server).await, "jobId"), id.as_str());
    // Nothing left to cancel in a finished job: accepted, unchanged.
    h.server
        .delete(&format!("/$reindex-status/{id}"))
        .await
        .assert_status(StatusCode::ACCEPTED);
    h.server
        .delete("/$reindex-status/no-such-job")
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_rebuild_running_when_the_server_stopped_is_interrupted_and_its_types_stay_pending() {
    use helios_persistence::core::ReindexJobStore;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hfs.db");
    let path = path.to_str().unwrap();
    {
        let b = backend(path);
        let h = server(b.clone());
        seed(&h.server, "Patient", 2).await;
        put(
            &h.server,
            search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
        )
        .await;
        // The record a process leaves when it stops mid-rebuild.
        let tenant = ServerConfig::for_testing().default_tenant;
        let doc = json!({
            "job_id": "stopped-1", "tenant_id": tenant, "status": "inprogress",
            "total_resources": 2, "processed_resources": 1, "entries_created": 1,
            "errors": [], "started_at": chrono::Utc::now().to_rfc3339(),
            "completed_at": null, "error_message": null, "current_resource_type": "Patient",
            "created_at": chrono::Utc::now().to_rfc3339(), "mode": "pending",
            "scope_types": ["Patient"],
            "types": [{"resource_type": "Patient", "status": "running", "total": 2, "processed": 1}]
        });
        b.save_reindex_job(
            &tenant,
            "stopped-1",
            "inprogress",
            doc["created_at"].as_str().unwrap(),
            &doc,
        )
        .await
        .unwrap();
    }
    // The next process: once the record is stale the job is interrupted.
    let h = server_with(backend(path), Duration::ZERO);
    let r = h.server.get("/$reindex-status/stopped-1").await;
    r.assert_status_ok();
    let job: Value = r.json();
    assert_eq!(value(&job, "status"), "failed");
    assert_eq!(value(&job, "jobStatus"), "failed");
    assert_eq!(value(&job, "interrupted"), true);
    assert_eq!(value(&job, "errorCode"), "reindex_interrupted");
    assert_eq!(value(part(&job, "type")[0], "status"), "failed");
    // Its types are still pending.
    assert_eq!(
        pending_types(&status(&h.server).await),
        vec![("Patient".to_string(), 2)]
    );
    // And it is recorded so.
    assert!(h.op.recover_interrupted_jobs().await <= 1);
    let jobs = history(&h.server).await;
    assert_eq!(value(&jobs[0], "interrupted"), true);
}

#[tokio::test]
async fn rebuilds_are_audited_in_the_tenant_without_an_audit_sink() {
    let h = server(backend(":memory:"));
    seed(&h.server, "Patient", 1).await;
    let id = kickoff(&h.server, "/$reindex", None).await;
    wait(&h.server, &id).await;
    let mut found = Vec::new();
    for _ in 0..100 {
        let r = h.server.get("/AuditEvent?_count=50").await;
        r.assert_status_ok();
        let bundle: Value = r.json();
        found = bundle["entry"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|e| e["resource"].to_string())
            .filter(|t| t.contains(&id))
            .collect();
        if found.len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(found.len(), 2, "start and end: {found:#?}");
    assert!(
        found
            .iter()
            .any(|e| e.contains("Search index rebuild started")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|e| e.contains("Search index rebuild succeeded")),
        "{found:#?}"
    );
}
