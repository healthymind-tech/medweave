//! Who may call the endpoint admin API.
//!
//! The API is **admin only** (design §7.2). Authorization is a trait,
//! [`AdminAuthorizer`], so the console-role resolver of package P3 (console
//! sessions with role `admin`, per-endpoint bindings) plugs in without
//! touching the handlers. Until then [`AdminCredentialAuthorizer`] admits:
//!
//! 1. a request the server's administrator guard already admitted
//!    ([`helios_admin_auth::AdminUser`] extension, set by the
//!    `HFS_ADMIN_PASSWORD` guard in front of `/admin`);
//! 2. a [`Principal`] produced by the FHIR auth layer: the administrator
//!    credential principal (issuer [`ADMIN_ISSUER`]), or a bearer token
//!    holding the admin token scope (`HFS_ADMIN_TOKEN_SCOPE`, default
//!    `system/*.cruds` — stricter than the `system/*.r` of the older
//!    `/admin/packages` and `/admin/tenants`, design §6);
//! 3. the administrator password itself (`Authorization: Basic` / bearer
//!    password / admin session cookie, same-site writes only) when the
//!    authorizer holds the [`AdminGate`] — so the API is protected even when
//!    it is mounted without the outer guard;
//! 4. nobody else. Anonymous administration is refused (`401`) unless
//!    explicitly allowed for development (`HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN=true`):
//!    unlike the dev-mode-open legacy admin tier, this API can switch an
//!    endpoint's authentication off.

use std::net::IpAddr;
use std::sync::Arc;

use async_trait::async_trait;
use axum::http::{Extensions, HeaderMap, Method, StatusCode};
use helios_admin_auth::console::{CSRF_HEADER, ConsoleAuth, access};
use helios_admin_auth::{AdminGate, AdminUser, Denial};
use helios_auth::{Principal, SmartPermissions};
use helios_endpoints::console::{ConsolePrincipal, ConsoleVia};
use helios_endpoints::{Actor, SecretKeyRing};

use super::error::ApiError;
use super::{RewrapParticipant, RewrapReport};
use crate::middleware::auth::ADMIN_ISSUER;

/// Environment variable naming the scope an admin bearer token needs.
pub const ADMIN_TOKEN_SCOPE_ENV: &str = "HFS_ADMIN_TOKEN_SCOPE";
/// Default admin token scope.
pub const DEFAULT_ADMIN_TOKEN_SCOPE: &str = "system/*.cruds";
/// Development switch admitting unauthenticated administration.
pub const ALLOW_ANONYMOUS_ENV: &str = "HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN";

/// What the authorizer sees of a request (borrowed, no body).
#[derive(Debug, Clone, Copy)]
pub struct AdminRequest<'a> {
    /// HTTP method.
    pub method: &'a Method,
    /// Request path (`/admin/endpoints/...`).
    pub path: &'a str,
    /// Headers.
    pub headers: &'a HeaderMap,
    /// Request extensions (principal, admin user, console session…).
    pub extensions: &'a Extensions,
    /// Peer address, when known.
    pub peer: Option<IpAddr>,
}

impl AdminRequest<'_> {
    /// The endpoint the request is about (`/admin/endpoints/{name}/…`), for
    /// per-endpoint role bindings.
    pub fn endpoint(&self) -> Option<&str> {
        let rest = self.path.strip_prefix("/admin/endpoints/")?;
        let name = rest.split('/').next().unwrap_or("");
        (!name.is_empty() && !name.starts_with('$')).then_some(name)
    }

    /// Whether the method changes state.
    pub fn is_write(&self) -> bool {
        !matches!(
            *self.method,
            Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
        )
    }
}

