//! Console sign-in wiring (FHIR server manager package P3, design §7).
//!
//! Installs [`helios_admin_auth::console::ConsoleAuth`] when console sign-in
//! is switched on — `HFS_MANAGER=on`, or an explicit `HFS_CONSOLE_AUTH_MODE`
//! — and the web UI is served. Without either the server behaves exactly as
//! before (no console runtime, today's admin-pages-only gate).
//!
//! What it does:
//! * builds the runtime over PostgreSQL stores when the primary is
//!   PostgreSQL (`hfs_console_*`, `login_sessions kind='console'`,
//!   `admin_login_failures` scope `HFS-CONSOLE`), else memory stores;
//! * [`routes`]: merges the console admin API (`/admin/console/**`) — before
//!   the admin guard layer, so the guard covers it;
//! * [`layer`]: puts `Extension<Arc<ConsoleAuth>>` on every request,
//!   outermost, which switches the UI gate (`/ui/**` needs a session in
//!   modes oidc/local), the admin API guard (console admin sessions + CSRF
//!   token) and the console pages on.
//!
//! * installs the runtime as P2's console session resolver
//!   (`helios_rest::endpoint::auth::install_console_resolver`), so a console
//!   session is a credential on the FHIR API with the scopes of the user's
//!   role and the endpoint's `consoleAccess` (design D-10);
//! * admin bearer tokens on `/admin/console/**` are validated with the FHIR
//!   auth state and need `HFS_ADMIN_TOKEN_SCOPE` (P2's [`AdminTokenScope`],
//!   default `system/*.cruds`).
//!
//! Console sign-in also works without `HFS_MANAGER` (explicit
//! `HFS_CONSOLE_AUTH_MODE`), so it is wired from `serve` rather than from
//! the manager context's `install_*` list.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use helios_admin_auth::console::{
    ConsoleAuth, ConsoleOptions, EnvBootstrap, MemorySessionStore, memory::MemoryConsoleStore,
};
use helios_admin_auth::{AdminGate, AdminSessionStore, AdminSettings};
use tracing::{info, warn};

/// The shared PostgreSQL pool, recorded by the PG backend's startup.
#[cfg(feature = "postgres")]
static PG_POOL: OnceLock<helios_endpoints::pg::deadpool_postgres::Pool> = OnceLock::new();

/// Records the primary's pool for the console stores (PostgreSQL backends).
#[cfg(feature = "postgres")]
pub fn record_pool(pool: helios_endpoints::pg::deadpool_postgres::Pool) {
    let _ = PG_POOL.set(pool);
}

static CONSOLE: OnceLock<Option<Arc<ConsoleAuth>>> = OnceLock::new();

/// The FHIR auth state (when `HFS_AUTH_*` is on), for admin bearer tokens.
static AUTH_STATE: OnceLock<Arc<helios_rest::middleware::auth::AuthMiddlewareState>> =
    OnceLock::new();

/// Records the FHIR auth state (called where it is built).
pub fn record_auth_state(state: Arc<helios_rest::middleware::auth::AuthMiddlewareState>) {
    let _ = AUTH_STATE.set(state);
}

/// Whether console sign-in is switched on for this process.
pub fn enabled(env: &EnvBootstrap) -> bool {
    super::manager_enabled() || env.explicit_mode
}

/// The console's public origin: `HFS_CONSOLE_PUBLIC_URL`, else the origin of
/// `HFS_BASE_URL` (the console is served at `/ui` on that origin; the FHIR
/// base may carry a path such as `/fhir`).
pub fn public_origin(base_url: &str) -> String {
    if let Ok(v) = std::env::var("HFS_CONSOLE_PUBLIC_URL")
        && !v.trim().is_empty()
    {
        return v.trim().trim_end_matches('/').to_string();
    }
    match url::Url::parse(base_url) {
        Ok(u) => u.origin().ascii_serialization(),
        Err(_) => base_url.trim_end_matches('/').to_string(),
    }
}

