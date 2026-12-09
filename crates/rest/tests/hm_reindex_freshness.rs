//! Search-index freshness: which resource types a SearchParameter change left
//! stale, reported by `GET /$reindex-status` as `pending`, rebuilt by
//! `POST /$reindex` with `pending = true`, and cleared per type by a clean
//! rebuild — persisted, so it survives a restart.
//!
//! The full app over SQLite (in memory, or a file for the restart case) with
//! `$reindex` and the package admin API wired; packages arrive as uploaded
//! `.tgz` (registry off).

use std::io::Write;
use std::path::{Path, PathBuf};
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

fn server(backend: Arc<SqliteBackend>) -> Harness {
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
    // With an audit sink (discarding), as a deployment with auditing has:
    // without one the rebuilds' AuditEvents are stored in the tenant, a type
    // with data these tests do not count on.
    let op = Arc::new(
        ReindexOperation::new(backend.clone(), backend.tenant_registries().clone())
            .with_freshness_store(backend.reindex_freshness_store())
            .with_audit(Arc::new(helios_audit::NullSink), "Device/test"),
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

#[tokio::test]
async fn a_package_install_with_search_parameters_leaves_the_bases_with_data_pending() {
    let h = server(backend(":memory:"));
    // Nothing changed: no `pending` at all (the shape is unchanged).
    seed(&h.server, "Observation", 3).await;
    seed(&h.server, "Patient", 2).await;
    let body = status(&h.server).await;
    assert!(pending(&body).is_none(), "{body}");

    let tgz = package(
        "acme.sp",
        "1.0.0",
        &[
            (
                "SearchParameter-obs-flag.json",
                search_parameter(
                    "obs-flag",
                    "flag",
                    &["Observation", "Condition"],
                    "Observation.status",
                ),
            ),
            (
                "SearchParameter-obs-kind.json",
                search_parameter("obs-kind", "kind", &["Observation"], "Observation.code"),
            ),
        ],
    );
    let r = h
        .server
        .post("/admin/packages?wait=30")
        .add_header(CONTENT_TYPE, HeaderValue::from_static("application/gzip"))
        .bytes(tgz.into())
        .await;
    r.assert_status(StatusCode::OK);
    let r = h
        .server
        .post("/admin/packages?wait=30")
        .json(&json!({"package": "acme.sp#1.0.0"}))
        .await;
    r.assert_status(StatusCode::OK);
    let job: Value = r.json();
    assert_eq!(job["status"], "succeeded", "{job}");

    // Observation holds data: pending, with its count. Condition holds none
    // (trivially fresh) and Patient has no changed parameter.
    let body = status(&h.server).await;
    assert_eq!(
        pending_types(&body),
        vec![("Observation".to_string(), 3)],
        "{body}"
    );
    let p = pending(&body).unwrap();
    assert_eq!(part(p, "resources")[0]["valueInteger"], 3);
    assert!(
        chrono::DateTime::parse_from_rfc3339(part(p, "since")[0]["valueInstant"].as_str().unwrap())
            .is_ok()
    );
    assert_eq!(
        reasons(&body),
        vec![(
            Some("acme.sp#1.0.0".to_string()),
            "added".to_string(),
            2,
            vec!["flag".to_string(), "kind".to_string()]
        )]
    );
    let changes = part(p, "change");
    assert_eq!(changes.len(), 2);
    assert_eq!(
        part(changes[0], "url")[0]["valueUri"],
        "http://acme.org/SearchParameter/obs-flag"
    );
    assert_eq!(
        part(changes[0], "resourceType")[0]["valueCode"],
        "Observation"
    );

    // Rebuild exactly what is pending: one job over Observation; afterwards
    // nothing is.
    let done = rebuild_pending(&h.server).await;
    assert_eq!(part(&done, "total")[0]["valueInteger"], 3, "{done}");
    let body = status(&h.server).await;
    assert!(pending(&body).is_none(), "{body}");

    // With nothing pending a pending rebuild starts nothing.
    let r = h
        .server
        .post("/$reindex")
        .json(&json!({"resourceType": "Parameters", "parameter": [{"name": "pending", "valueBoolean": true}]}))
        .await;
    r.assert_status_ok();
    let body: Value = r.json();
    assert_eq!(part(&body, "status")[0]["valueString"], "nothing-pending");

    // Data written later to Condition is indexed under the new parameters
    // already: it never becomes pending.
    seed(&h.server, "Condition", 1).await;
    let body = status(&h.server).await;
    assert!(pending(&body).is_none(), "{body}");
}

#[tokio::test]
async fn rest_search_parameter_create_update_and_delete_mark_pending() {
    let h = server(backend(":memory:"));
    seed(&h.server, "Patient", 2).await;

    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
    )
    .await;
    let body = status(&h.server).await;
    assert_eq!(pending_types(&body), vec![("Patient".to_string(), 2)]);
    assert_eq!(
        reasons(&body),
        vec![(None, "added".to_string(), 1, vec!["g".to_string()])]
    );
    rebuild_pending(&h.server).await;
    assert!(pending(&status(&h.server).await).is_none());

    // A change that does not touch extraction (the description) is not one.
    let mut sp = search_parameter("pat-g", "g", &["Patient"], "Patient.gender");
    sp["description"] = json!("another description");
    put(&h.server, sp).await;
    assert!(pending(&status(&h.server).await).is_none());

    // A changed expression is.
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.id"),
    )
    .await;
    let body = status(&h.server).await;
    assert_eq!(
        reasons(&body),
        vec![(None, "changed".to_string(), 1, vec!["g".to_string()])]
    );
    rebuild_pending(&h.server).await;

    // And so is a removal.
    let r = h.server.delete("/SearchParameter/pat-g").await;
    assert!(r.status_code().is_success(), "{}", r.text());
    let body = status(&h.server).await;
    assert_eq!(pending_types(&body), vec![("Patient".to_string(), 2)]);
    assert_eq!(
        reasons(&body),
        vec![(None, "removed".to_string(), 1, vec!["g".to_string()])]
    );
    rebuild_pending(&h.server).await;
    assert!(pending(&status(&h.server).await).is_none());
}