/// Decides whether a request may use the admin API and who it acts as.
#[async_trait]
pub trait AdminAuthorizer: Send + Sync {
    /// `Ok(actor)` admits the request; `Err` is the response to send.
    async fn authorize(&self, request: AdminRequest<'_>) -> Result<Actor, ApiError>;

    /// [`authorize`](Self::authorize), plus the console user the request
    /// was admitted for, when it was a console session: the handlers show
    /// that user only the endpoints they can see ([`visibility`]).
    async fn authorize_principal(
        &self,
        request: AdminRequest<'_>,
    ) -> Result<(Actor, Option<ConsolePrincipal>), ApiError> {
        self.authorize(request).await.map(|a| (a, None))
    }
}

/// Which endpoints an admin API caller may know about.
#[derive(Debug, Clone)]
pub enum Visibility {
    /// Every endpoint: the administrator credential, an admin token, a
    /// system-admin or auditor console session.
    All,
    /// Only the endpoints this console user holds a role on; the others are
    /// left out of lists and their names redacted.
    Only(ConsolePrincipal),
}

impl Visibility {
    /// Whether the caller may know `endpoint` exists.
    pub fn sees(&self, endpoint: &str) -> bool {
        match self {
            Visibility::All => true,
            Visibility::Only(p) => p.can_see(endpoint),
        }
    }

    /// Whether the caller may know every endpoint.
    pub fn sees_all(&self) -> bool {
        matches!(self, Visibility::All)
    }
}

/// The [`Visibility`] of an admitted admin API request: a console session
/// (the [`ConsolePrincipal`] extension the console guard or
/// [`ConsoleAdminAuthorizer`] inserted) sees what its roles allow; any other
/// admitted caller is an administrator and sees everything.
pub fn visibility(extensions: &Extensions) -> Visibility {
    match extensions.get::<ConsolePrincipal>() {
        Some(p) if !p.sees_every_endpoint() => Visibility::Only(p.clone()),
        _ => Visibility::All,
    }
}

/// Whether the admitted caller may open an endpoint's FHIR API to anonymous
/// callers (auth `off` or `write-protect`, [`super::service::opens_fhir_access`]):
/// a system-admin console session, or a caller with no console session (the
/// administrator credential, an admin token). A server admin of the endpoint
/// may not: that decision exposes data beyond the endpoint's console roles.
pub fn may_open_fhir_access(extensions: &Extensions) -> bool {
    extensions
        .get::<ConsolePrincipal>()
        .is_none_or(|p| p.role == helios_endpoints::console::SystemRole::SystemAdmin)
}

/// The pre-P3 authorizer: administrator credential or admin-scoped token.
#[derive(Clone)]
pub struct AdminCredentialAuthorizer {
    gate: Option<AdminGate>,
    token_permissions: SmartPermissions,
    allow_anonymous: bool,
}

impl std::fmt::Debug for AdminCredentialAuthorizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminCredentialAuthorizer")
            .field("gate", &self.gate.as_ref().map(|g| g.auth().is_some()))
            .field("token_permissions", &self.token_permissions)
            .field("allow_anonymous", &self.allow_anonymous)
            .finish()
    }
}

/// Parses `system/*.<perms>` into the permissions it requires; anything else
/// falls back to the default (`cruds`) with a warning.
pub fn parse_admin_scope(spec: &str) -> SmartPermissions {
    let perms = spec
        .trim()
        .strip_prefix("system/*.")
        .and_then(SmartPermissions::from_permission_str)
        .filter(|p| !p.is_empty());
    match perms {
        Some(p) => p,
        None => {
            tracing::warn!(
                value = spec,
                "{ADMIN_TOKEN_SCOPE_ENV} must look like system/*.cruds; using {DEFAULT_ADMIN_TOKEN_SCOPE}"
            );
            SmartPermissions::all()
        }
    }
}

impl AdminCredentialAuthorizer {
    /// An authorizer checking `gate` (when it signs people in), tokens for
    /// `system/*.cruds`, and refusing anonymous callers.
    pub fn new(gate: Option<AdminGate>) -> Self {
        Self {
            gate,
            token_permissions: SmartPermissions::all(),
            allow_anonymous: false,
        }
    }