/// Builds (once) the runtime, or `None` when console sign-in is off.
///
/// # Errors
///
/// The server runs on PostgreSQL but the console's PostgreSQL session or
/// lockout store cannot be opened. Startup fails rather than falling back
/// to memory: per-process sessions would make sign-out, disabling a user
/// and the sign-in lockout apply to one instance only.
pub async fn build(
    base_url: &str,
    ui_enabled: bool,
    break_glass: AdminGate,
    audit: Option<ConsoleAudit>,
) -> Result<Option<Arc<ConsoleAuth>>, String> {
    if let Some(c) = CONSOLE.get() {
        return Ok(c.clone());
    }
    let env = EnvBootstrap::from_env();
    let console = if !enabled(&env) {
        None
    } else if !ui_enabled {
        warn!("console sign-in is configured but the web UI is not served; nothing to protect");
        None
    } else {
        Some(build_runtime(env, base_url, break_glass).await?)
    };
    if let (Some(c), Some(audit)) = (&console, audit) {
        // Console actions become FHIR AuditEvents in the server's sink.
        c.set_audit_hook(Arc::new(audit));
    }
    if let Some(c) = &console {
        // P2: console sessions act on the FHIR API as console principals.
        let resolver: Arc<dyn helios_endpoints::ConsoleSessionResolver> = c.clone();
        if !helios_rest::endpoint::auth::install_console_resolver(resolver) {
            warn!("a console session resolver was installed already");
        }
    }
    let _ = CONSOLE.set(console.clone());
    Ok(console)
}

/// The console sign-in runtime of this process, once [`build`] ran (`None`
/// when console sign-in is off).
pub fn current() -> Option<Arc<ConsoleAuth>> {
    CONSOLE.get().cloned().flatten()
}

