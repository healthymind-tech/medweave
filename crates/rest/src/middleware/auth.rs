//! Authentication and authorization middleware.
//!
//! Two middleware layers work together:
//!
//! 1. [`auth_middleware`] — Validates Bearer tokens and injects [`Principal`]
//!    into request extensions. Returns 401 for invalid/missing tokens.
//!
//! 2. [`authz_middleware`] — Checks the [`Principal`]'s SMART scopes against
//!    the requested FHIR operation. Returns 403 for insufficient scopes.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use helios_audit::{AuditAction, AuditEventBuilder, AuditSink, ExclusionFilter};

use crate::audit::AttributeToPrincipal;
use crate::error::ForbiddenReason;
use helios_auth::{
    AccessScope, AuthConfig, AuthError, AuthProvider, FhirOperation, Principal, SmartPermissions,
    SmartScopePolicy,
};
use helios_fhir::FhirVersion;
use tracing::{debug, warn};

use crate::middleware::tenant_prefix::extract_tenant_from_path;

/// Shared state for the auth middleware layers.
pub struct AuthMiddlewareState {
    /// The token validation provider.
    pub provider: Arc<dyn AuthProvider>,
    /// Auth configuration.
    pub config: Arc<AuthConfig>,
    /// Audit event sink.
    pub audit_sink: Arc<dyn AuditSink>,
    /// Source observer reference for audit events.
    pub audit_source_observer: String,
    /// Exclusion filter for audit events.
    pub audit_exclusion_filter: ExclusionFilter,
    /// Whether URL-path tenant routing (`url_path`/`both`) is enabled.
    ///
    /// When set, the tenant prefix is stripped from the request path *inside*
    /// the FHIR router, which runs downstream of the authorization layer — so
    /// `authz_middleware` sees the un-stripped `/{tenant}/{type}/{id}` path and
    /// must strip the leading tenant segment itself before classifying the
    /// operation. In `header_only` mode this is `false` and the path is used
    /// verbatim.
    pub tenant_url_routing: bool,
    /// Browser login sessions for the web UI (issue #1449). When set, a
    /// request that carries the UI session cookie and **no** `Authorization`
    /// header has the session's access token injected as its bearer before
    /// validation, so the pages' own browser-originated FHIR calls are
    /// authenticated with no change to the validation, scope or audit path.
    /// `None` when the interactive login is not configured.
    pub sessions: Option<Arc<helios_auth::SessionStore>>,
    /// The administrator sign-in (`HFS_ADMIN_PASSWORD`), when configured.
    /// Its credential — `Authorization: Basic`, a non-JWT `Bearer <password>`,
    /// or the admin session cookie (same-site writes only) — authenticates as
    /// an administrator principal holding every scope, so the password keeps
    /// working for the console and scripts alongside SMART tokens.
    pub admin: Option<helios_admin_auth::AdminGate>,
    /// The server's public base URL (`HFS_BASE_URL`). Behind a reverse proxy
    /// that rewrites `Host`, a browser's `Origin` names this, not `Host`, so
    /// the session cookie's same-origin check accepts either.
    pub public_base_url: String,
}

/// Issuer stamped on the principal an administrator credential produces.
pub const ADMIN_ISSUER: &str = "urn:helios:admin";

/// Scopes granted to the administrator principal: every resource permission
/// and every operation scope.
const ADMIN_SCOPES: &str = "system/*.cruds system/purge system/reindex system/bulk-submit";

fn admin_principal(user: &str) -> Principal {
    let mut claims = serde_json::Map::new();
    claims.insert("admin".to_string(), serde_json::Value::Bool(true));
    Principal {
        subject: user.to_string(),
        issuer: ADMIN_ISSUER.to_string(),
        tenant_id: None,
        scopes: helios_auth::ScopeSet::parse(ADMIN_SCOPES),
        jti: None,
        expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
        custom_claims: claims,
        launch_context: None,
    }
}

/// Whether an `Authorization` value is a bearer JWT (three base64url parts,
/// the first a JSON object, so `eyJ…`), as opposed to Basic or a bearer
/// password.
fn is_jwt_bearer(value: &str) -> bool {
    value
        .strip_prefix("Bearer ")
        .is_some_and(|t| t.starts_with("eyJ") && t.split('.').count() == 3 && !t.contains(' '))
}

/// The scope policy of the endpoint a request addresses, stored in the
/// request extensions by the per-endpoint auth layer
/// (`crate::endpoint::auth`). [`authenticate`] filters a validated token's
/// scopes by it. Absent for the environment-configured (inherited) auth,
/// which applies no policy.
#[derive(Debug, Clone)]
pub struct EndpointScopePolicy(pub helios_endpoints::model::ScopePolicy);

/// The context (`patient`, `user`, `system`) of a SMART scope string, or
/// `None` for a scope that is not context-qualified (`openid`, `fhirUser`,
/// `launch/patient`, `offline_access`, …).
fn scope_context(raw: &str) -> Option<&str> {
    let (context, _) = raw.split_once('/')?;
    matches!(context, "patient" | "user" | "system").then_some(context)
}

/// Whether a SMART scope uses the v1 permission syntax (`.read`, `.write`,
/// `.*`).
fn is_v1_scope(raw: &str) -> bool {
    let head = raw.split('?').next().unwrap_or(raw);
    head.rsplit_once('.')
        .is_some_and(|(_, perm)| matches!(perm, "read" | "write" | "*"))
}

/// Filters a principal's scopes by an endpoint's [`ScopePolicy`]
/// (`docs/design/fhir-server-manager.md` §6):
///
/// * scopes of a context the endpoint does not allow (`allowPatient`,
///   `allowUser`, `allowSystem` = false) are ignored, operation scopes
///   (`system/purge`, …) included;
/// * SMART v1 scopes are ignored when `acceptV1` is false;
/// * scopes that are not context-qualified (`openid`, `launch/patient`) stay.
///
/// A token that held context-qualified scopes and keeps none is refused
/// (`Err` with the reason, answered `403`): every scope it carries is of a
/// kind this endpoint does not accept.
///
/// [`ScopePolicy`]: helios_endpoints::model::ScopePolicy
pub fn apply_scope_policy(
    principal: &mut Principal,
    policy: &helios_endpoints::model::ScopePolicy,
) -> Result<(), String> {
    let allowed = |context: &str| match context {
        "patient" => policy.allow_patient,
        "user" => policy.allow_user,
        "system" => policy.allow_system,
        _ => true,
    };
    let raw = principal.scopes.raw().to_vec();
    let qualified = raw.iter().filter(|s| scope_context(s).is_some()).count();
    let kept: Vec<String> = raw
        .iter()
        .filter(|s| match scope_context(s) {
            None => true,
            Some(ctx) => allowed(ctx) && (policy.accept_v1 || !is_v1_scope(s)),
        })
        .cloned()
        .collect();
    if kept.len() == raw.len() {
        return Ok(());
    }
    let kept_qualified = kept.iter().filter(|s| scope_context(s).is_some()).count();
    if qualified > 0 && kept_qualified == 0 {
        let mut refused = Vec::new();
        for (ctx, on) in [
            ("patient/", policy.allow_patient),
            ("user/", policy.allow_user),
            ("system/", policy.allow_system),
        ] {
            if !on {
                refused.push(ctx);
            }
        }
        let mut why = if refused.is_empty() {
            String::new()
        } else {
            format!("{} scopes are not accepted", refused.join(", "))
        };
        if !policy.accept_v1 {
            if !why.is_empty() {
                why.push_str("; ");
            }
            why.push_str("SMART v1 scopes are not accepted");
        }
        return Err(format!(
            "none of the token's scopes is accepted by this endpoint ({why})"
        ));
    }
    principal.scopes = helios_auth::ScopeSet::parse_array(&kept);
    Ok(())
}

/// The principal a console session stands for on an endpoint
/// (`docs/design/fhir-server-manager.md` D-10): issuer
/// [`helios_endpoints::CONSOLE_ISSUER`], the console subject, and the scopes
/// of `scopes` (from [`helios_endpoints::ConsoleRole::data_scopes`]).
pub fn console_principal(console: &helios_endpoints::ConsolePrincipal, scopes: &str) -> Principal {
    let mut claims = serde_json::Map::new();
    claims.insert("console".to_string(), serde_json::Value::Bool(true));
    claims.insert(
        "name".to_string(),
        serde_json::Value::String(console.display_name.clone()),
    );
    Principal {
        subject: console.subject.clone(),
        issuer: helios_endpoints::CONSOLE_ISSUER.to_string(),
        tenant_id: None,
        scopes: helios_auth::ScopeSet::parse(scopes),
        jti: None,
        expires_at: chrono::Utc::now() + chrono::Duration::minutes(5),
        custom_claims: claims,
        launch_context: None,
    }
}

/// The scope `/admin/**` APIs of the FHIR server manager (endpoints, sync,
/// console users) require of a JWT (`HFS_ADMIN_TOKEN_SCOPE`, default
/// `system/*.cruds`; design §6). The older `/admin/packages` and
/// `/admin/tenants` keep [`admin_authz_middleware`]'s `system/*.r` rule.
#[derive(Debug, Clone)]
pub struct AdminTokenScope(pub String);

impl AdminTokenScope {
    /// From `HFS_ADMIN_TOKEN_SCOPE` (blank = `system/*.cruds`).
    pub fn from_env() -> Self {
        Self(
            std::env::var("HFS_ADMIN_TOKEN_SCOPE")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "system/*.cruds".to_string()),
        )
    }

    /// Whether `principal` holds every scope of this requirement: the
    /// administrator credential always does; a resource scope is satisfied
    /// by an unconstrained `system/` scope covering its type with at least
    /// its permissions; an operation scope (`system/purge`) by itself.
    pub fn satisfied_by(&self, principal: &Principal) -> bool {
        self.satisfied_with(principal, SmartPermissions::empty())
    }

    /// [`satisfied_by`](Self::satisfied_by) for a request with `method`: each
    /// resource scope of the requirement must also carry the bit the method
    /// implies ([`admin_tier_permission`]), so a relaxed read-only
    /// `HFS_ADMIN_TOKEN_SCOPE` admits a token to look, never to change.
    pub fn satisfied_for_method(&self, principal: &Principal, method: &axum::http::Method) -> bool {
        self.satisfied_with(principal, admin_tier_permission(method).0)
    }

    fn satisfied_with(&self, principal: &Principal, extra: SmartPermissions) -> bool {
        if principal.issuer == ADMIN_ISSUER {
            return true;
        }
        self.0.split_whitespace().all(|required| {
            match helios_auth::scope::SmartScope::parse(required) {
                Some(req) => principal.scopes.scopes().iter().any(|have| {
                    have.context == helios_auth::scope::ScopeContext::System
                        && have.constraints.is_empty()
                        && have.permissions.contains(req.permissions | extra)
                        && match (&have.resource_type, &req.resource_type) {
                            (helios_auth::scope::ResourceTypeSpec::Wildcard, _) => true,
                            (a, b) => a == b,
                        }
                }),
                None => principal.scopes.raw().iter().any(|s| s == required),
            }
        })
    }
}

/// Authorization for the manager's admin APIs: a principal (JWT of the
/// environment's issuer, console session, administrator credential) must
/// satisfy [`AdminTokenScope`]; `403` otherwise. Without a principal (auth
/// off: the admin guard in front decides) the request passes.
pub async fn admin_token_scope_middleware(
    State(required): State<Arc<AdminTokenScope>>,
    request: Request,
    next: Next,
) -> Response {
    match request.extensions().get::<Principal>() {
        Some(p) if !required.satisfied_for_method(p, request.method()) => {
            warn!(sub = %p.subject(), "Admin API refused: token lacks the admin scope");
            forbidden_response(&format!(
                "this administration API requires the scope {}",
                required.0
            ))
        }
        _ => next.run(request).await,
    }
}

/// Whether an anonymous request may proceed in write-protect mode: reads and
/// searches, `$validate` and `$everything` (also in their POST forms) — but
/// not bulk export, job status/output, or per-user settings, which act for
/// or on behalf of someone.
pub fn anonymous_read_allowed(method: &str, path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let needs_identity = segments.iter().any(|s| {
        matches!(
            *s,
            "$export"
                | "export"
                | "export-status"
                | "export-file"
                | "$bulk-submit"
                | "$bulk-submit-status"
                | "bulk-submit-status"
                | "bulk-submit-file"
                | "$reindex"
                | "$reindex-status"
                | "$purge"
                | "_user"
                | "$sql-run"
                | "$sql-export"
                | "$nl-search"
                | "$get-ws-binding-token"
        )
    });
    if needs_identity {
        return false;
    }
    match method {
        "GET" | "HEAD" | "OPTIONS" => true,
        // Only the routed read-shaped POSTs, by shape as well as name (fork):
        // `/{type}/_search`, `/{type}/$validate`, `/{type}/{id}/$validate`
        // and `$everything` at type or instance level. A path that merely
        // ends in one of these names is not admitted anonymously.
        "POST" => matches!(
            segments.as_slice(),
            [_, "_search" | "$validate" | "$everything"] | [_, _, "$validate" | "$everything"]
        ),
        _ => false,
    }
}

/// Paths that are exempt from authentication.
const EXEMPT_PATHS: &[&str] = &[
    "/metadata",
    "/health",
    "/_liveness",
    "/_readiness",
    "/.well-known/smart-configuration",
    "/.well-known/bulk-submit-jwks.json",
    "/$versions",
];

/// Check if a request path is exempt from authentication.
///
/// Only exact matches are allowed to prevent path traversal bypasses
/// (e.g., `/Patient/metadata` must NOT be treated as exempt).
fn is_exempt_path(path: &str) -> bool {
    let path = path.trim_end_matches('/');
    EXEMPT_PATHS.contains(&path)
}

/// The span over which one peer's failed authentications are counted.
const FAILED_AUTH_WINDOW: Duration = Duration::from_secs(60);

