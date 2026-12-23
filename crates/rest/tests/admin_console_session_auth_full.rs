//! Console sign-in sessions on the admin API with FHIR authentication on
//! (`HFS_AUTH_MODE=full`), through the full app: the admin tier's auth layer
//! (`admin_auth_middleware`) admits a console session cookie and the
//! console's role rules decide — a system-admin sees every endpoint, a user
//! bound to one endpoint sees only that one and gets `404` for the others,
//! a cookie write needs the session's `X-CSRF-Token`, a request without a
//! session or token stays `401`. Bearer tokens behave as before, and a
//! console cookie is still no credential on the FHIR routes (where only the
//! per-endpoint layer maps it to SMART scopes). The administration-trail
//! events those requests produce name their actor.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum_test::TestServer;
use helios_admin_auth::CookieSecure;
use helios_admin_auth::console::testing::{env, runtime, session};
use helios_admin_auth::console::{ConsoleAuth, ConsoleOptions, NewUser};
use helios_audit::{AuditConfig, AuditEvent, AuditMiddlewareState, AuditSink, ExclusionFilter};
use helios_auth::{AuthConfig, AuthError, AuthMode, AuthProvider, Principal, ScopeSet};
use helios_endpoints::console::{ConsoleRole, ConsoleStore, ConsoleVia, SystemRole};
use helios_endpoints::{
    Actor, EndpointName, EndpointRegistry, EndpointSpec, EndpointStore, FhirRelease,
    MemoryEndpointStore, ensure_default_endpoint,
};
use helios_persistence::backends::sqlite::{SqliteBackend, SqliteBackendConfig};
use helios_rest::endpoint::EndpointRuntime;
use helios_rest::{AuthMiddlewareState, OperationsBundle, ServerConfig};
use serde_json::{Value, json};

/// A JWT-shaped stand-in for an admin client's token (`system/*.cruds`).
const SYSTEM_JWT: &str = "eyJzeXN0ZW0.c3lzdGVt.c2ln";

/// Accepts [`SYSTEM_JWT`] only.
struct StubProvider;

#[async_trait]
impl AuthProvider for StubProvider {
    async fn authenticate(&self, authorization_header: &str) -> Result<Principal, AuthError> {
        if authorization_header != format!("Bearer {SYSTEM_JWT}") {
            return Err(AuthError::InvalidSignature);
        }
        let mut claims = serde_json::Map::new();
        claims.insert("client_id".into(), json!("ops-client"));
        claims.insert("preferred_username".into(), json!("ops-user"));
        Ok(Principal {
            subject: "svc".to_string(),
            issuer: "https://idp.example.com".to_string(),
            tenant_id: None,
            scopes: ScopeSet::parse("system/*.cruds"),
            jti: None,
            expires_at: chrono::Utc::now() + chrono::Duration::minutes(5),
            custom_claims: claims,
            launch_context: None,
        })
    }

    fn name(&self) -> &str {
        "stub"
    }
}

/// Keeps every audit event with the tenant it was recorded in.
#[derive(Default)]
struct Capture(Mutex<Vec<(Option<String>, Value)>>);

#[async_trait]
impl AuditSink for Capture {
    async fn record(&self, event: AuditEvent) {
        self.record_in(None, event).await;
    }
    async fn record_in(&self, tenant: Option<&str>, event: AuditEvent) {
        self.0.lock().unwrap().push((
            tenant.map(str::to_string),
            serde_json::to_value(&event).unwrap(),
        ));
    }
    async fn flush(&self) {}
    fn name(&self) -> &str {
        "capture"
    }
}

async fn console() -> (
    Arc<ConsoleAuth>,
    Arc<helios_admin_auth::console::memory::MemoryConsoleStore>,
) {
    runtime(
        env(&[("HFS_CONSOLE_AUTH_MODE", "local")]),
        Some("break-glass-password-1"),
        ConsoleOptions {
            public_base_url: "http://hfs.test".into(),
            recheck: Duration::from_secs(0),
            cookie_secure: CookieSecure::Never,
            ..Default::default()
        },
    )
    .await
}

struct Who {
    cookie: String,
    csrf: String,
}