async fn build_runtime(
    env: EnvBootstrap,
    base_url: &str,
    break_glass: AdminGate,
) -> Result<Arc<ConsoleAuth>, String> {
    let admin = AdminSettings::from_env("HFS").allow_origin_of(base_url);
    let origin = public_origin(base_url);
    let key_ring = match helios_endpoints::SecretKeyRing::from_env() {
        Ok(ring) => ring.map(Arc::new),
        Err(e) => {
            warn!(error = %e, "HFS_SECRET_KEYS is invalid; console secrets cannot be stored");
            None
        }
    };
    let mut options = ConsoleOptions {
        public_base_url: origin.clone(),
        cookie_secure: admin.cookie_secure,
        trusted_proxies: admin.trusted_proxies.clone(),
        allowed_origins: {
            let mut o = admin.allowed_origins.clone();
            if let Ok(u) = url::Url::parse(&origin) {
                let s = u.origin().ascii_serialization();
                if !o.contains(&s) {
                    o.push(s);
                }
            }
            o
        },
        outbound: helios_endpoints::OutboundPolicy::from_env(),
        key_ring,
        recheck: Duration::from_millis(
            std::env::var("HFS_CONSOLE_RECHECK_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10_000),
        ),
        persistent: false,
        store_outage_grace: std::env::var("HFS_CONSOLE_STORE_OUTAGE_GRACE_SECONDS")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .map(Duration::from_secs)
            .unwrap_or(helios_admin_auth::console::STORE_OUTAGE_GRACE),
        oidc_pending_ttl: std::env::var("HFS_CONSOLE_OIDC_PENDING_DAYS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|d| (1..=3650).contains(d))
            .map(|d| Duration::from_secs(d * 24 * 3600))
            .unwrap_or(helios_admin_auth::console::OIDC_PENDING_TTL),
    };

    #[cfg(feature = "postgres")]
    if let Some(pool) = PG_POOL.get().cloned() {
        let sessions =
            helios_admin_auth::console::sessions::postgres::PgConsoleSessionStore::connect(
                pool.clone(),
            )
            .await;
        let lockout = helios_admin_auth::store::postgres::PgAdminSessionStore::connect(
            pool.clone(),
            helios_admin_auth::console::LOCKOUT_SCOPE,
        )
        .await;
        match (sessions, lockout) {
            (Ok(sessions), Ok(lockout)) => {
                options.persistent = true;
                info!(public_url = %origin, "console sign-in: PostgreSQL stores");
                let console = ConsoleAuth::new(
                    env,
                    Arc::new(helios_endpoints::pg_console::PgConsoleStore::new(pool)),
                    Arc::new(sessions),
                    Arc::new(lockout) as Arc<dyn AdminSessionStore>,
                    break_glass,
                    options,
                )
                .await;
                // Sessions from before the OIDC user directory (hm-0071)
                // are not checked against it: say how many are left.
                if let Ok(n @ 1..) = console.legacy_oidc_sessions().await {
                    warn!(
                        sessions = n,
                        "console sign-in: {n} OIDC session(s) began before the user directory \
                         (hm-0071) and are not checked against it (disable/delete does not reach \
                         them); revoke them under Settings > Users > Sessions"
                    );
                }
                return Ok(console);
            }
            // Fail closed: memory stores would keep accounts, role bindings
            // and sessions per process, so a disabled user or a revoked
            // session would stay valid on the other instances.
            (Err(e), _) | (_, Err(e)) => {
                return Err(format!(
                    "console sign-in: the PostgreSQL session/lockout stores cannot be opened ({e}); \
                     refusing to start with memory stores on a PostgreSQL deployment"
                ));
            }
        }
    }

    warn!(
        public_url = %origin,
        "console sign-in: memory stores (settings, accounts and sessions last until restart)"
    );
    // Bindings follow the endpoint registry (as the PostgreSQL store's
    // follow `hfs_endpoints`): unknown or deleted endpoints are refused, a
    // deleted endpoint's bindings go with it.
    let accounts = match crate::idp::REGISTRY.get() {
        Some(registry) => MemoryConsoleStore::with_directory(Arc::new(
            helios_admin_auth::console::memory::RegistryDirectory(Arc::clone(registry)),
        )),
        None => MemoryConsoleStore::new(),
    };
    Ok(ConsoleAuth::new(
        env,
        Arc::new(accounts),
        Arc::new(MemorySessionStore::default()),
        Arc::new(helios_admin_auth::store::testing::MemoryStore::default()),
        break_glass,
        options,
    )
    .await)
}

/// Merges the console admin API. Call **before** the admin guard layer.
pub fn routes(app: axum::Router, console: Option<&Arc<ConsoleAuth>>) -> axum::Router {
    match console {
        Some(c) => app.merge(helios_admin_auth::console::api::router(c.clone()).layer(
            axum::middleware::from_fn_with_state(
                Arc::new(helios_rest::middleware::auth::AdminTokenScope::from_env()),
                admin_token,
            ),
        )),
        None => app,
    }
}

fn bearer_jwt(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| t.starts_with("eyJ") && t.split('.').count() == 3 && !t.contains(' '))
}

/// Admin bearer tokens (JWTs skip the password guard): validated with the
/// FHIR auth state and admitted only with the admin token scope, as the
/// administrator `token:{sub}`. Everything else passes to the console API's
/// own check (console admin session or break-glass, stamped by the guard).
async fn admin_token(
    axum::extract::State(scope): axum::extract::State<
        Arc<helios_rest::middleware::auth::AdminTokenScope>,
    >,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !bearer_jwt(request.headers()) {
        return next.run(request).await;
    }
    let Some(state) = AUTH_STATE.get() else {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            "bearer tokens are not accepted: SMART/OIDC authentication is off",
        )
            .into_response();
    };
    let mut request =
        match helios_rest::middleware::auth::authenticate_request(state, request).await {
            Ok(r) => r,
            Err(response) => return response,
        };
    let Some(principal) = request
        .extensions()
        .get::<helios_auth::Principal>()
        .cloned()
    else {
        return (axum::http::StatusCode::UNAUTHORIZED, "invalid token").into_response();
    };
    if !scope.satisfied_for_method(&principal, request.method()) {
        warn!(sub = %principal.subject(), "console admin API refused: token lacks the admin scope");
        return (
            axum::http::StatusCode::FORBIDDEN,
            format!("this administration API requires the scope {}", scope.0),
        )
            .into_response();
    }
    request
        .extensions_mut()
        .insert(helios_admin_auth::AdminUser(format!(
            "token:{}",
            principal.subject()
        )));
    next.run(request).await
}