/// Failed authentications from one peer that are logged and audited in full
/// per [`FAILED_AUTH_WINDOW`]. The rest of the window's failures are counted
/// and reported as one summary.
const FAILED_AUTH_REPORTED_PER_WINDOW: u32 = 10;

/// Most peers tracked at once. Past it, a peer not yet tracked shares the
/// [`FAILED_AUTH_OVERFLOW_SOURCE`] budget, so inventing source addresses
/// neither grows the map nor buys a fresh budget each.
const FAILED_AUTH_MAX_PEERS: usize = 4096;

/// An IPv6 peer is tracked by its network of this many bits, as a client is
/// normally given at least that much and can send from any address in it.
const FAILED_AUTH_IPV6_PREFIX: u8 = 64;

/// How often a full map is scanned for peers whose window has closed.
const FAILED_AUTH_PRUNE_INTERVAL: Duration = Duration::from_secs(1);

/// The source a failure is counted under when the map is full.
const FAILED_AUTH_OVERFLOW_SOURCE: &str = "other peers";

/// The source a failure is counted under when the server records no peer
/// address for the request.
const FAILED_AUTH_UNKNOWN_SOURCE: &str = "unknown peer";

/// One source's failed authentications in its current window.
struct PeerFailures {
    window_start: Instant,
    reported: u32,
    suppressed: u64,
}

/// What to do about one failed authentication.
#[derive(Debug, PartialEq, Eq)]
struct FailureReport {
    /// What the failure was counted under: the peer address (an IPv6 one as
    /// its network), or one of the shared sources.
    source: String,
    /// Whether this failure is logged and audited in full.
    report: bool,
    /// Whether this is the first failure of the window left unreported.
    suppression_starts: bool,
    /// Failures from this source left unreported in its previous window.
    suppressed_earlier: u64,
    /// Failures left unreported from sources that are no longer tracked.
    suppressed_evicted: u64,
}

/// Bounds the log lines and audit records failed authentication produces.
///
/// Each source gets [`FAILED_AUTH_REPORTED_PER_WINDOW`] full reports per
/// [`FAILED_AUTH_WINDOW`]; further failures are only counted. The count is
/// handed back with the source's first failure after the window closes, or,
/// when the source was dropped from a full map first, with the next reported
/// failure from any source.
struct FailedAuthThrottle {
    peers: HashMap<String, PeerFailures>,
    evicted_suppressed: u64,
    last_prune: Option<Instant>,
}

impl FailedAuthThrottle {
    fn new() -> Self {
        Self {
            peers: HashMap::new(),
            evicted_suppressed: 0,
            last_prune: None,
        }
    }

    /// Counts one failed authentication from `peer` at `now`.
    fn note(&mut self, peer: Option<IpAddr>, now: Instant) -> FailureReport {
        let mut source = match peer {
            Some(ip) => crate::extractors::rate_limit_peer(ip, FAILED_AUTH_IPV6_PREFIX).to_string(),
            None => FAILED_AUTH_UNKNOWN_SOURCE.to_string(),
        };
        if self.peers.len() >= FAILED_AUTH_MAX_PEERS && !self.peers.contains_key(&source) {
            if self
                .last_prune
                .is_none_or(|at| now.duration_since(at) >= FAILED_AUTH_PRUNE_INTERVAL)
            {
                self.prune(now);
            }
            if self.peers.len() >= FAILED_AUTH_MAX_PEERS {
                source = FAILED_AUTH_OVERFLOW_SOURCE.to_string();
            }
        }

        let failures = self.peers.entry(source.clone()).or_insert(PeerFailures {
            window_start: now,
            reported: 0,
            suppressed: 0,
        });
        let mut suppressed_earlier = 0;
        if now.duration_since(failures.window_start) >= FAILED_AUTH_WINDOW {
            suppressed_earlier = failures.suppressed;
            *failures = PeerFailures {
                window_start: now,
                reported: 0,
                suppressed: 0,
            };
        }

        if failures.reported < FAILED_AUTH_REPORTED_PER_WINDOW {
            failures.reported += 1;
            FailureReport {
                source,
                report: true,
                suppression_starts: false,
                suppressed_earlier,
                suppressed_evicted: std::mem::take(&mut self.evicted_suppressed),
            }
        } else {
            failures.suppressed = failures.suppressed.saturating_add(1);
            FailureReport {
                source,
                report: false,
                suppression_starts: failures.suppressed == 1,
                suppressed_earlier: 0,
                suppressed_evicted: 0,
            }
        }
    }

    /// Drops the sources whose window has closed, keeping the count of the
    /// failures they left unreported.
    fn prune(&mut self, now: Instant) {
        let mut evicted: u64 = 0;
        self.peers.retain(|_, failures| {
            let open = now.duration_since(failures.window_start) < FAILED_AUTH_WINDOW;
            if !open {
                evicted = evicted.saturating_add(failures.suppressed);
            }
            open
        });
        self.evicted_suppressed = self.evicted_suppressed.saturating_add(evicted);
        self.last_prune = Some(now);
    }
}

/// The failed-authentication counts, shared by every route the auth
/// middleware guards.
static FAILED_AUTH: LazyLock<Mutex<FailedAuthThrottle>> =
    LazyLock::new(|| Mutex::new(FailedAuthThrottle::new()));

/// What a request refused for its origin adds to its failure report (#3183).
struct OriginRefusal<'a> {
    /// The `Origin` and `Sec-Fetch-Site` the request declared.
    origin: &'a helios_auth::RequestOrigin,
    /// The owner of the session the request's cookie names, when this node
    /// holds such a session.
    user: Option<&'a helios_auth::SessionPrincipal>,
}

/// Logs and audits one failed authentication, within the peer's budget.
///
/// The first [`FAILED_AUTH_REPORTED_PER_WINDOW`] failures from a peer in a
/// [`FAILED_AUTH_WINDOW`] each write an AuditEvent with outcome `8` (unless
/// the path is excluded from auditing) and, for anything but a missing
/// header, a `warn!` line. Later ones in the window are counted, logged at
/// `debug!`, and reported as one summary line and one summary AuditEvent
/// once the window has closed.
///
/// A session cookie refused for the request's origin (`refusal`) is a failure
/// like any other and draws on the same budget: a request needs no credential
/// to be refused that way. When it is reported, its line and its event carry
/// the declared origin and the session's user.
async fn report_auth_failure(
    auth_state: &AuthMiddlewareState,
    peer: Option<IpAddr>,
    path: &str,
    method: &str,
    err: &AuthError,
    refusal: Option<&OriginRefusal<'_>>,
) {
    let report = FAILED_AUTH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .note(peer, Instant::now());

    if report.suppressed_earlier > 0 {
        record_suppressed_failures(auth_state, report.suppressed_earlier, &report.source).await;
    }
    if report.suppressed_evicted > 0 {
        record_suppressed_failures(
            auth_state,
            report.suppressed_evicted,
            "peers that are no longer tracked",
        )
        .await;
    }

    if !report.report {
        if report.suppression_starts {
            warn!(
                peer = %report.source,
                window_secs = FAILED_AUTH_WINDOW.as_secs(),
                "Repeated authentication failures: further ones from this peer are counted, \
                 not logged or audited one by one, until the window closes"
            );
        }
        debug!(error = %err, path = %path, peer = %report.source, "Authentication failed");
        return;
    }

    if let Some(refusal) = refusal {
        warn!(
            path = %path,
            method = %method,
            origin = refusal.origin.origin.as_deref().unwrap_or(""),
            sec_fetch_site = refusal.origin.sec_fetch_site.as_deref().unwrap_or(""),
            sub = refusal.user.map(|u| u.subject.as_str()).unwrap_or(""),
            "Session cookie refused: cross-origin request"
        );
        if !auth_state.audit_exclusion_filter.is_excluded(path, method) {
            crate::audit::record_cross_origin_refusal(
                auth_state.audit_sink.as_ref(),
                &auth_state.audit_source_observer,
                refusal.origin,
                refusal.user,
            )
            .await;
        }
        return;
    }

    if !matches!(err, AuthError::MissingToken) {
        warn!(error = %err, path = %path, "Authentication failed");
    }
    if !auth_state.audit_exclusion_filter.is_excluded(path, method) {
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("8")
            .outcome_desc(err.to_string())
            .build();
        auth_state.audit_sink.record(event).await;
    }
}

/// Writes the one log line and the one AuditEvent that stand for `count`
/// failed authentications from `source` that were not reported one by one.
async fn record_suppressed_failures(auth_state: &AuthMiddlewareState, count: u64, source: &str) {
    warn!(
        count,
        peer = %source,
        "Authentication failures that were not logged or audited one by one"
    );
    let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
        .action(AuditAction::Execute)
        .outcome("8")
        .outcome_desc(format!(
            "{count} further failed authentications from {source} were not recorded individually"
        ))
        .build();
    auth_state.audit_sink.record(event).await;
}

/// What a request's web-UI session cookie amounts to (issue #1449).
enum SessionBearer {
    /// The bearer the session stands for.
    Bearer(String),
    /// No usable session: none is configured, the request carries no session
    /// cookie, or the session's access token has expired and could not be
    /// refreshed, which drops the session.
    NoSession,
    /// The request carries a session cookie but came from another origin, a
    /// sibling subdomain included, so the cookie was not looked at as a
    /// credential. Holds the owner of the session the cookie names, when
    /// this node holds such a session.
    RefusedForOrigin(Option<helios_auth::SessionPrincipal>),
}

/// Resolves the session cookie of a request that sent no `Authorization`.
///
/// The cookie is read under the name the session store issues it
/// ([`helios_auth::LoginConfig::session_cookie`]: `__Host-hfs_session` when
/// it is `Secure`, upstream #3338), and stands in for a bearer only when the
/// request comes from this origin ([`helios_auth::is_cross_origin`]),
/// whatever its method (upstream #3375): a read from another origin runs
/// searches as the user and keeps the session alive just as a write would.
/// The public origin (`HFS_BASE_URL`) counts as this origin, since a
/// `Host`-rewriting proxy leaves it in the browser's `Origin`.
async fn session_bearer(
    auth_state: &AuthMiddlewareState,
    headers: &axum::http::HeaderMap,
) -> SessionBearer {
    let Some(sessions) = auth_state.sessions.as_ref() else {
        return SessionBearer::NoSession;
    };
    let Some(session_id) = helios_auth::cookie_value(headers, sessions.config().session_cookie())
    else {
        return SessionBearer::NoSession;
    };
    if helios_auth::is_cross_origin(headers, &auth_state.public_base_url) {
        return SessionBearer::RefusedForOrigin(
            sessions.get(&session_id).map(|session| session.principal),
        );
    }
    match sessions.access_token(&session_id).await {
        helios_auth::AccessOutcome::Token(token) => {
            SessionBearer::Bearer(format!("Bearer {token}"))
        }
        helios_auth::AccessOutcome::NoSession => SessionBearer::NoSession,
    }
}

/// Authentication middleware.
///
/// Validates the `Authorization: Bearer <token>` header using the configured
/// [`AuthProvider`]. On success, inserts a [`Principal`] into request extensions.
/// On failure, returns a 401 Unauthorized response with an OperationOutcome.
///
/// Exempt paths (health, metadata, SMART discovery) bypass authentication.
pub async fn auth_middleware(
    State(auth_state): State<Arc<AuthMiddlewareState>>,
    request: Request,
    next: Next,
) -> Response {
    authenticate(&auth_state, request, next).await
}

/// The body of [`auth_middleware`] for a given state. The per-endpoint auth
/// layer (`crate::endpoint::auth`) runs it with the state of the endpoint a
/// request addresses; [`auth_middleware`] with the one state it was given.
///
/// When the request carries an [`EndpointScopePolicy`] (the endpoint's scope
/// policy, set by the per-endpoint layer), a validated token's scopes are
/// filtered by it before the principal is stored (see
/// [`apply_scope_policy`]).
pub async fn authenticate(
    auth_state: &AuthMiddlewareState,
    request: Request,
    next: Next,
) -> Response {
    match authenticate_request(auth_state, request).await {
        Ok(request) => next.run(request).await,
        Err(response) => response,
    }
}

/// Authentication of the admin tier (`/admin/**`, the cross-tenant console
/// metrics): [`auth_middleware`], plus the console sign-in session.
///
/// A request with no `Authorization` whose cookie names a live console
/// session (the [`helios_admin_auth::console::ConsoleAuth`] runtime the
/// server puts on every request) is decided by the console's own admin API
/// rule, [`helios_admin_auth::console::guard::admin_api`] — the one the
/// server's admin guard applies in front of `/admin`: the session's system
/// role and per-endpoint bindings
/// ([`helios_admin_auth::console::access::admin_api_requirement`]), `404` for
/// an endpoint the user holds no role on, and a same-site `Origin` plus the
/// session's `X-CSRF-Token` on writes. An admitted request carries the
/// [`helios_endpoints::ConsolePrincipal`] and no FHIR [`Principal`], so the
/// tier's scope layers step aside and the routers' own authorizers (the
/// endpoint admin API's `ConsoleAdminAuthorizer`) decide by role, as they do
/// with FHIR auth off. Everything else — a bearer token, the administrator
/// credential, no session — meets [`auth_middleware`] unchanged.
///
/// Only the admin tier mounts this: on the FHIR routes a console session is
/// a credential solely through the per-endpoint layer
/// (`crate::endpoint::auth`), mapped to SMART scopes there.
pub async fn admin_auth_middleware(
    State(auth_state): State<Arc<AuthMiddlewareState>>,
    request: Request,
    next: Next,
) -> Response {
    use helios_admin_auth::console::{ConsoleAuth, guard};
    if !request.headers().contains_key(header::AUTHORIZATION)
        && let Some(console) = request.extensions().get::<Arc<ConsoleAuth>>().cloned()
        && console.resolve(request.headers()).await.is_some()
    {
        return match guard::admin_api(&console, request).await {
            guard::AdminApiDecision::Admit(mut admitted) => {
                if let Some(p) = admitted
                    .extensions()
                    .get::<helios_endpoints::ConsolePrincipal>()
                    .cloned()
                {
                    admitted.extensions_mut().insert(console_audit_agent(&p));
                }
                next.run(admitted).await
            }
            guard::AdminApiDecision::Refuse(response) => response,
            guard::AdminApiDecision::PasswordGate(back) => {
                authenticate(&auth_state, back, next).await
            }
        };
    }
    authenticate(&auth_state, request, next).await
}