    /// From the environment: [`ADMIN_TOKEN_SCOPE_ENV`], [`ALLOW_ANONYMOUS_ENV`].
    pub fn from_env(gate: Option<AdminGate>) -> Self {
        let scope = std::env::var(ADMIN_TOKEN_SCOPE_ENV)
            .ok()
            .filter(|s| !s.trim().is_empty());
        // An unrecognised value (refused at startup) admits no one.
        let allow = helios_env_switch::env_switch_or(ALLOW_ANONYMOUS_ENV, false, false);
        if allow {
            tracing::warn!(
                "{ALLOW_ANONYMOUS_ENV}=true: the endpoint admin API admits unauthenticated callers (development only)"
            );
        }
        Self {
            token_permissions: scope
                .as_deref()
                .map(parse_admin_scope)
                .unwrap_or(SmartPermissions::all()),
            allow_anonymous: allow,
            ..Self::new(gate)
        }
    }

    /// Sets the permissions an admin token needs (`system/*.<perms>`).
    pub fn with_token_permissions(mut self, permissions: SmartPermissions) -> Self {
        self.token_permissions = permissions;
        self
    }

    /// Admits unauthenticated callers (development only).
    pub fn allow_anonymous(mut self, allow: bool) -> Self {
        self.allow_anonymous = allow;
        self
    }
}

/// The `system/*` permission bit an admin API method implies, as the legacy
/// admin tier holds it (`admin_authz_middleware`): `r` to look, `c` to
/// create or run an action (`POST`), `u` to change, `d` for anything else.
fn method_permission(method: &Method) -> SmartPermissions {
    match *method {
        Method::GET | Method::HEAD | Method::OPTIONS => SmartPermissions::READ,
        Method::POST => SmartPermissions::CREATE,
        Method::PUT | Method::PATCH => SmartPermissions::UPDATE,
        _ => SmartPermissions::DELETE,
    }
}

fn admin_actor(user: &str, via: &str) -> Actor {
    Actor {
        subject: "admin".into(),
        display: Some(user.to_string()),
        via: via.into(),
    }
}

/// The name a bearer caller's user goes by (`preferred_username`, else
/// `name`, else none: the trail then shows the subject alone). Never the
/// OAuth client, which many users may share: that is [`bearer_client_id`].
fn bearer_user(p: &Principal) -> Option<String> {
    claim(p, &["preferred_username", "name"])
}

/// The OAuth client a bearer token was issued to (`azp`, else `client_id`).
fn bearer_client_id(p: &Principal) -> Option<String> {
    claim(p, &["azp", "client_id"])
}

fn claim(p: &Principal, names: &[&str]) -> Option<String> {
    names.iter().find_map(|claim| {
        p.custom_claims
            .get(*claim)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    })
}

fn denied(status: StatusCode, code: &'static str, message: &str) -> ApiError {
    ApiError::new(status, code, message)
}