#[tokio::test]
async fn a_type_scoped_rebuild_clears_only_its_types() {
    let h = server(backend(":memory:"));
    seed(&h.server, "Patient", 2).await;
    seed(&h.server, "Observation", 1).await;
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
    )
    .await;
    put(
        &h.server,
        search_parameter("obs-s", "s", &["Observation"], "Observation.status"),
    )
    .await;
    assert_eq!(
        pending_types(&status(&h.server).await),
        vec![("Observation".to_string(), 1), ("Patient".to_string(), 2)]
    );

    let id = kickoff(&h.server, "/Patient/$reindex", None).await;
    wait(&h.server, &id).await;
    assert_eq!(
        pending_types(&status(&h.server).await),
        vec![("Observation".to_string(), 1)]
    );

    // Named types on the system route rebuild just those, too.
    let id = kickoff(
        &h.server,
        "/$reindex",
        Some(json!({"resourceType": "Parameters", "parameter": [{"name": "type", "valueCode": "Observation"}]})),
    )
    .await;
    wait(&h.server, &id).await;
    assert!(pending(&status(&h.server).await).is_none());

    // A partial rebuild (an id range) clears nothing.
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.id"),
    )
    .await;
    let id = kickoff(
        &h.server,
        "/Patient/$reindex",
        Some(json!({"resourceType": "Parameters", "parameter": [{"name": "idStart", "valueString": "patient-0"}]})),
    )
    .await;
    wait(&h.server, &id).await;
    assert_eq!(
        pending_types(&status(&h.server).await),
        vec![("Patient".to_string(), 2)]
    );
}