/// The audit agent of a console session: its subject under
/// [`helios_endpoints::CONSOLE_ISSUER`], shown as its display name followed
/// by that subject (`Name (local:alice)`, the subject alone without one).
fn console_audit_agent(p: &helios_endpoints::ConsolePrincipal) -> helios_audit::AuditAgent {
    helios_audit::AuditAgent {
        subject: p.subject.clone(),
        issuer: Some(helios_endpoints::CONSOLE_ISSUER.to_string()),
        reference: None,
        display: Some(crate::handlers::admin_endpoints::audit::who_label(
            Some(&p.display_name),
            &p.subject,
        )),
    }
}

/// [`authenticate`] without running the rest of the stack: the request with
/// its principal (if any) to continue with, or the response that ends it.
// The `Err` is the response that ends the request, returned at once.
#[allow(clippy::result_large_err)]
pub async fn authenticate_request(
    auth_state: &AuthMiddlewareState,
    mut request: Request,
) -> Result<Request, Response> {
    let path = request.uri().path().to_string();
    let method = request.method().to_string();
    let peer = request
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|info| info.0.ip());

    // Skip auth for exempt paths
    if is_exempt_path(&path) {
        debug!(path = %path, "Exempt path, skipping authentication");
        return Ok(request);
    }

    // Extract Authorization header
    let auth_header = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    // A browser signed in through the web UI carries a session cookie, not a
    // bearer (#1449). Turn a valid session into the bearer it stands for and
    // let the normal validation below run on it. Only when the request sent no
    // `Authorization` of its own — an explicit bearer always wins — and never
    // for a request from another origin, so no other origin can ride the
    // cookie: that refusal is answered `401`, logged and audited as such.
    let auth_header = match auth_header {
        Some(h) => Some(h),
        None => match session_bearer(auth_state, request.headers()).await {
            SessionBearer::Bearer(bearer) => {
                if let Ok(value) = bearer.parse() {
                    request.headers_mut().insert(header::AUTHORIZATION, value);
                }
                Some(bearer)
            }
            SessionBearer::NoSession => None,
            // Write-protect mode serves this read anonymously anyway: the
            // cookie is simply not used.
            SessionBearer::RefusedForOrigin(_)
                if auth_state.config.effective_mode() == helios_auth::AuthMode::WriteProtect
                    && anonymous_read_allowed(&method, &path) =>
            {
                None
            }
            SessionBearer::RefusedForOrigin(user) => {
                let origin = helios_auth::RequestOrigin::from_headers(request.headers());
                report_auth_failure(
                    auth_state,
                    peer,
                    &path,
                    &method,
                    &AuthError::CrossOriginRefused,
                    Some(&OriginRefusal {
                        origin: &origin,
                        user: user.as_ref(),
                    }),
                )
                .await;
                return Err(unauthorized_response(
                    &AuthError::CrossOriginRefused.to_string(),
                ));
            }
        },
    };

    // The administrator credential (`HFS_ADMIN_PASSWORD`) authenticates as an
    // administrator: Basic or a bearer password, or the admin session cookie
    // when no `Authorization` was sent. A bearer JWT always goes to the IdP
    // validation below.
    if let Some(auth) = auth_state.admin.as_ref().and_then(|gate| gate.auth()) {
        let credential = auth_header.as_deref().is_some_and(|h| !is_jwt_bearer(h));
        let cookie = auth_header.is_none() && auth.session_user(request.headers()).is_some();
        if credential || cookie {
            match auth.authorize(request.method(), request.headers(), peer) {
                Ok(granted) => {
                    debug!(user = %granted.user, "Authenticated with the administrator credential");
                    let principal = admin_principal(&granted.user);
                    request
                        .extensions_mut()
                        .insert(crate::audit::audit_agent(&principal));
                    request.extensions_mut().insert(principal);
                    return Ok(request);
                }
                Err(helios_admin_auth::Denial::CrossOrigin) => {
                    return Err(forbidden_response("cross-site request refused"));
                }
                Err(helios_admin_auth::Denial::RateLimited(left)) => {
                    let mut response = (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(serde_json::json!({
                            "resourceType": "OperationOutcome",
                            "issue": [{"severity": "error", "code": "throttled",
                                       "diagnostics": "too many failed sign-in attempts"}]
                        })),
                    )
                        .into_response();
                    if let Ok(v) = left.as_secs().max(1).to_string().parse() {
                        response.headers_mut().insert(header::RETRY_AFTER, v);
                    }
                    return Err(response);
                }
                Err(_) if credential => {
                    return Err(unauthorized_response_with(
                        "invalid administrator credentials",
                        Some("invalid_token"),
                    ));
                }
                // A cookie whose session just lapsed: carry on as anonymous.
                Err(_) => {}
            }
        }
    }

    let auth_header = match auth_header {
        Some(h) => h,
        None => {
            // Write-protect mode: anonymous reads pass with no principal (the
            // authorization layers then have nothing to check).
            if auth_state.config.effective_mode() == helios_auth::AuthMode::WriteProtect
                && anonymous_read_allowed(&method, &path)
            {
                return Ok(request);
            }
            report_auth_failure(
                auth_state,
                peer,
                &path,
                &method,
                &AuthError::MissingToken,
                None,
            )
            .await;
            return Err(unauthorized_response("Missing Authorization header"));
        }
    };

    // Validate token
    match auth_state.provider.authenticate(&auth_header).await {
        Ok(mut principal) => {
            // Providers that predate upstream's `launch_context` (the fork's
            // SMART layer reads the claims directly) leave it unset; derive it
            // from the configured claim names so upstream's handler-level
            // patient-compartment checks see the same launch patient.
            if principal.launch_context.is_none() {
                principal.launch_context = helios_auth::LaunchContext::from_claims(
                    &principal.custom_claims,
                    &auth_state.config.patient_claim,
                    &auth_state.config.encounter_claim,
                    &auth_state.config.fhir_user_claim,
                );
            }
            if let Some(policy) = request.extensions().get::<EndpointScopePolicy>().cloned()
                && let Err(reason) = apply_scope_policy(&mut principal, &policy.0)
            {
                warn!(sub = %principal.subject(), path = %path, "Token refused by the endpoint's scope policy");
                if !auth_state
                    .audit_exclusion_filter
                    .is_excluded(&path, &method)
                {
                    let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                        .action(AuditAction::Execute)
                        .outcome("8")
                        .outcome_desc(format!("Forbidden: {reason}"))
                        .principal(&principal)
                        .build();
                    auth_state.audit_sink.record(event).await;
                }
                return Err(forbidden_response(&reason));
            }
            debug!(
                sub = %principal.subject(),
                iss = %principal.issuer(),
                "Authentication successful"
            );
            if !auth_state
                .audit_exclusion_filter
                .is_excluded(&path, &method)
            {
                let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                    .action(AuditAction::Execute)
                    .outcome("0")
                    .principal(&principal)
                    .build();
                auth_state.audit_sink.record(event).await;
            }
            request
                .extensions_mut()
                .insert(crate::audit::audit_agent(&principal));
            request.extensions_mut().insert(principal);
            Ok(request)
        }
        Err(err) => {
            report_auth_failure(auth_state, peer, &path, &method, &err, None).await;
            if let AuthError::JwksFetchError(_) = err {
                // The IdP's keys are unreachable: the token may be fine, so
                // do not tell the client to throw it away.
                return Err(service_unavailable_response(
                    "the identity provider's signing keys are unavailable; retry shortly",
                ));
            }
            Err(unauthorized_response_with(
                &err.to_string(),
                Some("invalid_token"),
            ))
        }
    }
}

/// Authorization middleware.
///
/// Checks the [`Principal`]'s SMART scopes against the requested FHIR operation
/// and resource type. Returns 403 Forbidden if the principal lacks sufficient scopes.
///
/// The grant's [`AccessScope`] is stored in the request extensions for the
/// handlers. When it is [`AccessScope::PatientCompartment`] — the operation is
/// granted only by a `patient/` scope — the request is confined to the launch
/// patient's compartment (#1618): the path must be one the handlers know how to
/// confine ([`patient_compartment_path_check`]), and the handlers then filter
/// searches and check instance payloads through
/// [`crate::patient_compartment::PatientCompartment`]. A token whose resource
/// scopes are all `patient/` scopes is also refused every endpoint this layer
/// does not classify, except the root batch endpoint whose handler authorizes
/// each entry itself.
///
/// If no [`Principal`] is present in extensions (exempt path or auth disabled),
/// the request passes through.
pub async fn authz_middleware(
    State(auth_state): State<Arc<AuthMiddlewareState>>,
    request: Request,
    next: Next,
) -> Response {
    authorize(&auth_state, request, next).await
}

/// The body of [`authz_middleware`] for a given state (see [`authenticate`]).
pub async fn authorize(auth_state: &AuthMiddlewareState, request: Request, next: Next) -> Response {
    match authorize_request(auth_state, request).await {
        Ok((request, shared_types)) => {
            run_authorized(auth_state, request, shared_types, next).await
        }
        Err(response) => response,
    }
}

/// [`authorize`] without running the rest of the stack: the admitted request
/// and the patient shared reference types to serve it with (see
/// [`run_authorized`]), or the refusal.
// The `Err` is the response that ends the request, returned at once.
#[allow(clippy::result_large_err)]
pub async fn authorize_request(
    auth_state: &AuthMiddlewareState,
    mut request: Request,
) -> Result<(Request, Option<Vec<String>>), Response> {
    // If no principal, pass through (exempt path or auth disabled)
    let principal = match request.extensions().get::<Principal>() {
        Some(p) => p.clone(),
        None => return Ok((request, None)),
    };

    // The shared reference types a `patient/`-confined request may read, for
    // every request of a token holding `patient/` scopes: the single-resource
    // handlers and the batch/transaction handler (which confines per entry)
    // read them from here, so they follow the endpoint's policy.
    let shared_types = principal
        .scopes
        .has_patient_scopes()
        .then(|| auth_state.config.patient_shared_read_types().to_vec());
    if let Some(types) = &shared_types {
        request
            .extensions_mut()
            .insert(crate::patient_compartment::PatientSharedTypes(
                types.clone(),
            ));
    }

    let path = request.uri().path().to_string();
    let method = request.method().clone();

    // System-level reads that span every type (`/_history`,
    // SQL-on-FHIR, natural-language search, `/$meta`) need a token that reads
    // every type; per-type classification below returns `None` for them.
    if let Some((what, permission)) = system_wide_read(&path, auth_state.tenant_url_routing)
        && !principal.scopes.grants_on_every_type(permission)
    {
        // System history is a search (#2980, upstream #3428); the others
        // read every type.
        let (letter, verb) = if permission == SmartPermissions::SEARCH {
            ("s", "lists")
        } else {
            ("r", "reads")
        };
        warn!(sub = %principal.subject(), path = %path, "System-wide read denied");
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("8")
            .outcome_desc(format!(
                "Forbidden: {what} needs a scope that reads every type"
            ))
            .agent(principal.subject(), None, true)
            .build();
        auth_state.audit_sink.record(event).await;
        return Err(forbidden_response(&format!(
            "{what} needs a system/*.{letter} or user/*.{letter} scope (it {verb} every resource type)"
        )));
    }

    // Determine the FHIR operation and resource type from the path. Under
    // URL-path tenant routing the tenant prefix has not been stripped yet (that
    // happens downstream, inside the FHIR router), so strip it here first.
    let routed = routed_path(&path, auth_state.tenant_url_routing);
    match extract_operation(&routed, method.as_str()) {
        Some((resource_type, operation)) => {
            match SmartScopePolicy::check(&principal, &resource_type, operation) {
                Ok(scope) => {
                    if let AccessScope::PatientCompartment { patient_id } = &scope
                        && let Err(reason) =
                            patient_compartment_path_check(&routed, method.as_str(), patient_id)
                    {
                        warn!(
                            sub = %principal.subject(),
                            resource_type = %resource_type,
                            operation = %operation,
                            "Authorization denied: not available under a patient/ scope"
                        );
                        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                            .action(AuditAction::Execute)
                            .outcome("8")
                            .outcome_desc(format!(
                                "Forbidden: {operation} on {resource_type} under a patient/ scope"
                            ))
                            .principal(&principal)
                            .resource(&resource_type, "")
                            .build();
                        auth_state.audit_sink.record(event).await;
                        return Err(forbidden_response(&reason));
                    }
                    debug!(
                        sub = %principal.subject(),
                        resource_type = %resource_type,
                        operation = %operation,
                        access = ?scope,
                        "Authorization granted"
                    );
                    let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                        .action(AuditAction::Execute)
                        .outcome("0")
                        .outcome_desc(format!("Granted: {operation} on {resource_type}"))
                        .principal(&principal)
                        .resource(&resource_type, "")
                        .build();
                    auth_state.audit_sink.record(event).await;
                    request.extensions_mut().insert(scope);
                    request.extensions_mut().insert(ScopeGranted {
                        resource_type,
                        operation,
                    });
                }
                Err(err) => {
                    warn!(
                        sub = %principal.subject(),
                        resource_type = %resource_type,
                        operation = %operation,
                        "Authorization denied"
                    );
                    let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                        .action(AuditAction::Execute)
                        .outcome("8")
                        .outcome_desc(format!("Forbidden: {operation} on {resource_type}"))
                        .principal(&principal)
                        .resource(&resource_type, "")
                        .build();
                    auth_state.audit_sink.record(event).await;
                    return Err(forbidden_response(&err.to_string()));
                }
            }
        }
        // An endpoint this layer does not classify (system history, system
        // `$export`, `$bulk-submit`, the console, …) is either unauthorized
        // here or authorizes itself in its handler. None of them can be
        // confined to a patient compartment, so a token that holds nothing
        // but `patient/` scopes is refused all of them — except the root
        // batch/transaction endpoint, whose handler judges every entry.
        None if principal.scopes.is_patient_only()
            && !patient_only_unclassified_path_allowed(&routed) =>
        {
            warn!(
                sub = %principal.subject(),
                path = %path,
                "Authorization denied: endpoint not available under a patient/ scope"
            );
            let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
                .action(AuditAction::Execute)
                .outcome("8")
                .outcome_desc(format!("Forbidden: {path} under a patient/ scope"))
                .principal(&principal)
                .build();
            auth_state.audit_sink.record(event).await;
            return Err(forbidden_response(PATIENT_SCOPE_ENDPOINT_REFUSED));
        }
        None => {}
    }

    Ok((request, shared_types))
}