/// Makes the runtime visible to every layer. Call **last** (outermost).
pub fn layer(app: axum::Router, console: Option<&Arc<ConsoleAuth>>) -> axum::Router {
    match console {
        Some(c) => app.layer(axum::Extension(c.clone())),
        None => app,
    }
}

/// Console actions as FHIR `AuditEvent`s (design §5.2): same shape as the
/// endpoint admin API's events (DICOM 110100 "Application Activity", agent =
/// the console subject with a `via` detail), recorded in the administration
/// trail's tenant ([`helios_audit::ADMIN_AUDIT_TENANT`]); `entity.what` is the object (`ConsoleUser/{name}`,
/// `Endpoint/{name}` for role bindings, `ConsoleSettings/console`).
pub struct ConsoleAudit {
    sink: Arc<dyn helios_audit::AuditSink>,
    source: String,
}

impl ConsoleAudit {
    /// Events into `sink`, observer `source`, in the administration trail.
    /// `_default_tenant` is no longer used (console events used to land in
    /// the default tenant, readable by its endpoint's viewers).
    pub fn new(
        sink: Arc<dyn helios_audit::AuditSink>,
        source: impl Into<String>,
        _default_tenant: impl Into<String>,
    ) -> Self {
        Self {
            sink,
            source: source.into(),
        }
    }

    /// The `AuditEvent` of one console action.
    pub fn build_event(
        &self,
        event: &helios_admin_auth::console::ConsoleAuditEvent,
    ) -> helios_audit::AuditEvent {
        use helios_admin_auth::console::ConsoleAuditAction as A;
        use helios_audit::AuditAction;
        let action = match event.action {
            A::Create => AuditAction::Create,
            A::Update => AuditAction::Update,
            A::Delete => AuditAction::Delete,
            A::Execute => AuditAction::Execute,
        };
        // The trail's "Who" reads the agent's name and `who.display`: the
        // display name followed by the stable subject (`Name (local:alice)`),
        // the subject alone without one — never empty, never only a name the
        // actor chose.
        let name = helios_rest::handlers::admin_endpoints::audit::who_label(
            event.actor_display.as_deref(),
            &event.actor,
        );
        let mut b = helios_audit::AuditEventBuilder::new(self.source.clone())
            .action(action)
            .outcome(if event.success { "0" } else { "4" })
            .outcome_desc(event.description.clone())
            .event_code(helios_audit::balp::event_codes::APPLICATION_ACTIVITY)
            .agent(&event.actor, Some(name.clone()), true)
            .agent_display(name, None)
            .detail("via", event.via.clone())
            .detail("source", "console");
        if let Some(kind) = console_action_kind(event) {
            b = b.subtype_code(kind);
        }
        if let Some((kind, id)) = &event.entity {
            b = b.resource(kind, id);
        }
        for (k, v) in &event.details {
            b = b.detail(k, v.clone());
        }
        // The administration trail's tenant, never the default one (whose
        // viewers would read every account, binding and endpoint name).
        b.tenant(helios_audit::ADMIN_AUDIT_TENANT).build()
    }
}

/// Code system of the console's account and role actions
/// (`AuditEvent.subtype`).
pub const CONSOLE_ACTION_SYSTEM: &str = "urn:helios:console:admin-action";