#[tokio::test]
async fn a_rebuild_started_before_a_newer_change_keeps_that_change_pending() {
    let h = server(backend(":memory:"));
    seed(&h.server, "Patient", 1).await;
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
    )
    .await;
    let tenant = default_tenant();
    let freshness = h.op.freshness();

    // A rebuild starts under the current parameters…
    let started_at = chrono::Utc::now();
    let snapshot = freshness.snapshot(tenant.tenant_id().as_str()).unwrap();
    // …the parameter changes while it runs…
    put(
        &h.server,
        search_parameter("pat-g", "g", &["Patient"], "Patient.id"),
    )
    .await;
    // …and it ends cleanly: what it recorded is the old definition.
    freshness
        .mark_indexed(tenant.tenant_id().as_str(), None, snapshot, started_at)
        .await
        .unwrap();
    let body = status(&h.server).await;
    assert_eq!(pending_types(&body), vec![("Patient".to_string(), 1)]);
    assert_eq!(
        reasons(&body),
        vec![(None, "changed".to_string(), 1, vec!["g".to_string()])]
    );

    // An older run finishing after a newer one never overwrites it.
    let newer = chrono::Utc::now();
    let current = freshness.snapshot(tenant.tenant_id().as_str()).unwrap();
    freshness
        .mark_indexed(
            tenant.tenant_id().as_str(),
            Some(&["Patient".to_string()]),
            current,
            newer,
        )
        .await
        .unwrap();
    assert!(pending(&status(&h.server).await).is_none());
    // The older run predates the parameter (it still ran under the server's
    // own index revisions, which every snapshot carries).
    let mut stale = freshness.snapshot(tenant.tenant_id().as_str()).unwrap();
    stale.retain(|url, _| !url.starts_with("http://acme.org/"));
    freshness
        .mark_indexed(tenant.tenant_id().as_str(), None, stale, started_at)
        .await
        .unwrap();
    assert!(pending(&status(&h.server).await).is_none());
}

#[tokio::test]
async fn the_pending_state_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hfs.db");
    let path = path.to_str().unwrap();
    let since;
    {
        let h = server(backend(path));
        seed(&h.server, "Patient", 1).await;
        seed(&h.server, "Observation", 2).await;
        put(
            &h.server,
            search_parameter("pat-g", "g", &["Patient"], "Patient.gender"),
        )
        .await;
        put(
            &h.server,
            search_parameter("obs-s", "s", &["Observation"], "Observation.status"),
        )
        .await;
        let body = status(&h.server).await;
        since = part(pending(&body).unwrap(), "since")[0].clone();
        let id = kickoff(&h.server, "/Patient/$reindex", None).await;
        wait(&h.server, &id).await;
        assert_eq!(
            pending_types(&status(&h.server).await),
            vec![("Observation".to_string(), 2)]
        );
    }
    // A new process over the same database: Patient stays fresh, Observation
    // pending since the same instant.
    let h = server(backend(path));
    let body = status(&h.server).await;
    assert_eq!(
        pending_types(&body),
        vec![("Observation".to_string(), 2)],
        "{body}"
    );
    assert_eq!(part(pending(&body).unwrap(), "since")[0], &since);
    assert!(Path::new(path).exists());
}

/// A change to the server's own row extraction (an index revision, upstream
/// #3026's token rows) leaves data indexed by an older build stale with no
/// `SearchParameter` change: those types are pending, reason `upgrade`, until
/// a rebuild covers them. A database that had no data when the build first
/// met it has nothing to rebuild.
#[tokio::test]
async fn data_indexed_before_a_server_index_revision_is_pending_until_rebuilt() {
    use helios_persistence::core::ReindexFreshnessStore;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hfs.db");
    let path = path.to_str().unwrap();
    {
        // A fresh database: data written by this build is current.
        let h = server(backend(path));
        seed(&h.server, "Patient", 2).await;
        seed(&h.server, "Observation", 1).await;
    }
    {
        let h = server(backend(path));
        assert!(pending(&status(&h.server).await).is_none());
    }

    // The same data, as an older build left it: its database recorded no
    // index revision, and no tenant record has been written yet.
    let dir2 = tempfile::tempdir().unwrap();
    let old = dir2.path().join("old.db");
    let old = old.to_str().unwrap();
    {
        let b = backend(old);
        let h = server(b.clone());
        seed(&h.server, "Patient", 2).await;
        seed(&h.server, "Observation", 1).await;
        b.save_freshness("@index-revisions", &json!({}))
            .await
            .unwrap();
    }
    // The upgraded build starts over it.
    let h = server(backend(old));
    let body = status(&h.server).await;
    assert_eq!(
        pending_types(&body),
        vec![("Observation".to_string(), 1), ("Patient".to_string(), 2)],
        "{body}"
    );
    let why = reasons(&body);
    assert_eq!(why.len(), 1, "{why:?}");
    assert_eq!(why[0].0, None);
    assert_eq!(why[0].1, "upgrade");
    rebuild_pending(&h.server).await;
    assert!(pending(&status(&h.server).await).is_none());
    drop(h);
    // ... and stays rebuilt across a restart.
    let h = server(backend(old));
    assert!(pending(&status(&h.server).await).is_none());
}