/// The scope grant [`authorize_request`] recorded for a request, kept in its
/// extensions until [`run_authorized`] has the response.
#[derive(Debug, Clone)]
struct ScopeGranted {
    resource_type: String,
    operation: FhirOperation,
}

/// Runs `next` with the request [`authorize_request`] admitted, inside the
/// patient shared-types scope it returned.
///
/// A request granted there can still be refused by its handler, on a scope
/// check of its own (a conditional write without `search`, a payload or
/// target outside the launch patient's compartment). When the response to a
/// granted request is a `403`, a denial event (outcome `8`) is recorded after
/// the grant, with the handler's reason (upstream #3290), so the trail does
/// not end on "Granted".
pub(crate) async fn run_authorized(
    auth_state: &AuthMiddlewareState,
    mut request: Request,
    shared_types: Option<Vec<String>>,
    next: Next,
) -> Response {
    let granted = request
        .extensions_mut()
        .remove::<ScopeGranted>()
        .zip(request.extensions().get::<Principal>().cloned());
    let response = match shared_types {
        Some(types) => {
            crate::patient_compartment::with_request_shared_types(types, next.run(request)).await
        }
        None => next.run(request).await,
    };
    if let Some((granted, principal)) = granted
        && response.status() == StatusCode::FORBIDDEN
    {
        let outcome_desc = handler_denial_desc(
            granted.operation,
            &granted.resource_type,
            response
                .extensions()
                .get::<ForbiddenReason>()
                .map(|reason| reason.0.as_str()),
        );
        warn!(
            sub = %principal.subject(),
            resource_type = %granted.resource_type,
            operation = %granted.operation,
            "Authorization denied by the handler after the scope grant"
        );
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("8")
            .outcome_desc(outcome_desc)
            .principal(&principal)
            .resource(&granted.resource_type, "")
            .build();
        auth_state.audit_sink.record(event).await;
    }
    response
}

/// The most characters of a handler's refusal an audit event records. The
/// text can quote values the request supplied.
const HANDLER_DENIAL_REASON_MAX_CHARS: usize = 512;

/// The outcome description of the denial recorded when a handler answers
/// `403` to a request this layer granted: the operation and type the grant
/// named, then the handler's reason when the response carries one.
fn handler_denial_desc(
    operation: FhirOperation,
    resource_type: &str,
    reason: Option<&str>,
) -> String {
    match reason {
        Some(reason) => {
            let reason: String = reason
                .chars()
                .take(HANDLER_DENIAL_REASON_MAX_CHARS)
                .collect();
            format!("Forbidden: {operation} on {resource_type}: {reason}")
        }
        None => format!("Forbidden: {operation} on {resource_type}"),
    }
}

/// The refusal for an endpoint a `patient/` scope cannot reach.
const PATIENT_SCOPE_ENDPOINT_REFUSED: &str = "This endpoint is not available under a patient/ scope: it cannot be confined to the launch patient's compartment";

/// Whether an unclassified path may proceed for a token holding only
/// `patient/` scopes: the root batch/transaction endpoint only, whose handler
/// authorizes each entry itself.
fn patient_only_unclassified_path_allowed(routed_path: &str) -> bool {
    let segments: Vec<&str> = routed_path.split('/').filter(|s| !s.is_empty()).collect();
    // A `Patient/$export` job is confined to the launch patient when it is
    // started, and its handlers admit only the token that started it.
    segments.is_empty() || is_bulk_export_job_route(&segments)
}

/// `GET|DELETE /export-status/{job}` and `GET /export-file/{job}/{part}`: the
/// poll, cancel and download routes of a `$export` job.
fn is_bulk_export_job_route(segments: &[&str]) -> bool {
    matches!(segments, ["export-status", _] | ["export-file", _, _])
}

/// The asynchronous job routes: `$export`'s status and file routes,
/// `$sql-export`'s `/export/{job}/status|result|{file}`, and `$bulk-submit`'s
/// status and file routes. Their segments are not resource types, so the
/// middleware does not judge them as resource operations; each handler admits
/// the principal that started the job, or a wildcard reader (`$export`,
/// `$sql-export`) or a `system/bulk-submit` holder (`$bulk-submit`).
fn is_handler_authorized_job_route(segments: &[&str]) -> bool {
    is_bulk_export_job_route(segments)
        || matches!(
            segments,
            ["export", _, _] | ["bulk-submit-status", _] | ["bulk-submit-file", _, _]
        )
}

/// The request shapes a compartment-confined grant may proceed with — those
/// whose handlers confine themselves to the launch patient's compartment
/// (#1618). Anything else is refused with the reason returned.
///
/// Allowed:
/// - `GET|HEAD /{type}` and `POST /{type}/_search` (the search is filtered to
///   the compartment), `POST /{type}` (the payload is checked);
/// - `GET|HEAD|PUT|PATCH|DELETE /{type}/{id}` and `GET /{type}/{id}/_history`,
///   `GET /{type}/{id}/_history/{vid}` (the stored payload is checked);
/// - `GET /Patient/{launch}/{type}` and `/Patient/{launch}/*` compartment
///   searches, and `Patient/{launch}/$everything`, for the launch patient only;
/// - type-level `Patient/$everything` and `Patient/$export`, which narrow to the
///   launch patient themselves.
///
/// Refused: type and system history, conditional (type-level) update, patch
/// and delete, another patient's or another compartment's searches and
/// `$everything`, `Group/{id}/$export`, and every other `$`-operation.
fn patient_compartment_path_check(
    routed_path: &str,
    method: &str,
    patient_id: &str,
) -> Result<(), String> {
    let segments: Vec<&str> = routed_path.split('/').filter(|s| !s.is_empty()).collect();
    let refuse = |what: &str| {
        Err(format!(
            "{what} is not available under a patient/ scope: it cannot be confined to the launch patient's compartment"
        ))
    };
    let is_control = |s: &str| s.starts_with('_') || s.starts_with('$');
    match segments.as_slice() {
        ["_history"] => refuse("system-level history"),
        // Type-level: search and create confine themselves; conditional
        // update/patch/delete resolve their target by criteria the handler
        // cannot vouch for.
        [_type] => match method {
            "GET" | "HEAD" | "POST" => Ok(()),
            _ => refuse("a conditional update, patch or delete"),
        },
        [_type, "_search"] => Ok(()),
        [_type, "_history"] => refuse("type-level history"),
        // The routed methods only (fork): any other method on these paths is
        // an instance request on an id that spells the operation's name.
        ["Patient", "$everything"] | ["Patient", "$export"]
            if matches!(method, "GET" | "HEAD" | "POST") =>
        {
            Ok(())
        }
        [_type, op] if op.starts_with('$') => refuse(&format!("the {op} operation")),
        [_type, second] if is_control(second) => refuse(routed_path),
        // Instance level: the handler checks the stored payload.
        [_type, _id] => Ok(()),
        // Instance history is read through a per-version filter; the
        // trial-use history deletes would erase versions from before the
        // resource joined the compartment, which the same token may not read,
        // so a patient/ scope keeps the reads only.
        [_type, _id, "_history"] => match method {
            "GET" | "HEAD" => Ok(()),
            _ => refuse("deleting a resource's history"),
        },
        ["Patient", id, "$everything"]
            if *id == patient_id && matches!(method, "GET" | "HEAD" | "POST") =>
        {
            Ok(())
        }
        [_type, _id, op] if op.starts_with('$') => refuse(&format!("the {op} operation")),
        [_type, _id, third] if third.starts_with('_') => refuse(routed_path),
        // Compartment search: the launch patient's own compartment only.
        ["Patient", id, _target] if *id == patient_id => Ok(()),
        [_compartment, _id, _target] => refuse("a search in another compartment"),
        [_type, _id, "_history", _vid] => match method {
            "GET" | "HEAD" => Ok(()),
            _ => refuse("deleting a version of a resource"),
        },
        _ => refuse(routed_path),
    }
}

/// Authorization middleware for the console's **cross-tenant** admin endpoints
/// (`/console/metrics/tenants`, `/console/metrics/traffic`).
///
/// These surface data spanning every tenant — the full tenant roster and sizes,
/// server-wide traffic — so, unlike the per-tenant console endpoints, they must
/// not be reachable by ordinary user- or patient-context tokens. This layer
/// requires a **system-context, all-resource** scope carrying the permission
/// bit the request's method implies (see [`admin_tier_permission`]): `system/*.r`
/// to look, `system/*.c` to register a tenant, `system/*.d` to deregister or
/// purge one. Anything less is rejected `403`.
///
/// A token that carries a tenant claim is rejected `403` on every method,
/// whatever its scopes: the claim confines it to one tenant on the FHIR routes,
/// so it is not a cross-tenant administrator (#2673). Only a token without a
/// tenant claim reaches the scope check.
///
/// Consistent with [`authz_middleware`], if no [`Principal`] is present (auth
/// disabled server-wide, or an exempt path) the request passes through, so this
/// tier stays open in the same dev-mode configurations as every other route.
pub async fn admin_authz_middleware(
    State(auth_state): State<Arc<AuthMiddlewareState>>,
    request: Request,
    next: Next,
) -> Response {
    // If no principal, pass through (auth disabled). Matches authz_middleware.
    let principal = match request.extensions().get::<Principal>() {
        Some(p) => p.clone(),
        None => return next.run(request).await,
    };

    let path = request.uri().path().to_string();
    let method = request.method().clone();
    let (permission, letter) = admin_tier_permission(&method);

    // A token bound to a tenant by its claim is not a cross-tenant
    // administrator, whatever scopes it holds: the FHIR routes confine it to
    // its own tenant, and this tier lists, registers and purges every tenant.
    // The test is the tenant extractor's: only an empty claim counts as no
    // claim. A blank or unparseable one is refused on the FHIR routes, so it
    // is refused here too rather than read as a system token.
    if let Some(tenant) = principal.tenant_id().filter(|t| !t.is_empty()) {
        warn!(
            sub = %principal.subject(),
            tenant = %tenant,
            method = %method,
            path = %path,
            "Console admin authorization denied: token is bound to a tenant"
        );
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("8")
            .outcome_desc(format!(
                "Forbidden: console admin access to {method} {path} refused for a token bound to tenant {tenant}"
            ))
            .principal(&principal)
            .build();
        auth_state.audit_sink.record(event).await;
        return forbidden_response(
            "A token bound to a tenant cannot use the cross-tenant admin API; use a \
             system-level token that carries no tenant claim",
        );
    }

    if principal.scopes.has_system_scope(permission) {
        debug!(
            sub = %principal.subject(),
            method = %method,
            path = %path,
            "Console admin authorization granted"
        );
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("0")
            .outcome_desc(format!("Granted: console admin access to {method} {path}"))
            .principal(&principal)
            .build();
        auth_state.audit_sink.record(event).await;
        next.run(request).await
    } else {
        warn!(
            sub = %principal.subject(),
            method = %method,
            path = %path,
            "Console admin authorization denied: system-level scope with `{letter}` required"
        );
        let event = AuditEventBuilder::new(&auth_state.audit_source_observer)
            .action(AuditAction::Execute)
            .outcome("8")
            .outcome_desc(format!(
                "Forbidden: console admin access to {method} {path} requires a system-level scope with `{letter}`"
            ))
            .principal(&principal)
            .build();
        auth_state.audit_sink.record(event).await;
        forbidden_response(&format!(
            "This endpoint requires a system-level scope with the `{letter}` permission (system/*.{letter})"
        ))
    }
}

/// The `system/*` permission bit the admin tier demands for a method, with
/// its SMART letter for the refusal: `r` to look (GET, HEAD, OPTIONS), `c` to
/// register (POST), `u` to change (PUT, PATCH), `d` to deregister or purge
/// (DELETE). No admin route mounts any other method; one that appeared would
/// be held to the delete bit rather than admitted on a read.
fn admin_tier_permission(method: &axum::http::Method) -> (SmartPermissions, &'static str) {
    use axum::http::Method;
    match *method {
        Method::GET | Method::HEAD | Method::OPTIONS => (SmartPermissions::READ, "r"),
        Method::POST => (SmartPermissions::CREATE, "c"),
        Method::PUT | Method::PATCH => (SmartPermissions::UPDATE, "u"),
        _ => (SmartPermissions::DELETE, "d"),
    }
}