/// A readable `AuditEvent.subtype` for console account and role actions, in
/// place of the bare restful `update`/`delete` (the administration trail
/// showed a binding change as "Update Endpoint/lab"): role bindings on an
/// endpoint or a terminology scope, and console accounts, whose updates
/// carry role changes.
fn console_action_kind(
    event: &helios_admin_auth::console::ConsoleAuditEvent,
) -> Option<helios_audit::balp::EventCode> {
    use helios_admin_auth::console::ConsoleAuditAction as A;
    let (code, display) = match (event.entity.as_ref().map(|(k, _)| k.as_str()), event.action) {
        (Some("Endpoint" | "Scope"), A::Create | A::Update) => {
            ("role-binding-set", "Role binding set")
        }
        (Some("Endpoint" | "Scope"), A::Delete) => ("role-binding-removed", "Role binding removed"),
        (Some("ConsoleUser"), A::Create) => ("user-created", "Console user created"),
        (Some("ConsoleUser"), A::Update) if event.description.contains("password") => {
            ("user-password-reset", "Console user password reset")
        }
        (Some("ConsoleUser"), A::Update) => ("user-updated", "Console user updated"),
        (Some("ConsoleUser"), A::Delete) => ("user-deleted", "Console user deleted"),
        // The OIDC user directory (pre-provisioning, linking, disable).
        (Some("ConsoleOidcUser"), A::Create) => {
            ("oidc-user-preprovisioned", "OIDC user pre-provisioned")
        }
        (Some("ConsoleOidcUser"), A::Update) if event.description.contains("linked") => {
            ("oidc-user-linked", "OIDC user linked")
        }
        (Some("ConsoleOidcUser"), A::Update) if event.description.contains("disabled") => {
            ("oidc-user-disabled", "OIDC user disabled")
        }
        (Some("ConsoleOidcUser"), A::Update) if event.description.contains("enabled") => {
            ("oidc-user-enabled", "OIDC user enabled")
        }
        (Some("ConsoleOidcUser"), A::Update) => ("oidc-user-updated", "OIDC user updated"),
        (Some("ConsoleOidcUser"), A::Delete) => ("oidc-user-deleted", "OIDC user deleted"),
        (Some("ConsoleOidcUser"), A::Execute) if !event.success => {
            ("oidc-user-not-linked", "OIDC user not linked")
        }
        _ => return None,
    };
    Some(helios_audit::balp::EventCode {
        system: CONSOLE_ACTION_SYSTEM,
        code,
        display,
    })
}