#[async_trait]
impl AdminAuthorizer for AdminCredentialAuthorizer {
    async fn authorize(&self, request: AdminRequest<'_>) -> Result<Actor, ApiError> {
        if let Some(AdminUser(user)) = request.extensions.get::<AdminUser>() {
            return Ok(admin_actor(user, "admin-password"));
        }
        if let Some(p) = request.extensions.get::<Principal>() {
            if p.issuer == ADMIN_ISSUER {
                return Ok(admin_actor(&p.subject, "admin-password"));
            }
            // The configured admin scope, plus the bit the method implies:
            // a relaxed `HFS_ADMIN_TOKEN_SCOPE=system/*.r` lets a monitoring
            // token look, never `$duplicate`, purge or reconfigure (#2625).
            if p.scopes
                .has_system_scope(self.token_permissions | method_permission(request.method))
            {
                return Ok(Actor {
                    subject: format!("token:{}|{}", p.issuer, p.subject),
                    display: bearer_user(p),
                    via: super::audit::bearer_via(bearer_client_id(p).as_deref()),
                });
            }
            return Err(denied(
                StatusCode::FORBIDDEN,
                "forbidden",
                "the endpoint admin API needs an administrator: a system/* token with the admin scope (HFS_ADMIN_TOKEN_SCOPE) or the administrator credential",
            ));
        }
        match &self.gate {
            Some(AdminGate::Password(auth)) => {
                match auth.authorize(request.method, request.headers, request.peer) {
                    Ok(granted) => {
                        let via = match granted.via {
                            helios_admin_auth::Via::Session => "admin-session",
                            helios_admin_auth::Via::Credentials => "admin-password",
                        };
                        return Ok(admin_actor(&granted.user, via));
                    }
                    Err(Denial::Unauthenticated) if self.allow_anonymous => {}
                    Err(Denial::Unauthenticated | Denial::BadCredentials) => {
                        return Err(denied(
                            StatusCode::UNAUTHORIZED,
                            "login",
                            "administrator sign-in required",
                        ));
                    }
                    Err(Denial::RateLimited(left)) => {
                        let mut e = denied(
                            StatusCode::TOO_MANY_REQUESTS,
                            "throttled",
                            "too many failed sign-in attempts",
                        );
                        e.retry_after = Some(left.as_secs().max(1));
                        return Err(e);
                    }
                    Err(Denial::CrossOrigin) => {
                        return Err(denied(
                            StatusCode::FORBIDDEN,
                            "forbidden",
                            "cross-site request refused",
                        ));
                    }
                    Err(Denial::NotConfigured) => {
                        return Err(denied(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "transient",
                            "administration is locked: no administrator password is configured",
                        ));
                    }
                }
            }
            Some(AdminGate::Locked(message)) => {
                return Err(denied(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "transient",
                    message,
                ));
            }
            Some(AdminGate::Open) | None => {}
        }
        if self.allow_anonymous {
            return Ok(Actor {
                subject: "anonymous".into(),
                display: None,
                via: "anonymous".into(),
            });
        }
        Err(denied(
            StatusCode::UNAUTHORIZED,
            "login",
            "the endpoint admin API needs an administrator (HFS_ADMIN_PASSWORD credential, an admin console session, or an admin-scoped token)",
        ))
    }
}

/// Console sign-in (P3) in front of [`AdminCredentialAuthorizer`].
///
/// A request with a live console session (`hfs_console` cookie) is decided
/// by the console's role rules (`helios_admin_auth::console::access::admin_api_requirement`:
/// the endpoint list is open to every console user and filtered; reads of
/// `/admin/endpoints/{name}/…` need viewer on `{name}`; writes under it,
/// except delete, `$duplicate` and provisioning, need admin on that
/// endpoint; everything else needs a system-admin). An endpoint the user
/// holds no role on answers `404`, as an unknown endpoint does. A
/// cookie-authenticated write must also be same-site and carry the session's
/// `X-CSRF-Token` (checked here too, so the API is safe without the hfs
/// guard in front). Requests without a console session fall through to the
/// credential authorizer (break-glass password, admin tokens).
///
/// The runtime is the one given at construction, else the
/// `Extension<Arc<ConsoleAuth>>` the hfs wiring puts on every request.
#[derive(Clone)]
pub struct ConsoleAdminAuthorizer {
    console: Option<Arc<ConsoleAuth>>,
    fallback: AdminCredentialAuthorizer,
}

impl std::fmt::Debug for ConsoleAdminAuthorizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConsoleAdminAuthorizer")
            .field("console", &self.console.is_some())
            .field("fallback", &self.fallback)
            .finish()
    }
}