/// Classify the FHIR operation for authorization, accounting for URL-path
/// tenant routing.
///
/// When `tenant_url_routing` is set (routing mode `url_path`/`both`), the
/// request path still carries its `/{tenant}` prefix at this layer — the router
/// strips it further downstream. Left in place, that leading segment shifts
/// every other segment right, so `extract_operation` would authorize
/// `/{tenant}/Patient/123` as `Search` on type `123` and `/{tenant}/Patient` as
/// `Read`/`Create` on type `{tenant}` — the wrong resource type entirely.
///
/// We therefore re-classify against the tenant-stripped path, reusing the exact
/// same [`extract_tenant_from_path`] logic the router uses (so reserved paths
/// and real FHIR resource types are never mistaken for tenants). System/console
/// paths that [`extract_operation`] already declines on the raw path (returning
/// `None`) are honoured as-is and never stripped — notably `/console/metrics/*`,
/// which the router serves verbatim rather than as a tenant-prefixed route.
///
/// In `header_only` mode `tenant_url_routing` is `false` and the raw path is
/// used verbatim, leaving behaviour byte-for-byte unchanged.
#[cfg(test)]
fn extract_operation_for_routing(
    path: &str,
    method: &str,
    tenant_url_routing: bool,
) -> Option<(String, FhirOperation)> {
    extract_operation(&routed_path(path, tenant_url_routing), method)
}

/// The path the FHIR router will dispatch to: the request path with its
/// URL-path tenant prefix stripped, when that routing mode is on.
///
/// Strip a URL-path tenant prefix BEFORE classifying, mirroring the router.
/// Classifying the raw path first would wrongly `None`-out (and thus skip the
/// scope check for) a path whose tenant segment happens to look system-like to
/// `extract_operation` — e.g. `/_x/Patient/123`, where `_x` is a valid,
/// non-reserved tenant the router strips, yet `extract_operation` sees the
/// leading `_` and returns `None`. `extract_tenant_from_path` returns `None`
/// for reserved first segments (real FHIR resource types, `metadata`,
/// `_history`, `console`, …), so those fall through to the raw classification
/// and behave exactly as before.
fn routed_path(path: &str, tenant_url_routing: bool) -> String {
    if tenant_url_routing
        && let Some((_tenant, remaining)) =
            extract_tenant_from_path(path, &FhirVersion::default_enabled())
    {
        return remaining;
    }
    path.to_string()
}

/// The system-level endpoints that read across every resource type, by the
/// (tenant-stripped) path, with the permission they need on every type:
/// search for system history (SMART App Launch 2.2, #2980, upstream #3428),
/// read for the others. `None` for anything else.
fn system_wide_read(
    path: &str,
    tenant_url_routing: bool,
) -> Option<(&'static str, SmartPermissions)> {
    let stripped;
    let path = if tenant_url_routing {
        match extract_tenant_from_path(path, &FhirVersion::default_enabled()) {
            Some((_tenant, remaining)) => {
                stripped = remaining;
                stripped.as_str()
            }
            None => path,
        }
    } else {
        path
    };
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    match segments.as_slice() {
        ["_history", ..] => Some(("system history", SmartPermissions::SEARCH)),
        ["$sql-run"] | ["$sql-export"] => {
            Some(("SQL-on-FHIR across the server", SmartPermissions::READ))
        }
        ["$nl-search"] => Some(("natural-language search", SmartPermissions::READ)),
        ["$meta"] => Some(("system-level $meta", SmartPermissions::READ)),
        _ => None,
    }
}

/// Operations that are read-shaped regardless of HTTP method: both
/// `GET /{type}/$op` and `POST /{type}/{id}/$op` (and their instance-level
/// equivalents) return data and must be authorized as `FhirOperation::Read`,
/// never as the method-based fallthrough (`POST` → `Create`) would produce.
///
/// This MUST stay a narrow, explicit allowlist — add an operation only after
/// confirming it is read-only and needs no scope of its own. A destructive or
/// write-shaped `$`-operation (e.g. `$bulk-submit`, a genuine write) belongs
/// with the handler-authorized route shapes in `extract_operation` instead,
/// with its own handler-level check.
///
/// `$export` (Bulk Data) is read-shaped: type-level `/{type}/$export` and
/// Group-instance `/Group/{id}/$export` return the exported data and are
/// authorized as a Read of the first-segment type, exactly as their `GET`
/// forms already are, so kicking one off with `POST` needs the same read scope,
/// not a write one (#1123). System-level `/$export` is `$`-first and so is
/// already method-agnostic (handled by the system-path guard below).
///
/// `$validate` persists nothing and returns only an OperationOutcome, so a
/// token that may read the type may validate an instance of it (fork).
const READ_SHAPED_OPERATIONS: &[&str] = &["$everything", "$export", "$validate", "$meta"];

/// Operations that write the resource they are invoked on: `POST
/// /{type}/{id}/$meta-add` and `$meta-delete` change its `meta` and store a new
/// version, so they are authorized as `FhirOperation::Update` of the
/// first-segment type, exactly as a `PUT` of that resource is — not as the
/// `POST` → `Create` fallthrough would classify them.
const UPDATE_SHAPED_OPERATIONS: &[&str] = &["$meta-add", "$meta-delete"];

/// The `$`-operation a type- or instance-level request names in an operation
/// route's shape and method, if any: the last segment of `/{type}/$op`,
/// `/{type}/{id}/$op` or `/{type}/{id}/_history/{vid}/$op`, for `GET`, `HEAD`
/// or `POST` (the only methods those operations are routed for).
fn shaped_operation<'a>(segments: &[&'a str], method: &str) -> Option<&'a str> {
    if !matches!(method, "GET" | "HEAD" | "POST") {
        return None;
    }
    let op = match segments {
        [_, op] | [_, _, op] | [_, _, "_history", _, op] => *op,
        _ => return None,
    };
    op.starts_with('$').then_some(op)
}

/// Extract the FHIR resource type and operation from a request path and method.
///
/// Returns `None` for system-level operations (batch, `$`-operations) where
/// per-resource-type authorization doesn't apply. Type and system history are
/// a `Search` (system history on the all-resource type `*`); instance history
/// and vread are a `Read`.
fn extract_operation(path: &str, method: &str) -> Option<(String, FhirOperation)> {
    // Split path segments, filtering empty
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if segments.is_empty() {
        // POST / (batch/transaction) — authorization deferred to batch handler
        return None;
    }

    let first = segments[0];

    // The management console (`/console/metrics/*`) is not a FHIR resource
    // operation — mapping it onto a FHIR resource type here would authorize it
    // against a bogus type (e.g. Search on "tenants"), which is meaningless and,
    // worse, admits any wildcard-search token. Its cross-tenant admin routes are
    // gated separately by `admin_authz_middleware`. Scoped narrowly to the
    // `console/metrics` namespace so it cannot shadow a tenant named "console"
    // under URL-path tenant routing (where authz sees the un-stripped path).
    if first == "console" && segments.get(1) == Some(&"metrics") {
        return None;
    }

    // System history spans every resource type, so it is a Search on the
    // all-resource type `*` (SMART App Launch 2.2 puts system and type history
    // under `s`, #2980, upstream #3428): only a wildcard-type scope
    // (`user/*.s`, `system/*.s`) grants it, and a `patient/` wildcard is
    // refused by `patient_compartment_path_check` because the handler cannot
    // confine it.
    if first == "_history" && segments.len() == 1 {
        return Some(("*".to_string(), FhirOperation::Search));
    }

    // Other system-level paths. The ones that read or change data authorize
    // themselves in their handlers: `$export` and `$bulk-submit` check their
    // own scopes, `$reindex` the `system/reindex` operation scope, and
    // `$sql-run` / `$sql-export` require a Search grant on every resource
    // type the resolved subject reads (`handlers::sof::authz`).
    if first.starts_with('_') || first.starts_with('$') || first == "metadata" || first == "health"
    {
        return None;
    }

    if is_handler_authorized_job_route(&segments) {
        return None;
    }

    // The first segment is the resource type (or tenant — handled by prefix stripping)
    let resource_type = first.to_string();

    // Type- and instance-scoped `$purge` / `$reindex` carry their own scope
    // semantics that do not map onto the HTTP method (`check_purge_scope` /
    // `check_reindex_scope` in `handlers::purge` / `handlers::reindex`), and
    // adding a shape below **removes** the middleware's authorization check
    // for it. POST /Patient/$purge is a
    // destructive delete, not a Create, and gating it as a Create would both
    // over-restrict a least-privilege token and label the audit trail
    // "Granted: Create on Patient" for what is really a purge. Their handlers
    // enforce the `system/purge` / `system/reindex` operation scopes themselves,
    // so authorization is deferred to them — the same "defer to handler" pattern
    // batch and $export already use.
    //
    // This MUST stay an explicit allowlist. Returning None for *any* $-suffixed
    // path would silently remove the only authorization check from the
    // type- and instance-level operations that run no handler-level scope
    // check of their own (the subscription operations among them).
    //
    // The match is on the route shape, not on the segment text: only
    // `/{type}/$purge`, `/{type}/$reindex` and `/{type}/{id}/$purge` are
    // routed to those handlers (the system-level forms are `$`-first and
    // declined below). A path that carries one of these names where a
    // resource id or version id goes (`/{type}/$reindex-status`,
    // `/{type}/{id}/_history/$purge`) is dispatched to the ordinary instance
    // handlers, which check nothing, so it is classified like any other id.
    let handler_authorized = match segments.as_slice() {
        [_, op] => matches!(*op, "$purge" | "$reindex"),
        [_, _, op] => *op == "$purge",
        _ => false,
    };
    if handler_authorized {
        return None;
    }

    // Read-shaped operations (e.g. `$everything`) are authorized as Read
    // against the resource type in the first path segment, for any HTTP
    // method — checked before the method-based fallthrough below so a POST
    // is not misclassified as Create. Covers both `/{type}/$op` and
    // `/{type}/{id}/$op`.
    //
    // As with the handler-authorized shapes above, the match is on the route
    // shape and method, not on the segment text: these operations are routed
    // only for `GET`/`HEAD`/`POST` on `/{type}/$op`, `/{type}/{id}/$op` and
    // `/{type}/{id}/_history/{vid}/$meta`. Anything else that ends in one of
    // these names (`PUT /Observation/$export`, `DELETE /Observation/$everything`
    // — no `$export`/`$everything` route exists for those types — or
    // `DELETE /{type}/{id}/_history/$everything`) is dispatched to the
    // ordinary instance handlers, and classifying it as a Read would let a
    // read-only token create, replace or delete a resource under that id
    // (fork; the same fail-open #2696 closed for `$purge`/`$reindex`).
    if let Some(op) = shaped_operation(&segments, method) {
        if READ_SHAPED_OPERATIONS.contains(&op) {
            return Some((resource_type, FhirOperation::Read));
        }
        if UPDATE_SHAPED_OPERATIONS.contains(&op) {
            return Some((resource_type, FhirOperation::Update));
        }
    }

    // Detect compartment search: GET /{compartment_type}/{id}/{target_type}
    // The third segment is the actual resource type being accessed, so the
    // authorization check must be against the target type, not the compartment.
    if segments.len() == 3
        && matches!(method, "GET" | "HEAD")
        && !segments[2].starts_with('_')
        && !segments[2].starts_with('$')
    {
        let target_type = segments[2].to_string();
        return Some((target_type, FhirOperation::Search));
    }

    // Determine operation from method and path structure
    let operation = match method {
        "GET" | "HEAD" => {
            if segments.len() == 1 {
                // GET /Patient → search
                FhirOperation::Search
            } else if segments.len() == 2 && segments[1] == "_history" {
                // GET /Patient/_history → type history, a search (#2980,
                // upstream #3428)
                FhirOperation::Search
            } else {
                // GET /Patient/123, /Patient/123/_history[/vid] → read
                FhirOperation::Read
            }
        }
        "POST" => {
            if segments.len() >= 2 && segments.get(1) == Some(&"_search") {
                FhirOperation::Search
            } else {
                // POST /Patient → create
                FhirOperation::Create
            }
        }
        "PUT" => FhirOperation::Update,
        "PATCH" => FhirOperation::Update,
        "DELETE" => FhirOperation::Delete,
        _ => return None,
    };

    Some((resource_type, operation))
}

pub(crate) fn unauthorized_response(message: &str) -> Response {
    unauthorized_response_with(message, None)
}

/// Quotes a value for an RFC 6750 `WWW-Authenticate` auth-param.
fn challenge_param(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_ascii() && !c.is_ascii_control() && *c != '"' && *c != '\\')
        .collect()
}

/// `401` with an RFC 6750 challenge: `Bearer realm="hfs"` for a missing
/// credential, plus `error="invalid_token"` and a description for a rejected one.
pub(crate) fn unauthorized_response_with(message: &str, error: Option<&str>) -> Response {
    let body = serde_json::json!({
        "resourceType": "OperationOutcome",
        "issue": [{
            "severity": "error",
            "code": "login",
            "details": { "text": message }
        }]
    });
    let challenge = match error {
        Some(error) => format!(
            "Bearer realm=\"hfs\", error=\"{error}\", error_description=\"{}\"",
            challenge_param(message)
        ),
        None => "Bearer realm=\"hfs\"".to_string(),
    };
    let challenge = axum::http::HeaderValue::from_str(&challenge)
        .unwrap_or_else(|_| axum::http::HeaderValue::from_static("Bearer realm=\"hfs\""));

    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, challenge)],
        Json(body),
    )
        .into_response()
}

pub(crate) fn service_unavailable_response(message: &str) -> Response {
    let body = serde_json::json!({
        "resourceType": "OperationOutcome",
        "issue": [{
            "severity": "error",
            "code": "transient",
            "details": { "text": message }
        }]
    });
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(
            header::RETRY_AFTER,
            axum::http::HeaderValue::from_static("5"),
        )],
        Json(body),
    )
        .into_response()
}