/// A local account `name` with `role`, signed in.
async fn local(rt: &ConsoleAuth, name: &str, role: SystemRole) -> Who {
    let (mut user, _) = rt
        .create_user(
            "test",
            NewUser {
                username: name.into(),
                role: Some(role),
                password: Some("a-long-enough-test-password-42".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    user.must_change_password = false;
    let rev = user.revision;
    let user = rt.store().update_user(user, rev).await.unwrap();
    let (cookie, csrf) = session(
        rt,
        &format!("local:{name}"),
        role,
        ConsoleVia::Local,
        Some(user.id.clone()),
    )
    .await;
    Who { cookie, csrf }
}

async fn app(rt: Arc<ConsoleAuth>, sink: Arc<Capture>) -> TestServer {
    let store = Arc::new(MemoryEndpointStore::new());
    ensure_default_endpoint(store.as_ref(), "default", FhirRelease::R4)
        .await
        .unwrap();
    for name in ["lab", "ward"] {
        store
            .create(
                EndpointSpec::named(EndpointName::parse(name).unwrap(), name),
                &Actor::bootstrap(),
            )
            .await
            .unwrap();
    }
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let backend = Arc::new(
        SqliteBackend::with_config(
            ":memory:",
            SqliteBackendConfig {
                data_dir: Some(
                    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data"),
                ),
                ..Default::default()
            },
        )
        .expect("sqlite"),
    );
    backend.init_schema().expect("schema");
    let auth_config = AuthConfig {
        enabled: true,
        mode: AuthMode::Full,
        ..AuthConfig::default()
    };
    let auth = Arc::new(AuthMiddlewareState {
        provider: Arc::new(StubProvider),
        config: Arc::new(auth_config.clone()),
        audit_sink: Arc::new(helios_audit::NullSink),
        audit_source_observer: "Device/hfs".to_string(),
        audit_exclusion_filter: ExclusionFilter::new(vec![]),
        tenant_url_routing: false,
        sessions: None,
        public_base_url: "http://hfs.test".to_string(),
        admin: None,
    });
    let audit = Arc::new(AuditMiddlewareState::new(
        sink as Arc<dyn AuditSink>,
        AuditConfig::default(),
    ));
    let app = helios_rest::create_app_with_auth_bulk_settings_and_ops(
        backend,
        ServerConfig::for_testing(),
        auth_config,
        Some(auth),
        Some(audit),
        None,
        None,
        None,
        OperationsBundle {
            endpoints: Some(EndpointRuntime::new(
                Arc::clone(&registry),
                Arc::clone(&store) as Arc<dyn EndpointStore>,
            )),
            ..Default::default()
        },
    )
    // As the hfs wiring does: the console runtime on every request.
    .layer(axum::Extension(rt));
    TestServer::new(app).unwrap()
}

/// `csrf`: send the session's token (false = forget it).
async fn call(
    s: &TestServer,
    who: Option<&Who>,
    method: Method,
    path: &str,
    body: Option<Value>,
    csrf: bool,
) -> (StatusCode, Value) {
    let mut r = s
        .method(method, path)
        .add_header(header::HOST, HeaderValue::from_static("hfs.test"))
        .add_header(header::ORIGIN, HeaderValue::from_static("http://hfs.test"));
    if let Some(w) = who {
        r = r.add_header(header::COOKIE, HeaderValue::from_str(&w.cookie).unwrap());
        if csrf {
            r = r.add_header(
                HeaderName::from_static("x-csrf-token"),
                HeaderValue::from_str(&w.csrf).unwrap(),
            );
        }
    }
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r.await;
    let text = resp.text();
    let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (resp.status_code(), body)
}

fn names(list: &Value) -> Vec<String> {
    let rows = list["endpoints"]
        .as_array()
        .or_else(|| list.as_array())
        .cloned()
        .unwrap_or_default();
    let mut v: Vec<String> = rows
        .iter()
        .filter_map(|e| e["name"].as_str().map(str::to_string))
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn console_sessions_use_the_admin_api_under_full_auth() {
    let (rt, store) = console().await;
    let sink = Arc::new(Capture::default());
    let s = app(rt.clone(), sink.clone()).await;

    let admin = local(&rt, "root", SystemRole::SystemAdmin).await;
    let labbie = local(&rt, "labbie", SystemRole::User).await;
    store
        .set_role_binding("local:labbie", "lab", ConsoleRole::Admin, "test")
        .await
        .unwrap();

    // System-admin: every endpoint.
    let (st, list) = call(
        &s,
        Some(&admin),
        Method::GET,
        "/admin/endpoints",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let all = names(&list);
    for n in ["default", "lab", "ward"] {
        assert!(all.contains(&n.to_string()), "{n} missing from {all:?}");
    }

    // A user bound only to `lab`: sees only `lab`.
    let (st, list) = call(
        &s,
        Some(&labbie),
        Method::GET,
        "/admin/endpoints",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list}");
    assert_eq!(names(&list), vec!["lab".to_string()], "{list}");
    let (st, one) = call(
        &s,
        Some(&labbie),
        Method::GET,
        "/admin/endpoints/lab",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{one}");

    // An endpoint the user holds no role on does not exist for them.
    let (st, o) = call(
        &s,
        Some(&labbie),
        Method::GET,
        "/admin/endpoints/ward",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{o}");
    // Nor do server-wide APIs open to them.
    let (st, o) = call(
        &s,
        Some(&labbie),
        Method::GET,
        "/admin/tenants",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{o}");

    // No session, no token: 401.
    let (st, o) = call(&s, None, Method::GET, "/admin/endpoints", None, false).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{o}");
    // A cookie naming no live session is no credential either.
    let stale = Who {
        cookie: "hfs_console=not-a-session".into(),
        csrf: String::new(),
    };
    let (st, o) = call(
        &s,
        Some(&stale),
        Method::GET,
        "/admin/endpoints",
        None,
        false,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{o}");

    // A cookie write without the session's CSRF token is refused.
    let body = json!({"name": "clinic"});
    let (st, o) = call(
        &s,
        Some(&admin),
        Method::POST,
        "/admin/endpoints",
        Some(body.clone()),
        false,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{o}");
    // ... and from another site even with it.
    let r = s
        .post("/admin/endpoints")
        .add_header(header::HOST, HeaderValue::from_static("hfs.test"))
        .add_header(
            header::ORIGIN,
            HeaderValue::from_static("https://evil.test"),
        )
        .add_header(
            header::COOKIE,
            HeaderValue::from_str(&admin.cookie).unwrap(),
        )
        .add_header(
            HeaderName::from_static("x-csrf-token"),
            HeaderValue::from_str(&admin.csrf).unwrap(),
        )
        .json(&body)
        .await;
    assert_eq!(r.status_code(), StatusCode::FORBIDDEN, "{}", r.text());
    // With it, same-site: created.
    let (st, o) = call(
        &s,
        Some(&admin),
        Method::POST,
        "/admin/endpoints",
        Some(body),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{o}");
    // The lab admin writes to `lab` only (with the token), never creates.
    let (st, o) = call(
        &s,
        Some(&labbie),
        Method::POST,
        "/admin/endpoints/lab/$disable",
        None,
        true,
    )
    .await;
    assert!(st.is_success(), "{st} {o}");
    let (st, o) = call(
        &s,
        Some(&labbie),
        Method::POST,
        "/admin/endpoints/ward/$disable",
        None,
        true,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{o}");
    let (st, o) = call(
        &s,
        Some(&labbie),
        Method::POST,
        "/admin/endpoints",
        Some(json!({"name": "other"})),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{o}");

    // Bearer tokens: unchanged, and an explicit bearer wins over a cookie.
    let r = s
        .get("/admin/endpoints")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {SYSTEM_JWT}")).unwrap(),
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let r = s
        .get("/admin/endpoints")
        .add_header(header::HOST, HeaderValue::from_static("hfs.test"))
        .add_header(
            header::COOKIE,
            HeaderValue::from_str(&admin.cookie).unwrap(),
        )
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer eyJiYWQ.YmFk.YmFk"),
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::UNAUTHORIZED, "{}", r.text());
    let r = s
        .post("/admin/endpoints/ward/$disable")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {SYSTEM_JWT}")).unwrap(),
        )
        .await;
    assert!(r.status_code().is_success(), "{}", r.text());

    // The FHIR API does not take the console cookie here (no endpoint maps
    // console sessions to scopes in this app): still 401.
    let (st, o) = call(&s, Some(&admin), Method::GET, "/Patient", None, false).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{o}");

    // Every endpoint-administration event (DICOM 110100) names its actor
    // by the stable subject (with the name, when there is one) — the console
    // users and the bearer token's user; the OAuth client is a detail.
    let events = sink.0.lock().unwrap().clone();
    let admin_events: Vec<&Value> = events
        .iter()
        .filter(|(t, _)| t.as_deref() == Some(helios_audit::ADMIN_AUDIT_TENANT))
        .map(|(_, e)| e)
        .filter(|e| e["type"]["code"] == "110100")
        .collect();
    assert!(admin_events.len() >= 3, "{events:?}");
    let mut seen = Vec::new();
    for e in &admin_events {
        let agent = &e["agent"][0];
        let display = agent["who"]["display"].as_str().unwrap_or("");
        assert!(!display.trim().is_empty(), "no actor in {e}");
        assert!(!agent["name"].as_str().unwrap_or("").is_empty(), "{e}");
        let subject = agent["who"]["identifier"]["value"].as_str().unwrap_or("");
        assert!(
            !subject.is_empty() && display.contains(subject),
            "the subject is not shown in {e}"
        );
        seen.push(display.to_string());
    }
    for who in [
        "local:root",
        "local:labbie",
        "ops-user (token:https://idp.example.com|svc)",
    ] {
        assert!(seen.iter().any(|d| d == who), "{who} not in {seen:?}");
    }
    let bearer = admin_events
        .iter()
        .find(|e| {
            e["agent"][0]["who"]["display"]
                .as_str()
                .unwrap_or("")
                .starts_with("ops-user")
        })
        .unwrap();
    let details = bearer["entity"][0]["detail"].as_array().unwrap();
    assert!(
        details
            .iter()
            .any(|d| d["type"] == "client" && d["valueString"] == "ops-client"),
        "{bearer}"
    );
    assert!(
        !seen.iter().any(|d| d.starts_with("ops-client")),
        "the client is not the actor: {seen:?}"
    );
}