#[async_trait::async_trait]
impl helios_admin_auth::console::ConsoleAuditHook for ConsoleAudit {
    async fn record(&self, event: helios_admin_auth::console::ConsoleAuditEvent) {
        let built = self.build_event(&event);
        self.sink
            .record_in(Some(helios_audit::ADMIN_AUDIT_TENANT), built)
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_origin_strips_the_fhir_path() {
        // SAFETY of the env read: the variable is not set in tests.
        if std::env::var("HFS_CONSOLE_PUBLIC_URL").is_ok() {
            return;
        }
        assert_eq!(
            public_origin("https://hfs.gugulu.tw/fhir"),
            "https://hfs.gugulu.tw"
        );
        assert_eq!(
            public_origin("http://localhost:8080"),
            "http://localhost:8080"
        );
    }

    /// Console, sync and terminology-admin events pass the validator as an
    /// enforce-mode write judges them (the rest of the server's event kinds
    /// are covered in `crates/rest/tests/audit_event_validity.rs`).
    #[tokio::test(flavor = "multi_thread")]
    async fn console_sync_and_hts_admin_events_are_valid() {
        use helios_admin_auth::console::{ConsoleAuditAction, ConsoleAuditEvent};
        let audit = ConsoleAudit::new(Arc::new(helios_audit::NullSink), "Device/hfs", "default");
        let mut events = vec![
            audit.build_event(
                &ConsoleAuditEvent::new("local:root", ConsoleAuditAction::Create, "user created")
                    .via("local")
                    .entity("ConsoleUser", "alice"),
            ),
            audit.build_event(
                &ConsoleAuditEvent::new("mallory", ConsoleAuditAction::Execute, "sign-in failed")
                    .failed(),
            ),
            audit.build_event(
                &ConsoleAuditEvent::new(
                    "admin",
                    ConsoleAuditAction::Update,
                    "console role binding set",
                )
                .entity("Endpoint", "lab")
                .detail("role", "viewer"),
            ),
            crate::manager::sync::sync_event(
                "Device/hfs",
                "run",
                "j1",
                "nightly",
                "Device/hfs-sync",
                true,
                "ran",
            ),
            crate::manager::sync::sync_event(
                "Device/hfs",
                "create",
                "j1",
                "nightly",
                "local:alice",
                false,
                "refused",
            ),
        ];
        #[cfg(feature = "terminology")]
        {
            use helios_hts::admin::audit::{Actor, AuditLog, Outcome};
            for actor in [
                Actor::system(),
                Actor {
                    user: None,
                    address: Some("10.0.0.9".into()),
                    user_agent: None,
                },
            ] {
                events.push(AuditLog::trail_event(
                    "Device/hfs",
                    &actor,
                    "delete-code-system",
                    "http://snomed.info/sct|20250601",
                    Outcome::Success,
                    Some("deleted"),
                ));
            }
        }
        // The core value sets only: a terminology service another test
        // installed in this process must not decide `auto`.
        let config = helios_rest::config::ValidationConfig {
            terminology: "embedded".into(),
            ..Default::default()
        };
        let svc = helios_rest::validation::ValidationService::from_config(
            &config,
            None,
            helios_fhir::FhirVersion::R4,
        );
        for e in events {
            let mut v = serde_json::to_value(&e).unwrap();
            v["resourceType"] = serde_json::Value::from("AuditEvent");
            let errors: Vec<String> = svc
                .validate_resource(helios_fhir::FhirVersion::R4, &v, Vec::new(), None)
                .await
                .into_iter()
                .filter(|i| helios_rest::validation::has_errors(std::slice::from_ref(i)))
                .map(|i| format!("{}: {}", i.path, i.message))
                .collect();
            assert!(errors.is_empty(), "{errors:?}\n{v}");
            for a in v["agent"].as_array().unwrap() {
                if let Some(r) = a["who"]["reference"].as_str() {
                    assert!(r.contains('/'), "bare reference {r} in {v}");
                }
            }
        }
    }

    /// Console events land in the administration trail, never the default
    /// tenant (whose endpoint viewers would read accounts and bindings).
    #[tokio::test]
    async fn console_events_go_to_the_admin_audit_tenant() {
        use helios_admin_auth::console::{ConsoleAuditAction, ConsoleAuditEvent, ConsoleAuditHook};
        #[derive(Default)]
        struct Capture(std::sync::Mutex<Vec<Option<String>>>);
        #[async_trait::async_trait]
        impl helios_audit::AuditSink for Capture {
            async fn record(&self, event: helios_audit::AuditEvent) {
                self.record_in(None, event).await;
            }
            async fn record_in(&self, tenant: Option<&str>, _event: helios_audit::AuditEvent) {
                self.0.lock().unwrap().push(tenant.map(str::to_string));
            }
            async fn flush(&self) {}
            fn name(&self) -> &str {
                "capture"
            }
        }
        let sink = Arc::new(Capture::default());
        let audit = ConsoleAudit::new(sink.clone(), "Device/hfs", "default");
        audit
            .record(ConsoleAuditEvent::new(
                "local:root",
                ConsoleAuditAction::Create,
                "console user created",
            ))
            .await;
        assert_eq!(
            *sink.0.lock().unwrap(),
            vec![Some(helios_audit::ADMIN_AUDIT_TENANT.to_string())]
        );
    }

    /// Every console event names its actor in the trail's "Who" (the agent's
    /// name and `who.display`), the break-glass account's API calls — which
    /// carry a bare subject — included; role bindings and account changes
    /// carry a readable action, not the bare restful `update`.
    #[test]
    fn console_events_name_their_actor_and_label_role_changes() {
        use helios_admin_auth::console::{ConsoleAuditAction as A, ConsoleAuditEvent};
        let audit = ConsoleAudit::new(Arc::new(helios_audit::NullSink), "Device/hfs", "default");
        let cases = [
            (
                ConsoleAuditEvent::new("admin", A::Update, "console role binding set")
                    .entity("Endpoint", "lab")
                    .detail("subject", "local:bob")
                    .detail("role", "viewer"),
                "admin",
                Some("role-binding-set"),
            ),
            (
                ConsoleAuditEvent::new("admin", A::Delete, "console role binding removed")
                    .entity("Scope", "terminology"),
                "admin",
                Some("role-binding-removed"),
            ),
            (
                ConsoleAuditEvent::new("local:root", A::Update, "console user updated")
                    .display("Root")
                    .entity("ConsoleUser", "bob")
                    .detail("role", "auditor"),
                "Root (local:root)",
                Some("user-updated"),
            ),
            (
                ConsoleAuditEvent::new("local:root", A::Update, "console user password reset")
                    .entity("ConsoleUser", "bob"),
                "local:root",
                Some("user-password-reset"),
            ),
            (
                ConsoleAuditEvent::new(
                    "oidc:https://idp|42",
                    A::Update,
                    "console OIDC user linked",
                )
                .display("Pat Lee")
                .entity("ConsoleOidcUser", "p1"),
                "Pat Lee (oidc:https://idp|42)",
                Some("oidc-user-linked"),
            ),
            (
                ConsoleAuditEvent::new(
                    "local:root",
                    A::Create,
                    "console OIDC user pre-provisioned",
                )
                .entity("ConsoleOidcUser", "p2"),
                "local:root",
                Some("oidc-user-preprovisioned"),
            ),
            (
                ConsoleAuditEvent::new(
                    "oidc:https://idp|43",
                    A::Execute,
                    "console OIDC user not linked",
                )
                .display("oidc:https://idp|43")
                .entity("ConsoleOidcUser", "p3")
                .failed(),
                "oidc:https://idp|43",
                Some("oidc-user-not-linked"),
            ),
            (
                ConsoleAuditEvent::new("oidc:https://idp|42", A::Execute, "console sign-in"),
                "oidc:https://idp|42",
                None,
            ),
        ];
        for (event, who, kind) in cases {
            let v = serde_json::to_value(audit.build_event(&event)).unwrap();
            assert_eq!(v["agent"][0]["who"]["display"], who, "{v}");
            assert_eq!(v["agent"][0]["name"], who, "{v}");
            match kind {
                Some(code) => {
                    assert_eq!(v["subtype"][0]["system"], CONSOLE_ACTION_SYSTEM, "{v}");
                    assert_eq!(v["subtype"][0]["code"], code, "{v}");
                    assert!(v["subtype"][0]["display"].as_str().is_some(), "{v}");
                }
                None => assert_ne!(v["subtype"][0]["system"], CONSOLE_ACTION_SYSTEM, "{v}"),
            }
        }
    }

    #[test]
    fn console_events_are_admin_audit_events() {
        use helios_admin_auth::console::{ConsoleAuditAction, ConsoleAuditEvent};
        let audit = ConsoleAudit::new(Arc::new(helios_audit::NullSink), "Device/hfs", "default");
        let ok = audit.build_event(
            &ConsoleAuditEvent::new(
                "local:root",
                ConsoleAuditAction::Create,
                "console user created",
            )
            .via("local")
            .entity("ConsoleUser", "alice")
            .detail("role", "editor"),
        );
        let v = serde_json::to_value(&ok).unwrap().to_string();
        for needle in [
            "ConsoleUser/alice",
            "local:root",
            "console user created",
            "110100",
            "editor",
        ] {
            assert!(v.contains(needle), "{needle} missing in {v}");
        }
        let refused = audit.build_event(
            &ConsoleAuditEvent::new(
                "mallory",
                ConsoleAuditAction::Execute,
                "console sign-in failed",
            )
            .failed(),
        );
        let v = serde_json::to_value(&refused).unwrap();
        assert_eq!(v["outcome"], "4", "{v}");
    }
}