impl ConsoleAdminAuthorizer {
    /// Console sessions decided by `console` (or the request's
    /// `Extension<Arc<ConsoleAuth>>` when `None`), everything else by `fallback`.
    pub fn new(console: Option<Arc<ConsoleAuth>>, fallback: AdminCredentialAuthorizer) -> Self {
        Self { console, fallback }
    }
}

fn console_actor(p: &ConsolePrincipal) -> Actor {
    let via = match p.via {
        ConsoleVia::Local => "console-session",
        ConsoleVia::Oidc => "console-oidc",
        ConsoleVia::BreakGlass => "admin-session",
        ConsoleVia::Anonymous => "anonymous",
    };
    Actor {
        subject: p.subject.clone(),
        display: (!p.display_name.is_empty()).then(|| p.display_name.clone()),
        via: via.into(),
    }
}

#[async_trait]
impl AdminAuthorizer for ConsoleAdminAuthorizer {
    async fn authorize(&self, request: AdminRequest<'_>) -> Result<Actor, ApiError> {
        self.authorize_principal(request).await.map(|(a, _)| a)
    }

    async fn authorize_principal(
        &self,
        request: AdminRequest<'_>,
    ) -> Result<(Actor, Option<ConsolePrincipal>), ApiError> {
        let console = self
            .console
            .clone()
            .or_else(|| request.extensions.get::<Arc<ConsoleAuth>>().cloned());
        let Some(console) = console else {
            return self.fallback.authorize_principal(request).await;
        };
        // An explicit credential (Basic / bearer) is not a console session.
        if request
            .headers
            .contains_key(axum::http::header::AUTHORIZATION)
        {
            return self.fallback.authorize_principal(request).await;
        }
        let Some(resolved) = console.resolve(request.headers).await else {
            return self.fallback.authorize_principal(request).await;
        };
        let p = &resolved.principal;
        if request.is_write() {
            let token = request
                .headers
                .get(CSRF_HEADER)
                .and_then(|v| v.to_str().ok());
            if !console.same_origin(request.headers)
                || !ConsoleAuth::csrf_ok(&resolved.session, token)
            {
                return Err(denied(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "cross-site request refused (same-site Origin and X-CSRF-Token required)",
                ));
            }
        }
        let need = access::admin_api_requirement(request.method, request.path);
        if need.allows(p) {
            Ok((console_actor(p), Some(p.clone())))
        } else if let Some(name) = need.hidden_endpoint(p) {
            // An endpoint this user holds no role on does not exist for
            // them: the same answer as for an unknown endpoint.
            Err(ApiError::endpoint_not_found(name))
        } else {
            Err(denied(
                StatusCode::FORBIDDEN,
                "forbidden",
                &format!("this needs {}", need.describe()),
            ))
        }
    }
}

/// `$rewrap` participant re-sealing the console's OIDC client secret
/// (`ConsoleAuth::rewrap_secrets`, AAD `console:oidc.clientSecret`).
#[derive(Clone)]
pub struct ConsoleRewrap(pub Arc<ConsoleAuth>);

