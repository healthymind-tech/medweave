//! A path that merely *spells* an operation name where a resource id goes is
//! an ordinary instance request and must keep the scope check its method
//! implies.
//!
//! Upstream #2804 (#2696) closed this for the handler-authorized operations:
//! `PUT /Observation/$reindex-status` is dispatched to the update handler,
//! yet the middleware deferred it to a `$reindex` handler that never ran.
//! The fork's read-shaped operations had the same shape of hole: there is no
//! `/Observation/$export` or `/Observation/$everything` route (only Patient
//! and Group have them), so `PUT`/`DELETE` on those paths reach the update and
//! delete handlers, while the middleware classified them as a *Read* because
//! the last segment was `$export`/`$everything`. A read-only token could then
//! create, replace or delete a resource under that id.

use std::sync::Arc;

use async_trait::async_trait;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum_test::{TestResponse, TestServer};
use helios_audit::ExclusionFilter;
use helios_auth::{AuthConfig, AuthError, AuthProvider, Principal, ScopeSet};
use helios_persistence::backends::sqlite::SqliteBackend;
use helios_rest::{AuthMiddlewareState, ServerConfig};
use serde_json::json;

const READ_ONLY: &str = "rs";
const FULL: &str = "cruds";
/// A SMART v2 granular grant: vital-sign Observations only.
const VITALS: &str = "vitals";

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
            VITALS => "user/Observation.cruds?category=vital-signs",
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

fn server() -> TestServer {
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
    let app = helios_rest::create_app_with_auth_and_bulk(
        backend,
        ServerConfig::for_testing(),
        AuthConfig::default(),
        Some(auth),
        None,
        None,
        None,
    );
    TestServer::new(app).expect("test server")
}

const AUTHORIZATION: HeaderName = HeaderName::from_static("authorization");

fn bearer(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("Bearer {token}")).unwrap()
}

fn observation(id: &str) -> serde_json::Value {
    json!({"resourceType": "Observation", "id": id, "status": "final",
        "code": {"coding": [{"system": "http://loinc.org", "code": "8867-4"}]}})
}

async fn call(server: &TestServer, token: &str, method: &str, path: &str) -> TestResponse {
    let id = path.rsplit('/').next().unwrap_or_default();
    let r = match method {
        "PUT" => server.put(path).json(&observation(id)),
        "PATCH" => server
            .patch(path)
            .content_type("application/json-patch+json")
            .json(&json!([{"op": "replace", "path": "/status", "value": "amended"}])),
        "DELETE" => server.delete(path),
        "GET" => server.get(path),
        other => panic!("{other}"),
    };
    r.add_header(AUTHORIZATION, bearer(token)).await
}

/// The paths a write may name that end in an operation's name but are
/// dispatched to the ordinary instance handlers.
const SPELLED_IDS: &[&str] = &[
    "/Observation/$export",
    "/Observation/$everything",
    "/Observation/$reindex-status",
];

#[tokio::test]
async fn a_read_only_token_cannot_write_an_id_spelled_like_an_operation() {
    let server = server();
    for path in SPELLED_IDS {
        for method in ["PUT", "PATCH", "DELETE"] {
            let r = call(&server, READ_ONLY, method, path).await;
            assert_eq!(
                r.status_code(),
                StatusCode::FORBIDDEN,
                "{method} {path} with system/*.rs: {}",
                r.text()
            );
        }
    }
    // Nothing was written under those ids.
    for path in SPELLED_IDS {
        let r = call(&server, FULL, "GET", path).await;
        assert_ne!(r.status_code(), StatusCode::OK, "GET {path}: {}", r.text());
    }
}

#[tokio::test]
async fn a_write_token_is_still_judged_as_the_write_it_is() {
    let server = server();
    for path in SPELLED_IDS {
        let r = call(&server, FULL, "PUT", path).await;
        assert_ne!(
            r.status_code(),
            StatusCode::FORBIDDEN,
            "PUT {path} with system/*.cruds: {}",
            r.text()
        );
    }
}

/// The system-level shortcut (`$`- or `_`-first, `metadata`, `health`,
/// `console/metrics` are left to their handlers) reaches no write handler:
/// a path of another shape is refused by the resource-type gate.
#[tokio::test]
async fn a_system_shaped_path_reaches_no_write_handler() {
    let server = server();
    for path in [
        "/$export/x",
        "/$meta/x",
        "/_history/x",
        "/_user/x",
        "/metadata/x",
        "/health/x",
        "/console/metrics",
    ] {
        for method in ["PUT", "DELETE"] {
            let r = call(&server, READ_ONLY, method, path).await;
            assert!(
                !r.status_code().is_success(),
                "{method} {path} with system/*.rs: {} {}",
                r.status_code(),
                r.text()
            );
        }
    }
}

/// A granular (`?category=`) grant cannot be checked against the trial-use
/// history deletes, which used to pass the granular layer unjudged: a token
/// confined to vital signs erased the history of a laboratory Observation.
#[tokio::test]
async fn a_granular_grant_cannot_delete_history_outside_its_constraint() {
    let server = server();
    let lab = json!({"resourceType": "Observation", "id": "lab1", "status": "final",
        "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "laboratory"}]}],
        "code": {"coding": [{"system": "http://loinc.org", "code": "2345-7"}]}});
    for _ in 0..2 {
        let r = server
            .put("/Observation/lab1")
            .json(&lab)
            .add_header(AUTHORIZATION, bearer(FULL))
            .await;
        assert!(r.status_code().is_success(), "seed: {}", r.text());
    }
    for path in ["/Observation/lab1/_history", "/Observation/lab1/_history/1"] {
        let r = call(&server, VITALS, "DELETE", path).await;
        assert_eq!(
            r.status_code(),
            StatusCode::FORBIDDEN,
            "DELETE {path} with a vital-signs grant: {}",
            r.text()
        );
    }
    let r = call(&server, FULL, "GET", "/Observation/lab1/_history/1").await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
}