pub(crate) fn forbidden_response(message: &str) -> Response {
    let body = serde_json::json!({
        "resourceType": "OperationOutcome",
        "issue": [{
            "severity": "error",
            "code": "forbidden",
            "details": { "text": message }
        }]
    });
    let challenge = format!(
        "Bearer realm=\"hfs\", error=\"insufficient_scope\", error_description=\"{}\"",
        challenge_param(message)
    );
    match axum::http::HeaderValue::from_str(&challenge) {
        Ok(challenge) => (
            StatusCode::FORBIDDEN,
            [(header::WWW_AUTHENTICATE, challenge)],
            Json(body),
        )
            .into_response(),
        Err(_) => (StatusCode::FORBIDDEN, Json(body)).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handler_denial_desc_names_the_grant_and_caps_the_reason() {
        assert_eq!(
            handler_denial_desc(FhirOperation::Read, "Patient", None),
            "Forbidden: read on Patient"
        );
        assert_eq!(
            handler_denial_desc(FhirOperation::Create, "Patient", Some("needs search")),
            "Forbidden: create on Patient: needs search"
        );
        let long = "é".repeat(HANDLER_DENIAL_REASON_MAX_CHARS + 100);
        let desc = handler_denial_desc(FhirOperation::Update, "Observation", Some(&long));
        let reason = desc
            .strip_prefix("Forbidden: update on Observation: ")
            .unwrap();
        assert_eq!(reason.chars().count(), HANDLER_DENIAL_REASON_MAX_CHARS);
    }

    fn with_scopes(scopes: &str) -> Principal {
        Principal {
            subject: "s".into(),
            issuer: "https://idp".into(),
            scopes: helios_auth::ScopeSet::parse(scopes),
            ..Default::default()
        }
    }

    #[test]
    fn scope_policy_filters_contexts_and_v1() {
        use helios_endpoints::model::ScopePolicy;
        let all = ScopePolicy::default();
        let mut p = with_scopes("openid patient/*.rs user/Observation.read");
        assert!(apply_scope_policy(&mut p, &all).is_ok());
        assert_eq!(
            p.scopes.raw().len(),
            3,
            "the default policy keeps everything"
        );

        let no_patient = ScopePolicy {
            allow_patient: false,
            ..ScopePolicy::default()
        };
        let mut p = with_scopes("openid launch/patient patient/*.rs user/Observation.rs");
        assert!(apply_scope_policy(&mut p, &no_patient).is_ok());
        assert_eq!(
            p.scopes.raw(),
            ["openid", "launch/patient", "user/Observation.rs"]
        );
        assert!(!p.scopes.has_patient_scopes());

        let mut p = with_scopes("openid patient/*.rs patient/Observation.read");
        let err = apply_scope_policy(&mut p, &no_patient).unwrap_err();
        assert!(err.contains("patient/ scopes are not accepted"), "{err}");

        let v2_only = ScopePolicy {
            accept_v1: false,
            allow_system: false,
            ..ScopePolicy::default()
        };
        let mut p = with_scopes("system/*.cruds user/*.read user/Patient.rs?gender=female");
        assert!(apply_scope_policy(&mut p, &v2_only).is_ok());
        assert_eq!(p.scopes.raw(), ["user/Patient.rs?gender=female"]);
        let mut p = with_scopes("system/*.read system/purge");
        let err = apply_scope_policy(&mut p, &v2_only).unwrap_err();
        assert!(err.contains("system/") && err.contains("SMART v1"), "{err}");
        // Only non-qualified scopes: nothing to refuse.
        let mut p = with_scopes("openid profile");
        assert!(apply_scope_policy(&mut p, &v2_only).is_ok());
        assert!(is_v1_scope("patient/*.*") && is_v1_scope("user/Observation.write"));
        assert!(!is_v1_scope("user/Observation.rs?code=a.read"));
    }

    #[test]
    fn admin_token_scope_requires_an_unconstrained_system_scope() {
        let rule = AdminTokenScope("system/*.cruds".into());
        assert!(rule.satisfied_by(&with_scopes("system/*.cruds")));
        assert!(rule.satisfied_by(&with_scopes("openid system/*.*")));
        assert!(!rule.satisfied_by(&with_scopes("system/*.rs")));
        assert!(!rule.satisfied_by(&with_scopes("user/*.cruds")));
        assert!(!rule.satisfied_by(&with_scopes("system/Patient.cruds")));
        assert!(!rule.satisfied_by(&with_scopes("system/*.cruds?_tag=x")));
        assert!(rule.satisfied_by(&admin_principal("admin")));
        let typed = AdminTokenScope("system/Endpoint.rs system/purge".into());
        assert!(typed.satisfied_by(&with_scopes("system/*.rs system/purge")));
        assert!(typed.satisfied_by(&with_scopes("system/Endpoint.cruds system/purge")));
        assert!(!typed.satisfied_by(&with_scopes("system/*.rs")));
        // A relaxed read-only admin scope admits a look, never a change.
        let relaxed = AdminTokenScope("system/*.rs".into());
        let reader = with_scopes("system/*.rs");
        assert!(relaxed.satisfied_for_method(&reader, &axum::http::Method::GET));
        for m in [
            axum::http::Method::POST,
            axum::http::Method::PUT,
            axum::http::Method::PATCH,
            axum::http::Method::DELETE,
        ] {
            assert!(!relaxed.satisfied_for_method(&reader, &m), "{m}");
            assert!(relaxed.satisfied_for_method(&with_scopes("system/*.cruds"), &m));
        }
        // The default scope refuses a read-only token on every method.
        let default = AdminTokenScope("system/*.cruds".into());
        assert!(!default.satisfied_for_method(&reader, &axum::http::Method::GET));
        let console = console_principal(
            &helios_endpoints::ConsolePrincipal {
                subject: "local:ann".into(),
                display_name: "Ann".into(),
                role: helios_endpoints::SystemRole::SystemAdmin,
                endpoint_roles: Default::default(),
                via: helios_endpoints::console::ConsoleVia::Local,
            },
            helios_endpoints::ConsoleRole::Admin
                .data_scopes(helios_endpoints::ConsoleAccess::RoleBased)
                .unwrap(),
        );
        assert_eq!(console.issuer, helios_endpoints::CONSOLE_ISSUER);
        assert!(rule.satisfied_by(&console));
        assert!(
            console
                .scopes
                .grants_operation("purge", helios_auth::SmartPermissions::DELETE)
        );
    }

    /// The job routes are not resource operations: their handlers authorize
    /// the caller (#2660). A path of the same length under a real type still is.
    #[test]
    fn job_routes_are_left_to_their_handlers() {
        for (path, method) in [
            ("/export-status/job-1", "GET"),
            ("/export-status/job-1", "DELETE"),
            ("/export-file/job-1/Patient-0.ndjson", "GET"),
            ("/export/job-1/status", "GET"),
            ("/export/job-1/status", "DELETE"),
            ("/export/job-1/result", "GET"),
            ("/export/job-1/shard-0.ndjson", "GET"),
            ("/bulk-submit-status/token", "GET"),
            ("/bulk-submit-status/token", "DELETE"),
            ("/bulk-submit-file/token/part-0", "GET"),
        ] {
            assert_eq!(extract_operation(path, method), None, "{method} {path}");
        }
        assert_eq!(
            extract_operation("/Patient/p1/Observation", "GET"),
            Some(("Observation".to_string(), FhirOperation::Search))
        );
        assert!(extract_operation("/export-status/job-1/extra", "GET").is_some());
    }

    /// A patient-only token may reach the `$export` job routes, whose job it
    /// can only have started as `Patient/$export`, and no other job route.
    #[test]
    fn a_patient_only_token_may_reach_only_the_export_job_routes() {
        assert!(patient_only_unclassified_path_allowed("/"));
        assert!(patient_only_unclassified_path_allowed(
            "/export-status/job-1"
        ));
        assert!(patient_only_unclassified_path_allowed(
            "/export-file/job-1/Observation-0.ndjson"
        ));
        assert!(!patient_only_unclassified_path_allowed(
            "/export/job-1/status"
        ));
        assert!(!patient_only_unclassified_path_allowed(
            "/bulk-submit-status/token"
        ));
        assert!(!patient_only_unclassified_path_allowed("/_history"));
    }

    #[test]
    fn test_exempt_paths() {
        assert!(is_exempt_path("/metadata"));
        assert!(is_exempt_path("/health"));
        assert!(is_exempt_path("/_liveness"));
        assert!(is_exempt_path("/_readiness"));
        assert!(is_exempt_path("/.well-known/smart-configuration"));
        assert!(is_exempt_path("/.well-known/bulk-submit-jwks.json"));
        assert!(is_exempt_path("/$versions"));

        assert!(!is_exempt_path("/Patient"));
        assert!(!is_exempt_path("/Patient/123"));
        assert!(!is_exempt_path("/"));

        // Path traversal attempts must NOT be exempt
        assert!(!is_exempt_path("/Patient/metadata"));
        assert!(!is_exempt_path("/Observation/health"));
        assert!(!is_exempt_path("/Device/_liveness"));
        assert!(!is_exempt_path("/Patient/_readiness"));
        assert!(!is_exempt_path("/Patient/.well-known/smart-configuration"));
        assert!(!is_exempt_path(
            "/Patient/.well-known/bulk-submit-jwks.json"
        ));
        assert!(!is_exempt_path("/tenant/metadata"));
        assert!(!is_exempt_path("/tenant/$versions"));
    }

    fn allowed(path: &str, method: &str) -> bool {
        patient_compartment_path_check(path, method, "p1").is_ok()
    }

    #[test]
    fn patient_compartment_path_check_allows_what_handlers_confine() {
        for (path, method) in [
            ("/Observation", "GET"),
            ("/Observation", "HEAD"),
            ("/Observation", "POST"),
            ("/Observation/_search", "POST"),
            ("/Observation/o1", "GET"),
            ("/Observation/o1", "HEAD"),
            ("/Observation/o1", "PUT"),
            ("/Observation/o1", "PATCH"),
            ("/Observation/o1", "DELETE"),
            ("/Observation/o1/_history", "GET"),
            ("/Observation/o1/_history/3", "GET"),
            ("/Patient/p1/Observation", "GET"),
            ("/Patient/p1/*", "GET"),
            ("/Patient/p1/$everything", "GET"),
            ("/Patient/p1/$everything", "POST"),
            ("/Patient/$everything", "GET"),
            ("/Patient/$export", "GET"),
            ("/Patient/$export", "POST"),
        ] {
            assert!(allowed(path, method), "{method} {path}");
        }
    }

    #[test]
    fn patient_compartment_path_check_refuses_what_cannot_be_confined() {
        for (path, method) in [
            // Type-level conditional writes.
            ("/Observation", "PUT"),
            ("/Observation", "PATCH"),
            ("/Observation", "DELETE"),
            // Type history.
            ("/Observation/_history", "GET"),
            ("/Patient/_history", "GET"),
            // History deletes: versions the token may not read.
            ("/Observation/o1/_history", "DELETE"),
            ("/Observation/o1/_history/3", "DELETE"),
            // Operations other than the two that narrow themselves.
            ("/Observation/$validate", "POST"),
            ("/ValueSet/$expand", "GET"),
            ("/Observation/$export", "GET"),
            ("/Group/$export", "GET"),
            ("/Observation/o1/$validate", "POST"),
            ("/Group/g1/$export", "GET"),
            // Another patient, another compartment.
            ("/Patient/p2/Observation", "GET"),
            ("/Patient/p2/*", "GET"),
            ("/Patient/p2/$everything", "GET"),
            ("/Encounter/e1/Observation", "GET"),
            ("/Encounter/p1/Observation", "GET"),
            // Unknown shapes.
            ("/Observation/o1/_tags", "GET"),
            ("/Observation/o1/_history/3/x", "GET"),
            ("/Observation/o1/sub/4/5", "GET"),
            // Fork: the two self-narrowing operations by method too; any
            // other method there is a write to an id spelled like them.
            ("/Patient/$export", "PUT"),
            ("/Patient/$everything", "DELETE"),
            ("/Patient/p1/$everything", "PUT"),
        ] {
            let outcome = patient_compartment_path_check(path, method, "p1");
            assert!(outcome.is_err(), "{method} {path}");
            assert!(
                outcome.unwrap_err().contains("patient/ scope"),
                "{method} {path}"
            );
        }
    }

    #[test]
    fn patient_only_unclassified_paths_allow_the_batch_root_only() {
        assert!(patient_only_unclassified_path_allowed("/"));
        assert!(patient_only_unclassified_path_allowed(""));
        for path in [
            "/_history",
            "/$export",
            "/$bulk-submit",
            "/_user/settings",
            "/console/metrics/resource-counts",
            "/_search",
        ] {
            assert!(!patient_only_unclassified_path_allowed(path), "{path}");
        }
    }

    #[test]
    fn anonymous_reads_in_write_protect_mode() {
        assert!(anonymous_read_allowed("GET", "/Patient"));
        assert!(anonymous_read_allowed("GET", "/Patient/1/_history"));
        assert!(anonymous_read_allowed("POST", "/Patient/_search"));
        assert!(anonymous_read_allowed("POST", "/Patient/$validate"));
        assert!(anonymous_read_allowed("POST", "/Patient/1/$everything"));
        assert!(!anonymous_read_allowed("POST", "/Patient"));
        assert!(!anonymous_read_allowed("PUT", "/Patient/1"));
        assert!(!anonymous_read_allowed("DELETE", "/Patient/1"));
        assert!(!anonymous_read_allowed("PATCH", "/Patient/1"));
        assert!(!anonymous_read_allowed("POST", "/"));
        assert!(!anonymous_read_allowed("GET", "/$export"));
        assert!(!anonymous_read_allowed("GET", "/Patient/$export"));
        assert!(!anonymous_read_allowed("GET", "/export-status/1"));
        assert!(!anonymous_read_allowed("GET", "/_user/settings"));
        assert!(!anonymous_read_allowed("POST", "/ViewDefinition/$sql-run"));
        // Fork: by routed shape, not by the last segment alone.
        assert!(anonymous_read_allowed("POST", "/Patient/1/$validate"));
        assert!(anonymous_read_allowed("POST", "/Patient/$everything"));
        assert!(!anonymous_read_allowed("POST", "/Patient/1/_search"));
        assert!(!anonymous_read_allowed(
            "POST",
            "/Patient/1/_history/$everything"
        ));
        assert!(!anonymous_read_allowed(
            "POST",
            "/Patient/1/_history/2/$validate"
        ));
    }

    #[test]
    fn jwt_bearers_are_told_apart_from_passwords() {
        assert!(is_jwt_bearer("Bearer eyJhbGciOi.eyJzdWIi.sig"));
        assert!(!is_jwt_bearer("Bearer aaa.bbb.ccc"));
        assert!(!is_jwt_bearer("Bearer correct horse battery"));
        assert!(!is_jwt_bearer("Bearer secret"));
        assert!(!is_jwt_bearer("Basic YWRtaW46eA=="));
    }

    #[test]
    fn system_wide_reads_are_recognised() {
        assert_eq!(
            system_wide_read("/_history", false).map(|(_, p)| p),
            Some(SmartPermissions::SEARCH),
            "system history is a search on every type (#3428)"
        );
        assert_eq!(
            system_wide_read("/$sql-run", false).map(|(_, p)| p),
            Some(SmartPermissions::READ)
        );
        // `$export` narrows to the types the token reads in its handler
        // (upstream #2695, adopted 2026-12-03), so it is not refused here.
        assert!(system_wide_read("/$export", false).is_none());
        assert!(system_wide_read("/$sql-run", false).is_some());
        assert!(system_wide_read("/acme/_history", true).is_some());
        assert!(system_wide_read("/Patient/_history", false).is_none());
        assert!(system_wide_read("/Patient/$export", false).is_none());
        assert!(system_wide_read("/metadata", false).is_none());
    }

    #[test]
    fn validate_is_read_shaped() {
        let (rt, op) = extract_operation("/Patient/$validate", "POST").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    #[test]
    fn test_extract_operation_search() {
        let (rt, op) = extract_operation("/Patient", "GET").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_read() {
        let (rt, op) = extract_operation("/Patient/123", "GET").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    #[test]
    fn test_extract_operation_create() {
        let (rt, op) = extract_operation("/Patient", "POST").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Create);
    }

    #[test]
    fn test_extract_operation_update() {
        let (rt, op) = extract_operation("/Patient/123", "PUT").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Update);
    }

    #[test]
    fn test_extract_operation_delete() {
        let (rt, op) = extract_operation("/Patient/123", "DELETE").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Delete);
    }

    #[test]
    fn test_extract_operation_search_post() {
        let (rt, op) = extract_operation("/Patient/_search", "POST").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_batch() {
        assert!(extract_operation("/", "POST").is_none());
    }

    #[test]
    fn test_extract_operation_system_history() {
        assert_eq!(
            extract_operation("/_history", "GET"),
            Some(("*".to_string(), FhirOperation::Search)),
            "system history spans every type, so only an all-resource search grant may reach it"
        );
        assert_eq!(
            extract_operation_for_routing("/acme/_history", "GET", true),
            Some(("*".to_string(), FhirOperation::Search))
        );
    }

    #[test]
    fn test_patient_wildcard_cannot_reach_system_history() {
        assert!(patient_compartment_path_check("/_history", "GET", "p1").is_err());
    }

    #[test]
    fn test_admin_tier_permission_follows_the_method() {
        use axum::http::Method;
        assert_eq!(
            admin_tier_permission(&Method::GET).0,
            SmartPermissions::READ
        );
        assert_eq!(
            admin_tier_permission(&Method::HEAD).0,
            SmartPermissions::READ
        );
        assert_eq!(
            admin_tier_permission(&Method::POST).0,
            SmartPermissions::CREATE
        );
        assert_eq!(
            admin_tier_permission(&Method::PUT).0,
            SmartPermissions::UPDATE
        );
        assert_eq!(
            admin_tier_permission(&Method::PATCH).0,
            SmartPermissions::UPDATE
        );
        assert_eq!(
            admin_tier_permission(&Method::DELETE).0,
            SmartPermissions::DELETE
        );
        assert_eq!(
            admin_tier_permission(&Method::TRACE).0,
            SmartPermissions::DELETE
        );
        assert_eq!(admin_tier_permission(&Method::POST).1, "c");
        assert_eq!(admin_tier_permission(&Method::DELETE).1, "d");
    }

    #[test]
    fn test_extract_operation_console_is_not_a_fhir_op() {
        // Console endpoints must not be mapped onto FHIR resource operations —
        // otherwise `/console/metrics/tenants` would be authorized as a Search on
        // resource type "tenants", admitting any wildcard-search token. They are
        // gated separately by `admin_authz_middleware`.
        assert!(extract_operation("/console/metrics/tenants", "GET").is_none());
        assert!(extract_operation("/console/metrics/traffic", "GET").is_none());
        assert!(extract_operation("/console/metrics/resource-counts", "GET").is_none());
        assert!(extract_operation("/console/metrics/uptime", "GET").is_none());
    }

    #[test]
    fn test_extract_operation_metadata() {
        assert!(extract_operation("/metadata", "GET").is_none());
    }

    #[test]
    fn test_extract_operation_everything_type_level() {
        for method in ["GET", "POST"] {
            let (rt, op) = extract_operation("/Patient/$everything", method).unwrap();
            assert_eq!(rt, "Patient", "method={method}");
            assert_eq!(op, FhirOperation::Read, "method={method}");
        }
    }

    #[test]
    fn test_extract_operation_everything_instance_level() {
        for method in ["GET", "POST"] {
            let (rt, op) = extract_operation("/Patient/123/$everything", method).unwrap();
            assert_eq!(rt, "Patient", "method={method}");
            assert_eq!(op, FhirOperation::Read, "method={method}");
        }
    }

    #[test]
    fn meta_is_read_and_meta_add_delete_are_updates() {
        for path in ["/Task/t1/$meta", "/Task/t1/_history/2/$meta", "/Task/$meta"] {
            for method in ["GET", "POST"] {
                assert_eq!(
                    extract_operation(path, method),
                    Some(("Task".to_string(), FhirOperation::Read)),
                    "{method} {path}"
                );
            }
        }
        // Writes of the named resource: an update scope, never a create one.
        for path in ["/Task/t1/$meta-add", "/Task/t1/$meta-delete"] {
            assert_eq!(
                extract_operation(path, "POST"),
                Some(("Task".to_string(), FhirOperation::Update)),
                "{path}"
            );
        }
    }

    #[test]
    fn test_extract_operation_export_is_read_for_get_and_post() {
        // $export is read-shaped: GET and POST must both authorize as a Read of
        // the first-segment type, at type and Group-instance level (#1123).
        for method in ["GET", "POST"] {
            let (rt, op) = extract_operation("/Patient/$export", method).unwrap();
            assert_eq!(rt, "Patient", "type-level method={method}");
            assert_eq!(op, FhirOperation::Read, "type-level method={method}");

            let (rt, op) = extract_operation("/Group/g1/$export", method).unwrap();
            assert_eq!(rt, "Group", "group-instance method={method}");
            assert_eq!(op, FhirOperation::Read, "group-instance method={method}");
        }
    }

    #[test]
    fn test_extract_operation_system_export_is_deferred_for_both_methods() {
        // System-level `/$export` is `$`-first, so it returns None (no per-type
        // check) for GET and POST alike — already method-agnostic.
        for method in ["GET", "POST"] {
            assert!(
                extract_operation("/$export", method).is_none(),
                "method={method}"
            );
        }
    }

    #[test]
    fn test_extract_operation_compartment_search() {
        // GET /Patient/123/Observation → authz must check Observation (target), not Patient
        let (rt, op) = extract_operation("/Patient/123/Observation", "GET").unwrap();
        assert_eq!(rt, "Observation");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_compartment_search_different_types() {
        let (rt, op) = extract_operation("/Encounter/456/Procedure", "GET").unwrap();
        assert_eq!(rt, "Procedure");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_instance_history_not_compartment() {
        // GET /Patient/123/_history has 3 segments but third starts with '_'
        // so it should NOT be treated as compartment search
        let (rt, op) = extract_operation("/Patient/123/_history", "GET").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    // ── URL-path tenant routing: authz must classify the TENANT-STRIPPED path ──

    #[test]
    fn test_url_routing_read_strips_tenant() {
        // GET /{tenant}/Patient/123 must authorize Read on Patient, NOT the id.
        let (rt, op) = extract_operation_for_routing("/acme/Patient/123", "GET", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    #[test]
    fn test_url_routing_underscore_tenant_strips_and_classifies() {
        // Regression: an authenticated caller sends GET /_x/Patient/123 under
        // URL-path routing. `_x` is a valid, non-reserved tenant that the router
        // strips, but the leading `_` makes `extract_operation` decline the raw
        // path (`None`). Classifying the raw path first would skip the scope
        // check entirely — a full SMART scope-enforcement bypass. Stripping first
        // must yield Read Patient so the scope check runs.
        let (rt, op) = extract_operation_for_routing("/_x/Patient/123", "GET", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    /// Regression guard for the trap in the #317 fix.
    ///
    /// The reserved-tenant rejection MUST NOT be implemented by making
    /// `extract_tenant_from_path` return `None` for `__system__`. If it did,
    /// this classifier would fall through to `extract_operation` on the raw
    /// path, which declines any first segment starting with `_` (see the
    /// system-paths branch above) and returns `None` — meaning **the SMART scope
    /// check is skipped entirely**. The un-stripped three-segment path then
    /// still matches the compartment-search route, so the request reaches a
    /// handler unauthorized. That would trade a tenant-isolation bug for an
    /// authorization bypass.
    ///
    /// The rejection therefore lives in `TenantExtractor` (after stripping),
    /// and path classification here is deliberately left unchanged.
    #[test]
    fn test_url_routing_reserved_tenant_still_classifies_for_scope_check() {
        let (rt, op) =
            extract_operation_for_routing("/__system__/Patient/123", "GET", true).unwrap();
        assert_eq!(
            rt, "Patient",
            "reserved-tenant paths must still classify so the scope check runs"
        );
        assert_eq!(op, FhirOperation::Read);
        // Specifically NOT the compartment reading of the un-stripped path,
        // which would authorize against a resource type of "123".
        assert_ne!(rt, "123");

        // Same for the type-level and write paths.
        let (rt, op) = extract_operation_for_routing("/__system__/Patient", "POST", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Create);

        let (rt, op) =
            extract_operation_for_routing("/__system__/Patient/123", "DELETE", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Delete);
    }

    #[test]
    fn test_url_routing_search_strips_tenant() {
        // GET /{tenant}/Patient must authorize Search on Patient, NOT the tenant.
        let (rt, op) = extract_operation_for_routing("/acme/Patient", "GET", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_url_routing_create_strips_tenant() {
        let (rt, op) = extract_operation_for_routing("/acme/Patient", "POST", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Create);
    }

    #[test]
    fn test_url_routing_update_strips_tenant() {
        let (rt, op) = extract_operation_for_routing("/acme/Patient/123", "PUT", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Update);
    }

    #[test]
    fn test_url_routing_compartment_search_strips_tenant() {
        // GET /{tenant}/Patient/123/Observation → Search on the target type.
        let (rt, op) =
            extract_operation_for_routing("/acme/Patient/123/Observation", "GET", true).unwrap();
        assert_eq!(rt, "Observation");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_url_routing_untenanted_path_unchanged() {
        // A resource-type first segment is not a tenant, so nothing is stripped.
        let (rt, op) = extract_operation_for_routing("/Patient/123", "GET", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    #[test]
    fn test_url_routing_console_not_stripped() {
        // /console/metrics/* is served verbatim by the router (never as a tenant
        // prefix) and must stay unauthorized-as-FHIR even with URL routing on.
        assert!(extract_operation_for_routing("/console/metrics/uptime", "GET", true).is_none());
        assert!(extract_operation_for_routing("/console/metrics/tenants", "GET", true).is_none());
        assert!(
            extract_operation_for_routing("/console/metrics/resource-counts", "GET", true)
                .is_none()
        );
    }

    #[test]
    fn test_url_routing_system_paths() {
        // `metadata` and `_history` are reserved first segments (never stripped as
        // tenants), so they fall through to raw classification: `metadata` is
        // unclassified, system history is a Search on every resource type.
        assert!(extract_operation_for_routing("/metadata", "GET", true).is_none());
        assert_eq!(
            extract_operation_for_routing("/_history", "GET", true),
            Some(("*".to_string(), FhirOperation::Search))
        );
    }

    #[test]
    fn test_url_routing_tenant_system_history() {
        // GET /{tenant}/_history strips to /_history → a Search on every resource type.
        assert_eq!(
            extract_operation_for_routing("/acme/_history", "GET", true),
            Some(("*".to_string(), FhirOperation::Search))
        );
        assert_eq!(
            extract_operation_for_routing("/acme/Patient/_history", "GET", true),
            Some(("Patient".to_string(), FhirOperation::Search))
        );
    }

    #[test]
    fn test_header_only_mode_does_not_strip() {
        // With tenant_url_routing=false, the path is used verbatim: this must be
        // identical to calling extract_operation directly (header_only unchanged).
        let (rt, op) = extract_operation_for_routing("/Patient/123", "GET", false).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);

        // A path that *looks* tenant-prefixed is NOT stripped in header_only mode,
        // matching the raw extract_operation compartment classification.
        let (rt, op) = extract_operation_for_routing("/acme/Patient/123", "GET", false).unwrap();
        assert_eq!(rt, extract_operation("/acme/Patient/123", "GET").unwrap().0);
        assert_eq!(op, extract_operation("/acme/Patient/123", "GET").unwrap().1);

        // A leading `_`-tenant path must NOT be stripped in header_only mode: it
        // matches raw extract_operation, which declines the `_`-prefixed first
        // segment as a system path (`None`). (In url_path mode it strips — see
        // `test_url_routing_underscore_tenant_strips_and_classifies`.)
        assert!(extract_operation_for_routing("/_x/Patient/123", "GET", false).is_none());
        assert_eq!(extract_operation("/_x/Patient/123", "GET"), None);
    }

    // ── Additional branch coverage for `extract_operation` ──

    #[test]
    fn test_extract_operation_patch() {
        // PATCH /Patient/123 → Update (same variant as PUT).
        let (rt, op) = extract_operation("/Patient/123", "PATCH").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Update);
    }

    #[test]
    fn test_extract_operation_type_history_is_search() {
        // SMART App Launch 2.2: type history is under `s`, instance history and
        // vread under `r` (#2980, upstream #3428).
        for method in ["GET", "HEAD"] {
            assert_eq!(
                extract_operation("/Patient/_history", method),
                Some(("Patient".to_string(), FhirOperation::Search)),
                "{method}"
            );
            assert_eq!(
                extract_operation("/Patient/p1/_history", method),
                Some(("Patient".to_string(), FhirOperation::Read)),
                "{method}"
            );
            assert_eq!(
                extract_operation("/Patient/p1/_history/2", method),
                Some(("Patient".to_string(), FhirOperation::Read)),
                "{method}"
            );
        }
    }

    #[test]
    fn test_extract_operation_head_search() {
        // HEAD is classified like GET: HEAD /Patient → Search.
        let (rt, op) = extract_operation("/Patient", "HEAD").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_head_read() {
        // HEAD /Patient/123 → Read.
        let (rt, op) = extract_operation("/Patient/123", "HEAD").unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Read);
    }

    #[test]
    fn test_extract_operation_head_compartment_search() {
        // HEAD is in the compartment-search branch too: target type, Search.
        let (rt, op) = extract_operation("/Patient/123/Observation", "HEAD").unwrap();
        assert_eq!(rt, "Observation");
        assert_eq!(op, FhirOperation::Search);
    }

    #[test]
    fn test_extract_operation_dollar_system_op_none() {
        // A first segment starting with '$' is a system-level operation → None.
        assert!(extract_operation("/$export", "GET").is_none());
        assert!(extract_operation("/$export", "POST").is_none());
    }

    #[test]
    fn test_extract_operation_unknown_method_none() {
        // Methods other than GET/HEAD/POST/PUT/PATCH/DELETE fall through to None.
        assert!(extract_operation("/Patient", "OPTIONS").is_none());
        assert!(extract_operation("/Patient/123", "OPTIONS").is_none());
    }

    #[test]
    fn test_purge_and_reindex_defer_to_their_handlers() {
        // These handlers enforce the system/purge and system/reindex operation
        // scopes themselves. Classifying POST /Patient/$purge as a Create would
        // demand create scope for a destructive delete and would label the audit
        // trail "Create on Patient" for what is really a purge.
        assert!(extract_operation("/Patient/$purge", "POST").is_none());
        assert!(extract_operation("/Patient/123/$purge", "DELETE").is_none());
        assert!(extract_operation("/Patient/$reindex", "POST").is_none());
        assert!(extract_operation("/$reindex-status/job-1", "GET").is_none());
        assert!(extract_operation_for_routing("/acme/Patient/$purge", "POST", true).is_none());
    }

    /// The SQL-on-FHIR operations are mounted at the system level only
    /// (`/$sql-run`, `/$sql-export`), where this classifier cannot name the
    /// resource types a request reads; their handlers check a Search grant on
    /// every type the resolved subject names instead
    /// (`handlers::sof::authz`, covered by
    /// `tests/system_level_operation_scopes.rs`). Type- and instance-level
    /// operations without a handler-level check stay classified here.
    ///
    /// If you are here because you added a handler-authorized route shape to
    /// `extract_operation` and this failed: that endpoint's handler must
    /// enforce a scope itself.
    /// The handler-authorized operations are recognised by route shape. A
    /// resource id or version id that merely spells one of their names stays
    /// an ordinary instance request and keeps its scope check.
    /// Fork: the read- and update-shaped operations are recognised by route
    /// shape and method too. A write to an id that merely spells one of
    /// their names keeps the write's scope check.
    #[test]
    fn an_id_spelled_like_a_read_shaped_operation_keeps_its_write_check() {
        for (path, method, op) in [
            ("/Observation/$export", "PUT", FhirOperation::Update),
            ("/Observation/$export", "PATCH", FhirOperation::Update),
            ("/Observation/$export", "DELETE", FhirOperation::Delete),
            ("/Observation/$everything", "PUT", FhirOperation::Update),
            ("/Observation/$everything", "DELETE", FhirOperation::Delete),
            ("/Observation/$validate", "PUT", FhirOperation::Update),
            ("/Observation/$meta", "DELETE", FhirOperation::Delete),
            (
                "/Observation/o1/_history/$everything",
                "DELETE",
                FhirOperation::Delete,
            ),
            (
                "/Observation/o1/_history/$meta-add",
                "DELETE",
                FhirOperation::Delete,
            ),
            ("/Observation/o1/$meta-add", "PUT", FhirOperation::Update),
        ] {
            assert_eq!(
                extract_operation(path, method),
                Some(("Observation".to_string(), op)),
                "{method} {path}"
            );
        }
        // The routed shapes keep their classification.
        for (path, method, op) in [
            ("/Patient/$everything", "POST", FhirOperation::Read),
            ("/Patient/p1/$everything", "GET", FhirOperation::Read),
            ("/Group/g1/$export", "POST", FhirOperation::Read),
            ("/Patient/$validate", "POST", FhirOperation::Read),
            ("/Patient/p1/_history/2/$meta", "POST", FhirOperation::Read),
            ("/Patient/p1/$meta-add", "POST", FhirOperation::Update),
        ] {
            let (_, got) = extract_operation(path, method).expect(path);
            assert_eq!(got, op, "{method} {path}");
        }
    }

    #[test]
    fn an_id_spelled_like_a_handler_authorized_operation_keeps_its_scope_check() {
        for (path, method) in [
            ("/Observation/$purge", "POST"),
            ("/Observation/$reindex", "POST"),
            ("/Observation/o1/$purge", "POST"),
            ("/$reindex", "POST"),
            ("/$reindex-status/job-1", "GET"),
            ("/$reindex-status/job-1", "DELETE"),
        ] {
            assert!(
                extract_operation(path, method).is_none(),
                "{method} {path} is authorized by its handler"
            );
        }
        assert_eq!(
            extract_operation("/Observation/$reindex-status", "PUT"),
            Some(("Observation".to_string(), FhirOperation::Update))
        );
        assert_eq!(
            extract_operation("/Observation/$reindex-status", "GET"),
            Some(("Observation".to_string(), FhirOperation::Read))
        );
        assert_eq!(
            extract_operation("/Observation/$reindex-status", "DELETE"),
            Some(("Observation".to_string(), FhirOperation::Delete))
        );
        assert_eq!(
            extract_operation("/Observation/o1/_history/$purge", "GET"),
            Some(("Observation".to_string(), FhirOperation::Read))
        );
        assert_eq!(
            extract_operation("/Observation/o1/_history/$purge", "DELETE"),
            Some(("Observation".to_string(), FhirOperation::Delete))
        );
        assert_eq!(
            extract_operation("/Observation/$reindex-status/_history", "GET"),
            Some(("Observation".to_string(), FhirOperation::Read))
        );
    }

    #[test]
    fn test_sof_ops_are_handler_authorized_and_subscription_ops_still_require_scope() {
        assert!(extract_operation("/$sql-run", "POST").is_none());
        assert!(extract_operation("/$sql-run", "GET").is_none());
        assert!(extract_operation("/$sql-export", "POST").is_none());
        assert!(
            extract_operation("/Subscription/123/$status", "GET").is_some(),
            "subscription operations must still be scope-checked"
        );
    }

    // ── Additional branch coverage for `extract_operation_for_routing` ──

    #[test]
    fn test_url_routing_delete_strips_tenant() {
        // DELETE /{tenant}/Patient/123 → Delete on Patient (tenant stripped).
        let (rt, op) = extract_operation_for_routing("/acme/Patient/123", "DELETE", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Delete);
    }

    #[test]
    fn test_url_routing_patch_strips_tenant() {
        let (rt, op) = extract_operation_for_routing("/acme/Patient/123", "PATCH", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Update);
    }

    #[test]
    fn test_url_routing_reserved_first_segment_not_stripped() {
        // A reserved first segment (a real FHIR resource type) is never treated as
        // a tenant, so with routing on it classifies exactly like the raw path.
        let (rt, op) = extract_operation_for_routing("/Observation", "POST", true).unwrap();
        assert_eq!(rt, "Observation");
        assert_eq!(op, FhirOperation::Create);
    }

    #[test]
    fn test_url_routing_search_post_strips_tenant() {
        // POST /{tenant}/Patient/_search → Search on Patient (tenant stripped).
        let (rt, op) =
            extract_operation_for_routing("/acme/Patient/_search", "POST", true).unwrap();
        assert_eq!(rt, "Patient");
        assert_eq!(op, FhirOperation::Search);
    }

    fn peer(ip: &str) -> Option<IpAddr> {
        Some(ip.parse().unwrap())
    }

    /// A flood from one peer is reported in full only up to the budget; the
    /// rest is counted, and the first uncounted failure says so once.
    #[test]
    fn failed_auth_from_one_peer_is_reported_up_to_the_budget() {
        let mut throttle = FailedAuthThrottle::new();
        let now = Instant::now();
        let reports: Vec<FailureReport> = (0..300)
            .map(|_| throttle.note(peer("203.0.113.7"), now))
            .collect();

        let budget = FAILED_AUTH_REPORTED_PER_WINDOW as usize;
        assert_eq!(reports.iter().filter(|r| r.report).count(), budget);
        assert!(reports[..budget].iter().all(|r| r.report));
        assert_eq!(reports.iter().filter(|r| r.suppression_starts).count(), 1);
        assert!(reports[budget].suppression_starts);
        assert!(reports.iter().all(|r| r.source == "203.0.113.7"));
        assert!(
            reports
                .iter()
                .all(|r| r.suppressed_earlier == 0 && r.suppressed_evicted == 0)
        );
    }

    /// One peer spending its budget leaves another's untouched.
    #[test]
    fn failed_auth_budgets_are_per_peer() {
        let mut throttle = FailedAuthThrottle::new();
        let now = Instant::now();
        for _ in 0..50 {
            throttle.note(peer("203.0.113.7"), now);
        }
        assert!(!throttle.note(peer("203.0.113.7"), now).report);
        assert!(throttle.note(peer("203.0.113.8"), now).report);
    }

    /// The first failure after the window closes is reported again and
    /// carries the count the closed window left unreported, once.
    #[test]
    fn failed_auth_summary_follows_the_closed_window() {
        let mut throttle = FailedAuthThrottle::new();
        let start = Instant::now();
        for _ in 0..(FAILED_AUTH_REPORTED_PER_WINDOW + 25) {
            throttle.note(peer("203.0.113.7"), start);
        }

        let still_open = start + FAILED_AUTH_WINDOW - Duration::from_secs(1);
        let report = throttle.note(peer("203.0.113.7"), still_open);
        assert!(!report.report);
        assert_eq!(report.suppressed_earlier, 0);

        let closed = start + FAILED_AUTH_WINDOW;
        let report = throttle.note(peer("203.0.113.7"), closed);
        assert!(report.report);
        assert_eq!(report.suppressed_earlier, 26);

        let report = throttle.note(peer("203.0.113.7"), closed);
        assert!(report.report);
        assert_eq!(report.suppressed_earlier, 0);
    }

    /// Addresses in one IPv6 /64 share a budget; a request with no recorded
    /// peer is counted under the shared unknown source.
    #[test]
    fn failed_auth_source_is_the_ipv6_network_or_the_unknown_peer() {
        let mut throttle = FailedAuthThrottle::new();
        let now = Instant::now();
        let first = throttle.note(peer("2001:db8:1:2::1"), now);
        let second = throttle.note(peer("2001:db8:1:2:ffff::9"), now);
        assert_eq!(first.source, "2001:db8:1:2::");
        assert_eq!(second.source, first.source);
        assert_eq!(throttle.peers.len(), 1);

        assert_eq!(throttle.note(None, now).source, FAILED_AUTH_UNKNOWN_SOURCE);
    }

    /// A full map does not grow: a new peer is counted under the shared
    /// overflow source while every tracked window is still open.
    #[test]
    fn failed_auth_tracks_a_bounded_number_of_peers() {
        let mut throttle = FailedAuthThrottle::new();
        let now = Instant::now();
        for i in 0..FAILED_AUTH_MAX_PEERS as u32 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i));
            assert!(throttle.note(Some(ip), now).report);
        }
        assert_eq!(throttle.peers.len(), FAILED_AUTH_MAX_PEERS);

        let mut reported = 0;
        for i in 0..1000u32 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0b00_0000 + i));
            let report = throttle.note(Some(ip), now);
            assert_eq!(report.source, FAILED_AUTH_OVERFLOW_SOURCE);
            reported += usize::from(report.report);
        }
        assert_eq!(reported, FAILED_AUTH_REPORTED_PER_WINDOW as usize);
        assert_eq!(throttle.peers.len(), FAILED_AUTH_MAX_PEERS + 1);
    }

    /// Once the tracked windows have closed, a full map is emptied to admit a
    /// new peer, and the failures the dropped peers left unreported are handed
    /// to the next reported failure.
    #[test]
    fn failed_auth_prune_keeps_the_unreported_count() {
        let mut throttle = FailedAuthThrottle::new();
        let start = Instant::now();
        for i in 0..FAILED_AUTH_MAX_PEERS as u32 {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i));
            throttle.note(Some(ip), start);
        }
        for _ in 0..(FAILED_AUTH_REPORTED_PER_WINDOW + 4) {
            throttle.note(peer("10.0.0.0"), start);
        }

        let later = start + FAILED_AUTH_WINDOW;
        let report = throttle.note(peer("198.51.100.1"), later);
        assert_eq!(report.source, "198.51.100.1");
        assert!(report.report);
        assert_eq!(report.suppressed_evicted, 5);
        assert_eq!(throttle.peers.len(), 1);

        let report = throttle.note(peer("198.51.100.2"), later);
        assert_eq!(report.suppressed_evicted, 0);
    }
}