#[async_trait]
impl RewrapParticipant for ConsoleRewrap {
    async fn rewrap(&self, _ring: &SecretKeyRing, actor: &Actor) -> RewrapReport {
        match self.0.rewrap_secrets(&actor.subject).await {
            Ok(n) => RewrapReport {
                scope: "console".into(),
                rewrapped: n,
                ..RewrapReport::default()
            },
            Err(e) => RewrapReport {
                scope: "console".into(),
                failed: vec![format!("console/oidc.clientSecret: {e}")],
                ..RewrapReport::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_admin_auth::{AdminSettings, CookieSpec};

    fn req<'a>(
        method: &'a Method,
        path: &'a str,
        headers: &'a HeaderMap,
        ext: &'a Extensions,
    ) -> AdminRequest<'a> {
        AdminRequest {
            method,
            path,
            headers,
            extensions: ext,
            peer: None,
        }
    }

    fn principal(issuer: &str, scopes: &str) -> Principal {
        Principal {
            subject: "svc".into(),
            issuer: issuer.into(),
            tenant_id: None,
            scopes: helios_auth::ScopeSet::parse(scopes),
            jti: None,
            expires_at: chrono::Utc::now() + chrono::Duration::hours(1),
            custom_claims: Default::default(),
            launch_context: None,
        }
    }

    fn password_gate() -> AdminGate {
        let settings =
            AdminSettings::from_lookup("HFS", |_| None).with_password("correct horse battery");
        AdminGate::configure(
            "HFS",
            settings,
            true,
            CookieSpec {
                name: "hfs_admin",
                path: "/",
            },
        )
    }

    #[test]
    fn endpoint_of_path() {
        let h = HeaderMap::new();
        let e = Extensions::new();
        let m = Method::GET;
        assert_eq!(
            req(&m, "/admin/endpoints/tw/packages", &h, &e).endpoint(),
            Some("tw")
        );
        assert_eq!(req(&m, "/admin/endpoints", &h, &e).endpoint(), None);
        assert_eq!(req(&m, "/admin/endpoints/$rewrap", &h, &e).endpoint(), None);
        assert!(!req(&m, "/admin/endpoints", &h, &e).is_write());
        assert!(req(&Method::PATCH, "/admin/endpoints", &h, &e).is_write());
    }

    #[test]
    fn admin_scope_parsing() {
        assert_eq!(parse_admin_scope("system/*.cruds"), SmartPermissions::all());
        assert_eq!(parse_admin_scope("system/*.r"), SmartPermissions::READ);
        assert_eq!(parse_admin_scope("user/*.r"), SmartPermissions::all());
        assert_eq!(parse_admin_scope("system/*.x"), SmartPermissions::all());
    }

    #[tokio::test]
    async fn anonymous_is_refused_unless_allowed() {
        let h = HeaderMap::new();
        let e = Extensions::new();
        let a = AdminCredentialAuthorizer::new(None);
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::UNAUTHORIZED);
        let a = a.allow_anonymous(true);
        let actor = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap();
        assert_eq!(actor.via, "anonymous");
    }

    #[tokio::test]
    async fn admin_user_extension_and_admin_principal_are_admitted() {
        let h = HeaderMap::new();
        let mut e = Extensions::new();
        e.insert(AdminUser("root".into()));
        let a = AdminCredentialAuthorizer::new(None);
        let actor = a
            .authorize(req(&Method::POST, "/admin/endpoints", &h, &e))
            .await
            .unwrap();
        assert_eq!(actor.subject, "admin");
        assert_eq!(actor.display.as_deref(), Some("root"));

        let mut e = Extensions::new();
        e.insert(principal(ADMIN_ISSUER, ""));
        assert!(
            a.authorize(req(&Method::POST, "/admin/endpoints", &h, &e))
                .await
                .is_ok()
        );
    }

