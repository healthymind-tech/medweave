//! A read-only `system/*.rs` token — the shape the built-in IdP issues to
//! backend service accounts — must not reach any write or destructive
//! operation. Before upstream #2625/#2805 the named operation scopes
//! (`system/purge`, `system/reindex`, `system/bulk-submit`) were granted by
//! *any* `system/*` wildcard, whatever its permission bits, so this token
//! could erase data with `$purge` and rebuild a tenant's index.
//!
//! `system/*.cruds` and the explicit operation scopes keep working.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::{TestResponse, TestServer};
use helios_audit::ExclusionFilter;
use helios_auth::{AuthConfig, AuthError, AuthProvider, Principal, ScopeSet};
use helios_persistence::backends::local_fs::LocalFsOutputStore;
use helios_persistence::backends::sqlite::SqliteBackend;
use helios_persistence::core::{BulkSubmitJobStore, ExportOutputStore, SubmitInputFetcher};
use helios_rest::bulk_export_auth::BearerScopeAuth;
use helios_rest::bulk_submit_fetcher::HttpSubmitInputFetcher;
use helios_rest::{AuthMiddlewareState, BulkSubmitBundle, ServerConfig};
use serde_json::json;

const READ_ONLY: &str = "rs";
const FULL: &str = "cruds";
const PURGE: &str = "purge";
const REINDEX: &str = "reindex";
const SUBMIT: &str = "submit";

struct StubProvider;

#[async_trait]
impl AuthProvider for StubProvider {
    async fn authenticate(&self, authorization_header: &str) -> Result<Principal, AuthError> {
        let token = authorization_header
            .strip_prefix("Bearer ")
            .ok_or(AuthError::InvalidSignature)?;
        let scopes = match token {
            READ_ONLY => "system/*.rs",
            FULL => "system/*.cruds",
            PURGE => "system/purge",
            REINDEX => "system/reindex",
            SUBMIT => "system/bulk-submit",
            _ => return Err(AuthError::InvalidSignature),
        };
        Ok(Principal {
            subject: format!("svc-{token}"),
            issuer: "https://idp.example.com".to_string(),
            scopes: ScopeSet::parse(scopes),
            expires_at: chrono::Utc::now() + chrono::Duration::minutes(5),
            ..Default::default()
        })
    }

    fn name(&self) -> &str {
        "stub"
    }
}

/// The app with auth on and `$bulk-submit` wired, so the kick-off reaches
/// its scope check (without a worker it answers `501` before judging).
fn server() -> (TestServer, tempfile::TempDir) {
    let backend = Arc::new(SqliteBackend::in_memory().expect("in-memory sqlite"));
    backend.init_schema().expect("init schema");
    let auth = Arc::new(AuthMiddlewareState {
        provider: Arc::new(StubProvider),
        config: Arc::new(AuthConfig::default()),
        audit_sink: Arc::new(helios_audit::sinks::NullSink),
        audit_source_observer: "Device/test".to_string(),
        audit_exclusion_filter: ExclusionFilter::new(vec![]),
        tenant_url_routing: false,
        sessions: None,
        public_base_url: "http://localhost:8080".to_string(),
        admin: None,
    });
    let tmp = tempfile::tempdir().expect("tempdir");
    let app = helios_rest::create_app_with_auth_and_bulk(
        Arc::clone(&backend),
        ServerConfig::for_testing(),
        AuthConfig::default(),
        Some(auth),
        None,
        None,
        Some(BulkSubmitBundle {
            jobs: backend.clone() as Arc<dyn BulkSubmitJobStore>,
            fetcher: Arc::new(HttpSubmitInputFetcher::new(None, "system/*.rs".into()))
                as Arc<dyn SubmitInputFetcher>,
            output: Arc::new(LocalFsOutputStore::new(tmp.path(), "http://localhost:8080"))
                as Arc<dyn ExportOutputStore>,
            file_auth: Arc::new(BearerScopeAuth),
            validator: None,
        }),
    );
    (TestServer::new(app).expect("test server"), tmp)
}

const AUTHORIZATION: HeaderName = HeaderName::from_static("authorization");

fn bearer(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("Bearer {token}")).unwrap()
}

fn patient(id: &str) -> serde_json::Value {
    json!({"resourceType": "Patient", "id": id, "name": [{"family": "Wildcard"}]})
}

fn submit_params() -> serde_json::Value {
    json!({
        "resourceType": "Parameters",
        "parameter": [
            {"name": "submitter", "valueIdentifier": {"system": "urn:test", "value": "s"}},
            {"name": "submissionId", "valueString": "sub-1"},
            {"name": "submissionStatus", "valueCoding": {
                "system": "http://hl7.org/fhir/event-status", "code": "completed"}}
        ]
    })
}