    /// A read-only `system/*.rs` token (the shape the built-in IdP issues to
    /// service accounts) reaches none of the manager's admin APIs, read or
    /// write, under the default `system/*.cruds` admin scope; and a relaxed
    /// read-only admin scope still never admits a write.
    #[tokio::test]
    async fn a_read_only_system_wildcard_reaches_no_admin_action() {
        let h = HeaderMap::new();
        let routes = [
            (Method::GET, "/admin/endpoints"),
            (Method::POST, "/admin/endpoints"),
            (Method::POST, "/admin/endpoints/tw/$duplicate"),
            (Method::POST, "/admin/endpoints/tw/$disable"),
            (Method::DELETE, "/admin/endpoints/tw"),
            (Method::PATCH, "/admin/endpoints/tw"),
            (
                Method::POST,
                "/admin/endpoints/tw/provisioning/$purge-and-retry",
            ),
            (Method::DELETE, "/admin/endpoints/$leftover-data/t1"),
            (Method::POST, "/admin/endpoints/tw/validation-scans"),
            (
                Method::POST,
                "/admin/endpoints/tw/validation-scans/s1/$cancel",
            ),
            (Method::POST, "/admin/sync/jobs"),
            (Method::POST, "/admin/sync/jobs/j1/$run"),
            (Method::POST, "/admin/sync/duplicates"),
            (Method::POST, "/admin/sync/$rewrap"),
            (Method::POST, "/admin/secrets/$rewrap"),
        ];
        let default = AdminCredentialAuthorizer::new(None);
        let relaxed = AdminCredentialAuthorizer::new(None)
            .with_token_permissions(SmartPermissions::READ | SmartPermissions::SEARCH);
        for (method, path) in &routes {
            let mut e = Extensions::new();
            e.insert(principal("https://idp", "system/*.rs"));
            let err = default
                .authorize(req(method, path, &h, &e))
                .await
                .expect_err(&format!("system/*.rs reached {method} {path}"));
            assert_eq!(err.status, StatusCode::FORBIDDEN, "{method} {path}");

            let relaxed_result = relaxed.authorize(req(method, path, &h, &e)).await;
            if *method == Method::GET {
                assert!(relaxed_result.is_ok(), "relaxed scope may look: {path}");
            } else {
                assert_eq!(
                    relaxed_result
                        .expect_err(&format!("relaxed scope wrote {method} {path}"))
                        .status,
                    StatusCode::FORBIDDEN
                );
            }

            let mut e = Extensions::new();
            e.insert(principal("https://idp", "system/*.cruds"));
            assert!(
                default.authorize(req(method, path, &h, &e)).await.is_ok(),
                "system/*.cruds: {method} {path}"
            );
        }
    }

    #[tokio::test]
    async fn tokens_need_the_admin_scope() {
        let h = HeaderMap::new();
        let a = AdminCredentialAuthorizer::new(None);
        let mut e = Extensions::new();
        e.insert(principal("https://idp", "system/*.r"));
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::FORBIDDEN);
        let mut e = Extensions::new();
        e.insert(principal("https://idp", "system/*.cruds"));
        let actor = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap();
        assert_eq!(actor.subject, "token:https://idp|svc");
        assert_eq!(actor.via, "bearer");
        // A relaxed scope setting admits a read-only token.
        let a = a.with_token_permissions(SmartPermissions::READ);
        let mut e = Extensions::new();
        e.insert(principal("https://idp", "system/*.r"));
        assert!(
            a.authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn password_gate_checks_credentials() {
        use axum::http::{HeaderValue, header};
        use base64::Engine as _;
        let a = AdminCredentialAuthorizer::new(Some(password_gate()));
        let e = Extensions::new();
        let mut h = HeaderMap::new();
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::UNAUTHORIZED);
        let good = base64::engine::general_purpose::STANDARD.encode("admin:correct horse battery");
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {good}")).unwrap(),
        );
        let actor = a
            .authorize(req(&Method::POST, "/admin/endpoints", &h, &e))
            .await
            .unwrap();
        assert_eq!(actor.via, "admin-password");
        let bad = base64::engine::general_purpose::STANDARD.encode("admin:wrong");
        h.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Basic {bad}")).unwrap(),
        );
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn locked_gate_answers_503() {
        let a = AdminCredentialAuthorizer::new(Some(AdminGate::Locked("locked".into())));
        let h = HeaderMap::new();
        let e = Extensions::new();
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::SERVICE_UNAVAILABLE);
        // Open gate behaves like no gate.
        let a = AdminCredentialAuthorizer::new(Some(AdminGate::Open));
        let err = a
            .authorize(req(&Method::GET, "/admin/endpoints", &h, &e))
            .await
            .unwrap_err();
        assert_eq!(err.status, StatusCode::UNAUTHORIZED);
        assert!(format!("{a:?}").contains("AdminCredentialAuthorizer"));
    }
}