/// Sends `method path` (with a JSON body for writes) as `token`.
async fn call(server: &TestServer, token: &str, method: &str, path: &str) -> TestResponse {
    let r = match method {
        "GET" => server.get(path),
        "POST" => server.post(path),
        "PUT" => server.put(path),
        "PATCH" => server.patch(path),
        "DELETE" => server.delete(path),
        other => panic!("{other}"),
    }
    .add_header(AUTHORIZATION, bearer(token));
    let body = match (method, path) {
        (_, p) if p.contains("$bulk-submit") => Some(submit_params()),
        ("PUT", p) if p.starts_with("/Patient/") => Some(patient("p1")),
        ("POST", "/Patient") => Some(patient("p2")),
        ("POST", "/") => Some(json!({
            "resourceType": "Bundle", "type": "transaction",
            "entry": [{"resource": patient("p3"), "request": {"method": "PUT", "url": "Patient/p3"}}]
        })),
        ("POST", p) if p.ends_with("$meta-add") || p.ends_with("$meta-delete") => Some(json!({
            "resourceType": "Parameters",
            "parameter": [{"name": "meta", "valueMeta": {"tag": [{"system": "urn:t", "code": "x"}]}}]
        })),
        ("POST", p) if p.contains("$reindex") || p.contains("$purge") => {
            Some(json!({"resourceType": "Parameters"}))
        }
        ("PATCH", _) => Some(json!([{"op": "replace", "path": "/active", "value": true}])),
        _ => None,
    };
    let r = match body {
        Some(b) if method == "PATCH" => r
            .content_type("application/json-patch+json")
            .bytes(b.to_string().into()),
        Some(b) => r.json(&b),
        None => r,
    };
    r.await
}

/// Every write or destructive operation the FHIR API serves to a token.
const WRITES: &[(&str, &str)] = &[
    ("POST", "/Patient"),
    ("PUT", "/Patient/p1"),
    ("PATCH", "/Patient/p1"),
    ("DELETE", "/Patient/p1"),
    ("DELETE", "/Patient?family=Wildcard"),
    ("POST", "/"),
    ("POST", "/Patient/p1/$meta-add"),
    ("POST", "/Patient/p1/$meta-delete"),
    ("POST", "/Patient/$purge"),
    ("DELETE", "/Patient/p1/$purge"),
    ("POST", "/$reindex"),
    ("POST", "/Patient/$reindex"),
    ("POST", "/$bulk-submit"),
    ("DELETE", "/Patient/p1/_history"),
    ("DELETE", "/admin/tenants/other"),
    ("POST", "/admin/tenants"),
];

async fn seed(server: &TestServer) {
    let r = call(server, FULL, "PUT", "/Patient/p1").await;
    assert!(r.status_code().is_success(), "seed: {}", r.text());
}

/// PoC: before #2625 `POST /Patient/$purge` with `system/*.rs` erased the
/// type. Every write and destructive operation is now `403`.
#[tokio::test]
async fn a_read_only_system_wildcard_is_refused_every_write() {
    let (server, _tmp) = server();
    seed(&server).await;
    let mut admitted = Vec::new();
    for (method, path) in WRITES {
        let r = call(&server, READ_ONLY, method, path).await;
        if r.status_code() != StatusCode::FORBIDDEN {
            admitted.push(format!(
                "{method} {path} -> {}: {}",
                r.status_code(),
                r.text()
            ));
        }
    }
    assert!(
        admitted.is_empty(),
        "system/*.rs reached:\n{}",
        admitted.join("\n")
    );
    // Nothing was erased: the read still finds p1.
    let r = call(&server, READ_ONLY, "GET", "/Patient/p1").await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
}

/// The same token still reads and searches.
#[tokio::test]
async fn a_read_only_system_wildcard_still_reads() {
    let (server, _tmp) = server();
    seed(&server).await;
    for path in [
        "/Patient/p1",
        "/Patient",
        "/Patient/p1/_history",
        "/_history",
    ] {
        let r = call(&server, READ_ONLY, "GET", path).await;
        assert_eq!(r.status_code(), StatusCode::OK, "GET {path}: {}", r.text());
    }
}

/// `system/*.cruds` carries every bit, so no write is refused on scope.
#[tokio::test]
async fn a_full_system_wildcard_is_admitted_to_every_write() {
    let (server, _tmp) = server();
    seed(&server).await;
    for (method, path) in WRITES {
        let r = call(&server, FULL, method, path).await;
        assert_ne!(
            r.status_code(),
            StatusCode::FORBIDDEN,
            "{method} {path}: {}",
            r.text()
        );
        assert_ne!(r.status_code(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}

/// The explicit operation scopes grant their operation and nothing else.
#[tokio::test]
async fn explicit_operation_scopes_grant_only_their_operation() {
    let (server, _tmp) = server();
    seed(&server).await;
    for (token, granted) in [
        (
            PURGE,
            &[
                ("POST", "/Patient/$purge"),
                ("DELETE", "/Patient/p1/$purge"),
            ][..],
        ),
        (
            REINDEX,
            &[("POST", "/$reindex"), ("POST", "/Patient/$reindex")],
        ),
        (SUBMIT, &[("POST", "/$bulk-submit")]),
    ] {
        for (method, path) in granted {
            let r = call(&server, token, method, path).await;
            assert_ne!(
                r.status_code(),
                StatusCode::FORBIDDEN,
                "{token}: {method} {path}: {}",
                r.text()
            );
        }
        for (method, path) in WRITES {
            if granted.contains(&(*method, *path)) {
                continue;
            }
            let r = call(&server, token, method, path).await;
            assert_eq!(
                r.status_code(),
                StatusCode::FORBIDDEN,
                "{token} must not reach {method} {path}: {}",
                r.text()
            );
        }
    }
}
