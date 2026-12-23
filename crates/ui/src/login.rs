//! Interactive browser login for the web UI (issue #1449).
//!
//! Three routes and one middleware:
//!
//! - `GET /ui/login` starts an Authorization Code + PKCE login: it remembers a
//!   pending login (CSRF `state` + PKCE verifier) under a short-lived cookie and
//!   redirects the browser to the IdP.
//! - `GET /ui/callback?code&state` completes it: checks `state`, exchanges the
//!   code, establishes the server-side session, sets the session cookie and
//!   lands on the page the user originally asked for.
//! - `POST /ui/logout` ends the session, clears the cookie and, when the IdP
//!   has an end-session endpoint, sends the browser there so the IdP session
//!   ends too.
//! - [`require_session`] runs on every UI page: a request with a valid session
//!   gets its [`helios_auth::Principal`] stamped (so per-user settings key on
//!   the signed-in identity); one without is sent to `/ui/login`.
//!
//! The tokens never reach the browser. The FHIR API authenticates the pages'
//! own browser-originated calls because the REST auth middleware turns the
//! same session cookie into the session's bearer (`AuthMiddlewareState::sessions`).
//!
//! The runtime is **process-wide**, installed once at startup with
//! [`set_interactive_login`] — the same shape as the dashboard refresh
//! cadences — because the session store is shared with the REST auth layer,
//! which is built before the UI is mounted. When nothing is installed the UI
//! behaves exactly as before: no login, no gate.

use std::sync::{Arc, RwLock};

use std::net::SocketAddr;

use askama::Template;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use chrono::Utc;
use helios_admin_auth::console::guard::{self as console_guard, GateOutcome};
use helios_admin_auth::console::{ConsoleAuth, LoginResult, OidcOutcome, Resolved};
use helios_auth::{AccessOutcome, AuthError, SessionStore};
use helios_endpoints::console::{CONSOLE_ISSUER, ConsoleAuthMode, ConsolePrincipal};
use serde::Deserialize;

use crate::auth_shell::{AuthShell, Banner};
use crate::csrf::CsrfField;
use crate::{I18n, RequestLocale, WebState};

/// What the UI needs to drive the login flow.
#[derive(Clone)]
pub struct LoginRuntime {
    /// The session store shared with the REST auth middleware.
    pub sessions: Arc<SessionStore>,
    /// The server's token validator, so the administrative UI routes decide
    /// on the session's verified access token rather than on the session
    /// alone (see [`require_system_scope`]).
    pub provider: Arc<dyn helios_auth::AuthProvider>,
}

impl std::fmt::Debug for LoginRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginRuntime")
            .field("sessions", &self.sessions)
            .field("provider", &self.provider.name())
            .finish()
    }
}

static INTERACTIVE_LOGIN: RwLock<Option<LoginRuntime>> = RwLock::new(None);

/// Install (or replace) the process-wide interactive login. Called once from
/// the server's startup, after auth is initialized and before the UI is
/// mounted; the mount reads it into `WebState`.
pub fn set_interactive_login(runtime: LoginRuntime) {
    match INTERACTIVE_LOGIN.write() {
        Ok(mut guard) => *guard = Some(runtime),
        Err(poisoned) => *poisoned.into_inner() = Some(runtime),
    }
}

/// The installed runtime, if any.
pub(crate) fn installed() -> Option<Arc<LoginRuntime>> {
    INTERACTIVE_LOGIN
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .map(Arc::new)
}

/// Paths under `/ui` that must stay reachable without a session: the login
/// flow itself and the static assets the login-adjacent pages need.
pub(crate) fn is_open_path(path: &str) -> bool {
    matches!(path, "/ui/login" | "/ui/callback" | "/ui/logout") || path.starts_with("/ui/assets/")
}

/// Middleware: with a login installed, a UI page request must carry a valid
/// session. One that does gets the signed-in [`helios_auth::Principal`] in its
/// extensions; one that does not is redirected to `/ui/login` with the
/// requested path as `next`. Without a login installed this is a no-op.
pub(crate) async fn require_session(
    State(state): State<WebState>,
    mut request: Request,
    next: Next,
) -> Response {
    // Console sign-in (P3) installed: it decides every `/ui` request.
    if let Some(console) = request.extensions().get::<Arc<ConsoleAuth>>().cloned() {
        return console_gate(console, request, next).await;
    }
    let Some(login) = state.login.as_ref() else {
        return next.run(request).await;
    };
    let path = request.uri().path().to_string();
    if !path.starts_with("/ui") || is_open_path(&path) {
        return next.run(request).await;
    }

    // Resolve the session the way the FHIR layer will a moment later: through
    // `access_token`, which refreshes a token about to lapse and drops a
    // session whose refresh is dead. Gating on a bare lookup let a page render
    // once with a session the API had just discarded — one stale page showing
    // a raw 401 before the next navigation redirected — so the gate now settles
    // the session's fate before anything renders.
    let session_cookie = login.sessions.config().session_cookie();
    let session = match helios_auth::cookie_value(request.headers(), session_cookie) {
        Some(id) => match login.sessions.access_token(&id).await {
            AccessOutcome::Token(token) => login.sessions.get(&id).map(|session| (session, token)),
            AccessOutcome::NoSession => None,
        },
        None => None,
    };
    match session {
        Some((session, token)) => {
            // The verified token is what the FHIR layer will decide on for
            // the page's self-calls; its scopes and tenant claim are what the
            // UI's own authority checks read. A token the provider does not
            // accept leaves an identity-only principal: pages still render,
            // the API answers their calls 401, and nothing administrative
            // is granted.
            let principal = match login
                .provider
                .authenticate(&format!("Bearer {token}"))
                .await
            {
                Ok(verified) => {
                    // A tenant claim the FHIR API refuses (malformed, or a
                    // reserved tenant) binds the session to no tenant, as
                    // the API's tenant extractor does (upstream #3371).
                    if helios_persistence::tenant::TenantId::from_claim(verified.tenant_id())
                        .is_err()
                    {
                        request.extensions_mut().insert(Unverified);
                        request.extensions_mut().insert(RefusedTenantClaim);
                    }
                    verified
                }
                Err(_) => {
                    // No verified claim says which tenant this session may
                    // read, so it is given none: see
                    // [`refuse_unverified_tenant_reads`].
                    request.extensions_mut().insert(Unverified);
                    session_principal(&session)
                }
            };
            request.extensions_mut().insert(principal);
            request.extensions_mut().insert(SignedIn(session.principal));
            next.run(request).await
        }
        None => {
            let next_path = request
                .uri()
                .path_and_query()
                .map(|pq| pq.as_str().to_string())
                .unwrap_or_else(|| "/ui".to_string());
            let target = format!(
                "/ui/login?{}",
                form_urlencoded::Serializer::new(String::new())
                    .append_pair("next", &next_path)
                    .finish()
            );
            // htmx fragment requests cannot follow a redirect into a full-page
            // login; tell htmx to navigate the whole window there instead.
            if request.headers().contains_key("hx-request") {
                return (
                    StatusCode::OK,
                    [(axum::http::HeaderName::from_static("hx-redirect"), target)],
                )
                    .into_response();
            }
            Redirect::to(&target).into_response()
        }
    }
}

/// The signed-in user, stamped on the request by [`require_session`] for
/// templates and handlers that show identity (the user menu, #738).
#[derive(Debug, Clone)]
pub struct SignedIn(pub helios_auth::SessionPrincipal);

fn session_principal(session: &helios_auth::Session) -> helios_auth::Principal {
    helios_auth::Principal {
        subject: session.principal.subject.clone(),
        issuer: session.principal.issuer.clone(),
        tenant_id: None,
        scopes: helios_auth::ScopeSet::empty(),
        jti: None,
        // The UI never authorizes by scope or expiry itself — the FHIR layer
        // does, on the bearer the session stands for — so this is only the
        // identity that keys per-user settings.
        expires_at: Utc::now() + chrono::Duration::hours(1),
        custom_claims: serde_json::Map::new(),
        ..Default::default()
    }
}

/// The UI routes that act on storage with the server's own authority across
/// every tenant: the tenant registry and the bulk-import workspace. The JSON
/// `/admin/tenants` API gates the same operations on a `system/*` scope that
/// carries the method's permission; these routes are held to the same rule.
pub(crate) fn is_administrative_path(path: &str) -> bool {
    path == "/ui/tenants"
        || path.starts_with("/ui/tenants/")
        || path == "/ui/bulk-import"
        || path.starts_with("/ui/bulk-import/")
}

/// The permission bit an administrative request needs, by method: `r` to
/// view, `c` to create, `u` to change, `d` to delete or purge.
fn administrative_permission(method: &axum::http::Method) -> helios_auth::SmartPermissions {
    use axum::http::Method;
    use helios_auth::SmartPermissions;
    match *method {
        Method::GET | Method::HEAD | Method::OPTIONS => SmartPermissions::READ,
        Method::POST => SmartPermissions::CREATE,
        Method::PUT | Method::PATCH => SmartPermissions::UPDATE,
        _ => SmartPermissions::DELETE,
    }
}

/// Middleware: with a login installed, an administrative route is reached
/// only when the principal [`require_session`] stamped from the session's
/// verified token carries no tenant claim and holds a `system/*` scope with
/// the method's permission. A token bound to a tenant is refused on every
/// method, as on the JSON `/admin/tenants` API (upstream #3264). Anything
/// else is answered `403` with the shell's notice. Without a login installed
/// this is a no-op: the bearer-only posture refuses these routes elsewhere,
/// and with authentication off nothing can be asked.
pub(crate) async fn require_system_scope(
    State(state): State<WebState>,
    request: Request,
    next: Next,
) -> Response {
    if state.login.is_none() || !is_administrative_path(request.uri().path()) {
        return next.run(request).await;
    }
    let permission = administrative_permission(request.method());
    let principal = request.extensions().get::<helios_auth::Principal>();
    let refusal = match principal {
        Some(principal) if principal.tenant_id().is_some_and(|t| !t.is_empty()) => {
            Some("auth-admin-tenant-bound")
        }
        Some(principal) if principal.scopes.has_system_scope(permission) => None,
        _ => Some("auth-admin-scope"),
    };
    let Some(notice) = refusal else {
        return next.run(request).await;
    };
    let locale = request
        .extensions()
        .get::<crate::i18n::RequestLocale>()
        .copied()
        .unwrap_or_default();
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        crate::i18n::I18n::new(locale).t(notice),
    )
        .into_response()
}

/// Stamped by [`require_session`] next to the identity-only principal when
/// the provider did not accept the session's access token. Such a session
/// carries no verified tenant claim, so nothing may be read for it from
/// process state under a tenant chosen on its behalf.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unverified;

/// Stamped by [`require_session`] next to [`Unverified`] when the provider
/// accepted the session's token but its tenant claim is malformed or names a
/// reserved tenant. The FHIR API refuses such a token, so the session is
/// bound to no tenant; the marker only selects the notice that says why.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RefusedTenantClaim;

/// The pages that render a tenant's figures from process state rather than
/// through a self-call the FHIR API authorizes: the Home dashboard and the
/// subscription inventory.
fn reads_tenant_state_directly(path: &str) -> bool {
    path == "/ui" || path == "/ui/subscriptions"
}

/// Middleware: a session whose token the provider did not accept is refused
/// the pages that read a tenant's state from the process, with `403` and the
/// shell's notice. Falling back to the server default tenant would show that
/// tenant's figures to a user whose token may be bound to another one, while
/// the API answers the same session `401`. Every other page still renders:
/// its data comes through self-calls the API refuses itself. A session whose
/// verified token carries a tenant claim the API refuses is held to the same
/// rule, with a notice naming the claim instead.
pub(crate) async fn refuse_unverified_tenant_reads(request: Request, next: Next) -> Response {
    if request.extensions().get::<Unverified>().is_none()
        || !reads_tenant_state_directly(request.uri().path())
    {
        return next.run(request).await;
    }
    let locale = request
        .extensions()
        .get::<crate::i18n::RequestLocale>()
        .copied()
        .unwrap_or_default();
    let notice = match request.extensions().get::<RefusedTenantClaim>() {
        Some(_) => "auth-tenant-claim-refused",
        None => "auth-unverified-session",
    };
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        crate::i18n::I18n::new(locale).t(notice),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct LoginQuery {
    #[serde(default)]
    next: Option<String>,
    /// Console sign-in: show the password form (break-glass) in any mode.
    #[serde(default)]
    local: Option<String>,
    /// Console sign-in: just signed out.
    #[serde(default)]
    signed_out: Option<String>,
}

/// `GET /ui/login` — with console sign-in, the sign-in page; otherwise
/// start the #1449 login and send the browser to the IdP.
pub(crate) async fn login(
    State(state): State<WebState>,
    locale: RequestLocale,
    console: Option<Extension<Arc<ConsoleAuth>>>,
    headers: HeaderMap,
    Query(query): Query<LoginQuery>,
) -> Response {
    if let Some(Extension(console)) = console {
        return console_login_page(&console, locale, &headers, query).await;
    }
    let Some(login) = state.login.as_ref() else {
        return not_configured();
    };
    let next = query.next.as_deref().unwrap_or("/ui");
    let (pending_id, authorize_url) = login.sessions.begin(next).await;
    tracing::info!(next = %next, "web login started; redirecting to the identity provider");
    let config = login.sessions.config();
    let mut response = Redirect::to(&authorize_url).into_response();
    append_cookie(
        &mut response,
        &cookie(
            config.pending_cookie(),
            &pending_id,
            Some(600),
            config.cookie_secure,
        ),
    );
    response
}

#[derive(Debug, Deserialize)]
pub(crate) struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

/// `GET /ui/callback` — the IdP sends the browser back here with the code.
pub(crate) async fn callback(
    State(state): State<WebState>,
    Query(query): Query<CallbackQuery>,
    request: Request,
) -> Response {
    if let Some(console) = request.extensions().get::<Arc<ConsoleAuth>>().cloned() {
        return console_callback(&console, query, request).await;
    }
    let Some(login) = state.login.as_ref() else {
        return not_configured();
    };
    let config = login.sessions.config();
    let secure = config.cookie_secure;
    let pending_cookie = config.pending_cookie();
    let locale = request
        .extensions()
        .get::<RequestLocale>()
        .copied()
        .unwrap_or_default();
    let headers = request.headers().clone();
    let login_failed = |status: StatusCode, detail: &str, secure: bool| {
        login_failed(
            status,
            Some(detail),
            pending_cookie,
            secure,
            locale,
            &headers,
        )
    };

    if let Some(error) = query.error {
        let detail = query.error_description.unwrap_or_default();
        return login_failed(
            StatusCode::BAD_REQUEST,
            &format!("the identity provider refused the login: {error} {detail}"),
            secure,
        );
    }
    let (Some(code), Some(state_param)) = (query.code, query.state) else {
        return login_failed(
            StatusCode::BAD_REQUEST,
            "the callback carried no code or state",
            secure,
        );
    };
    let Some(pending_id) = helios_auth::cookie_value(request.headers(), pending_cookie) else {
        return login_failed(
            StatusCode::BAD_REQUEST,
            "no login is pending in this browser — start again from /ui/login",
            secure,
        );
    };

    match login
        .sessions
        .complete(&pending_id, &state_param, &code)
        .await
    {
        Ok((session, next)) => {
            tracing::info!(
                subject = %session.principal.subject,
                user = %session.principal.display(),
                "web login completed"
            );
            let mut response = Redirect::to(&next).into_response();
            append_cookie(
                &mut response,
                &cookie(config.session_cookie(), &session.id, None, secure),
            );
            append_cookie(&mut response, &cookie(pending_cookie, "", Some(0), secure));
            response
        }
        Err(err) => callback_failed(&err, pending_cookie, secure, locale, &headers),
    }
}

/// The answer to a callback whose login could not be completed. A failure the
/// browser's own request caused (a stale or replayed pending login, a state
/// mismatch, a code the identity provider refused) is answered `400` with its
/// reason. An [`AuthError::InternalError`] is the server's side failing (the
/// login-session store, or the token endpoint out of reach): its text goes to
/// the server log only, and the browser gets `502` with a fixed sentence
/// (upstream #3351).
fn callback_failed(
    err: &AuthError,
    pending_cookie: &str,
    secure: bool,
    locale: RequestLocale,
    headers: &HeaderMap,
) -> Response {
    match err {
        AuthError::InternalError(detail) => {
            tracing::warn!(error = %detail, "web login could not be completed");
            let i18n = I18n::new(locale);
            let mut page = ConsoleMessagePage::new(
                i18n,
                Some(headers),
                "danger",
                i18n.t("console-login-failed-title"),
                i18n.t("auth-login-unavailable"),
            );
            page.back_href = Some("/ui/login".into());
            page.back_label = i18n.t("auth-try-again");
            let mut response = message_page(StatusCode::BAD_GATEWAY, page);
            append_cookie(&mut response, &cookie(pending_cookie, "", Some(0), secure));
            response
        }
        other => login_failed(
            StatusCode::BAD_REQUEST,
            Some(&other.to_string()),
            pending_cookie,
            secure,
            locale,
            headers,
        ),
    }
}

/// `POST /ui/logout` — end the session; then the IdP's session too, when it
/// offers RP-initiated logout.
pub(crate) async fn logout(State(state): State<WebState>, request: Request) -> Response {
    if let Some(console) = request.extensions().get::<Arc<ConsoleAuth>>().cloned() {
        return console_logout(&console, request.headers()).await;
    }
    let Some(login) = state.login.as_ref() else {
        return not_configured();
    };
    let secure = login.sessions.config().cookie_secure;
    let session_cookie = login.sessions.config().session_cookie();
    let session_id = helios_auth::cookie_value(request.headers(), session_cookie);
    let end_session = match session_id.as_deref() {
        Some(id) => login.sessions.logout(id).await,
        None => None,
    };

    let post_logout = format!("{}/ui", state.public_base_url.trim_end_matches('/'));
    let end_session_requested = end_session.is_some();
    let target = match end_session {
        Some((endpoint, id_token_hint)) => {
            let mut query = form_urlencoded::Serializer::new(String::new());
            query.append_pair("post_logout_redirect_uri", &post_logout);
            query.append_pair("client_id", &login.sessions.config().client_id);
            if let Some(hint) = id_token_hint {
                query.append_pair("id_token_hint", &hint);
            }
            let separator = if endpoint.contains('?') { '&' } else { '?' };
            format!("{endpoint}{separator}{}", query.finish())
        }
        None => "/ui/login".to_string(),
    };
    tracing::info!(
        idp_logout = end_session_requested,
        "web logout; session cleared"
    );
    let mut response = Redirect::to(&target).into_response();
    append_cookie(&mut response, &cookie(session_cookie, "", Some(0), secure));
    response
}

fn not_configured() -> Response {
    (
        StatusCode::NOT_FOUND,
        "interactive login is not configured on this server",
    )
        .into_response()
}

fn login_failed(
    status: StatusCode,
    detail: Option<&str>,
    pending_cookie: &str,
    secure: bool,
    locale: RequestLocale,
    headers: &HeaderMap,
) -> Response {
    let i18n = I18n::new(locale);
    let mut page = ConsoleMessagePage::new(
        i18n,
        Some(headers),
        "danger",
        i18n.t("console-login-failed-title"),
        i18n.t("auth-login-failed-text"),
    );
    page.detail = detail.map(str::to_string);
    page.back_href = Some("/ui/login".into());
    page.back_label = i18n.t("auth-try-again");
    let mut response = message_page(status, page);
    append_cookie(&mut response, &cookie(pending_cookie, "", Some(0), secure));
    response
}

/// A `Set-Cookie` value. `max_age` of `Some(0)` deletes the cookie; `None`
/// makes it a session cookie (cleared when the browser closes).
fn cookie(name: &str, value: &str, max_age: Option<u64>, secure: bool) -> String {
    let mut parts = vec![
        format!("{name}={value}"),
        "Path=/".to_string(),
        "HttpOnly".to_string(),
        "SameSite=Lax".to_string(),
    ];
    if secure {
        parts.push("Secure".to_string());
    }
    if let Some(max_age) = max_age {
        parts.push(format!("Max-Age={max_age}"));
    }
    parts.join("; ")
}

fn append_cookie(response: &mut Response, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
}

// ===========================================================================
// Console sign-in (FHIR server manager package P3, design §7)
//
// Installed when the server puts `Arc<ConsoleAuth>` in the request
// extensions (`crates/hfs/src/manager/console_auth.rs`). Then:
// * [`require_session`] runs the console gate on every `/ui` request;
// * `GET /ui/login` is the sign-in page (OIDC button, password form, or
//   both via `?local=1` for the break-glass administrator);
// * `POST /ui/login/local` signs in with a password, `GET /ui/login/oidc`
//   starts Authorization Code + PKCE, `GET /ui/callback` completes it;
// * `POST /ui/logout` ends the session (and the IdP session).
// Without the extension every handler here behaves as before.
// ===========================================================================

/// The console's own routes (sign-in, account, settings); merged into the
/// UI router by `lib.rs`. Each answers `404` without console sign-in.
pub(crate) fn console_routes() -> Router<WebState> {
    Router::new()
        .route("/ui/login/local", post(login_local_submit))
        .route("/ui/login/oidc", get(login_oidc))
        .route("/ui/console/denied", get(denied))
        .route("/ui/account", get(crate::account::page))
        .route(
            "/ui/account/password",
            get(crate::account::page).post(crate::account::change_password),
        )
        .route(
            "/ui/settings/auth",
            get(crate::console_settings::page).post(crate::console_settings::save),
        )
        .route(
            "/ui/settings/auth/test",
            post(crate::console_settings::test_sign_in),
        )
        .route(
            "/ui/settings/users",
            get(crate::console_users::page).post(crate::console_users::create),
        )
        .route(
            "/ui/settings/users/{id}",
            post(crate::console_users::update),
        )
        .route(
            "/ui/settings/users/{id}/reset-password",
            post(crate::console_users::reset_password),
        )
        .route(
            "/ui/settings/users/{id}/delete",
            post(crate::console_users::delete),
        )
        .route(
            "/ui/settings/sessions/{key}/revoke",
            post(crate::console_users::revoke_session),
        )
        .route(
            "/ui/settings/oidc-users",
            post(crate::console_users::create_oidc),
        )
        .route(
            "/ui/settings/oidc-users/{id}",
            post(crate::console_users::update_oidc),
        )
        .route(
            "/ui/settings/oidc-users/{id}/delete",
            post(crate::console_users::delete_oidc),
        )
        .route("/ui/settings/bindings", post(crate::console_users::bind))
        .route(
            "/ui/settings/bindings/delete",
            post(crate::console_users::unbind),
        )
}

/// `404` for a console route on a server without console sign-in.
pub(crate) fn console_not_installed() -> Response {
    (
        StatusCode::NOT_FOUND,
        "console sign-in is not enabled on this server",
    )
        .into_response()
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn redirect_with(location: &str, cookies: Vec<HeaderValue>) -> Response {
    let mut response = Redirect::to(location).into_response();
    for c in cookies {
        response.headers_mut().append(header::SET_COOKIE, c);
    }
    no_store(response)
}

/// The identity the rest of the UI sees for a console session: the
/// account menu (`SignedIn`), per-user settings (`Principal`), and the
/// direct-storage handlers' "is someone signed in" check (`SessionPrincipal`).
fn stamp_session(request: &mut Request, resolved: &Resolved) {
    let p = &resolved.principal;
    let session_principal = helios_auth::SessionPrincipal {
        subject: p.subject.clone(),
        issuer: CONSOLE_ISSUER.to_string(),
        name: Some(p.display_name.clone()),
        preferred_username: resolved
            .session
            .subject
            .strip_prefix("local:")
            .map(str::to_string),
        email: None,
        picture: None,
    };
    request.extensions_mut().insert(helios_auth::Principal {
        subject: p.subject.clone(),
        issuer: CONSOLE_ISSUER.to_string(),
        tenant_id: None,
        scopes: helios_auth::ScopeSet::empty(),
        jti: None,
        expires_at: Utc::now() + chrono::Duration::hours(1),
        custom_claims: serde_json::Map::new(),
        ..Default::default()
    });
    request.extensions_mut().insert(session_principal.clone());
    request.extensions_mut().insert(SignedIn(session_principal));
}

/// The console gate as the UI's outermost layer. Refusals that need a page
/// (role too low, CSRF) render the localized `GET /ui/console/denied` page
/// (a route matched before this layer cannot be re-routed, so the page is
/// served by a small router of its own behind the locale negotiation).
async fn console_gate(console: Arc<ConsoleAuth>, request: Request, next: Next) -> Response {
    let headers = request.headers().clone();
    let htmx = headers.contains_key("hx-request");
    match console_guard::gate(&console, request).await {
        GateOutcome::Pass(request, info) => {
            let mut request = *request;
            // A data request inherited from a page of an endpoint that does
            // not exist (scope::dispatch): never served on another endpoint.
            let missing = request
                .extensions()
                .get::<helios_admin_auth::console::access::MissingEndpoint>()
                .is_some()
                && matches!(
                    helios_admin_auth::console::access::classify(
                        request.method(),
                        request.uri().path()
                    ),
                    Some(helios_admin_auth::console::access::Rule::Data(_))
                );
            if missing {
                let principal = info.resolved.as_ref().map(|r| r.principal.clone());
                return denied_dispatch(
                    &console,
                    headers,
                    "kind=notfound",
                    principal,
                    info.resolved,
                    htmx,
                )
                .await;
            }
            if let Some(resolved) = &info.resolved {
                stamp_session(&mut request, resolved);
            }
            next.run(request).await
        }
        GateOutcome::Forbidden { principal, need } => {
            let query = format!("kind=role&need={need}");
            let resolved = console.resolve(&headers).await;
            denied_dispatch(&console, headers, &query, Some(principal), resolved, htmx).await
        }
        // An endpoint this user holds no role on: the page an unknown
        // endpoint gets, so nothing tells the two apart.
        GateOutcome::NotFound { principal, .. } => {
            let resolved = console.resolve(&headers).await;
            denied_dispatch(
                &console,
                headers,
                "kind=notfound",
                Some(principal),
                resolved,
                htmx,
            )
            .await
        }
        GateOutcome::Csrf(_) => {
            let resolved = console.resolve(&headers).await;
            let principal = resolved.as_ref().map(|r| r.principal.clone());
            denied_dispatch(&console, headers, "kind=csrf", principal, resolved, htmx).await
        }
        other => other.into_plain_response(),
    }
}

async fn denied_dispatch(
    console: &Arc<ConsoleAuth>,
    headers: HeaderMap,
    query: &str,
    principal: Option<ConsolePrincipal>,
    resolved: Option<Resolved>,
    htmx: bool,
) -> Response {
    let status = if query == "kind=notfound" {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::FORBIDDEN
    };
    if htmx && status == StatusCode::NOT_FOUND {
        // Nothing to show in place of a fragment of a missing endpoint.
        return no_store(StatusCode::NOT_FOUND.into_response());
    }
    if htmx {
        // A fragment request cannot show a page; tell htmx to go there.
        let mut r = StatusCode::FORBIDDEN.into_response();
        if let Ok(v) = HeaderValue::from_str(&format!("/ui/console/denied?{query}")) {
            r.headers_mut().insert("hx-redirect", v);
        }
        return no_store(r);
    }
    let mut request = Request::builder()
        .method(axum::http::Method::GET)
        .uri(format!("/ui/console/denied?{query}"))
        .body(axum::body::Body::empty())
        .expect("static request parts");
    let keep = [
        header::HOST,
        header::COOKIE,
        header::ACCEPT_LANGUAGE,
        header::USER_AGENT,
    ];
    for name in keep {
        if let Some(v) = headers.get(&name) {
            request.headers_mut().insert(name, v.clone());
        }
    }
    request.extensions_mut().insert(console.clone());
    if let Some(p) = principal {
        request.extensions_mut().insert(p);
    }
    if let Some(r) = resolved {
        request
            .extensions_mut()
            .insert(console_guard::CsrfToken(r.session.csrf.clone()));
        stamp_session(&mut request, &r);
        request.extensions_mut().insert(r);
    }
    let page = Router::new()
        .route("/ui/console/denied", get(denied))
        .layer(axum::middleware::from_fn(crate::i18n::negotiate_locale));
    let mut response = match tower::ServiceExt::oneshot(page, request).await {
        Ok(r) => r,
        Err(never) => match never {},
    };
    *response.status_mut() = status;
    no_store(response)
}

/// Sign-in, "not allowed", failure and sign-out messages, on the standalone
/// frame (`templates/pages/console-message.html`).
#[derive(Template)]
#[template(path = "pages/console-message.html")]
pub(crate) struct ConsoleMessagePage {
    pub(crate) i18n: I18n,
    pub(crate) auth: AuthShell,
    /// Icon and accent: `lock` (access), `warn`, `danger` (failure),
    /// `signout`.
    pub(crate) tone: &'static str,
    pub(crate) title: String,
    pub(crate) text: String,
    /// A second, smaller paragraph (what to do next).
    pub(crate) hint: Option<String>,
    /// Technical detail, folded (an IdP error, …).
    pub(crate) detail: Option<String>,
    pub(crate) back_href: Option<String>,
    pub(crate) back_label: String,
    pub(crate) show_sign_out: bool,
    /// Sign out is the page's main action (the sign-out confirmation).
    pub(crate) sign_out_primary: bool,
    pub(crate) csrf_html: String,
    pub(crate) end_session_href: Option<String>,
}

impl ConsoleMessagePage {
    /// A message page with no actions yet.
    pub(crate) fn new(
        i18n: I18n,
        headers: Option<&HeaderMap>,
        tone: &'static str,
        title: String,
        text: String,
    ) -> Self {
        Self {
            auth: AuthShell::new(&i18n, headers, ""),
            tone,
            title,
            text,
            hint: None,
            detail: None,
            back_href: None,
            back_label: i18n.t("console-back"),
            show_sign_out: false,
            sign_out_primary: false,
            csrf_html: String::new(),
            end_session_href: None,
            i18n,
        }
    }
}

pub(crate) fn message_page(status: StatusCode, page: ConsoleMessagePage) -> Response {
    let mut response = crate::render(page);
    if response.status() == StatusCode::OK {
        *response.status_mut() = status;
    }
    no_store(response)
}

#[derive(Debug, Deserialize)]
pub(crate) struct DeniedQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    need: Option<String>,
}

/// `GET /ui/console/denied` — what the gate's refusals render.
async fn denied(
    locale: RequestLocale,
    csrf: CsrfField,
    headers: HeaderMap,
    resolved: Option<Extension<Resolved>>,
    Query(q): Query<DeniedQuery>,
) -> Response {
    let i18n = I18n::new(locale);
    let mut status = StatusCode::FORBIDDEN;
    let mut page = match q.kind.as_deref() {
        Some("notfound") => {
            status = StatusCode::NOT_FOUND;
            let mut p = ConsoleMessagePage::new(
                i18n,
                Some(&headers),
                "warn",
                i18n.t("console-notfound-title"),
                i18n.t("console-notfound-text"),
            );
            p.back_label = i18n.t("auth-back-to-console");
            p
        }
        Some("csrf") => {
            let mut p = ConsoleMessagePage::new(
                i18n,
                Some(&headers),
                "warn",
                i18n.t("console-csrf-title"),
                i18n.t("console-csrf-text"),
            );
            p.back_label = i18n.t("auth-back-to-console");
            p
        }
        _ => {
            let mut p = ConsoleMessagePage::new(
                i18n,
                Some(&headers),
                "lock",
                i18n.t("console-forbidden-title"),
                // Opened directly (no refused page behind it): a neutral
                // line instead of a role demand the reader may already
                // meet (G1-38).
                match q.need {
                    // Only the known role names are looked up (the query is
                    // the visitor's to edit); anything else reads neutrally.
                    Some(need)
                        if [
                            "user",
                            "auditor",
                            "system-admin",
                            "viewer",
                            "editor",
                            "admin",
                        ]
                        .contains(&need.as_str()) =>
                    {
                        // `admin` is the server (endpoint) administrator,
                        // not the system administrator: say so.
                        let label = if need == "admin" {
                            i18n.t("mgr-role-server-admin")
                        } else {
                            i18n.t(&format!("mgr-role-{need}"))
                        };
                        i18n.t_arg("console-forbidden-text", "role", label)
                    }
                    _ => i18n.t("console-forbidden-direct"),
                },
            );
            p.hint = resolved.as_ref().map(|r| {
                i18n.t_arg2(
                    "auth-signed-in-as",
                    "user",
                    r.principal.display_name.clone(),
                    "role",
                    i18n.t(&format!("mgr-role-{}", r.principal.role.as_str())),
                )
            });
            p.back_label = i18n.t("auth-back-to-console");
            p
        }
    };
    page.back_href = Some("/ui".into());
    page.show_sign_out = resolved.is_some();
    page.csrf_html = csrf.html();
    message_page(status, page)
}

/// `GET /ui/logout` — the sign-out confirmation (a sign-out is a `POST`;
/// a typed or bookmarked `/ui/logout` lands here instead of a bare 405).
pub(crate) async fn logout_confirm(
    locale: RequestLocale,
    csrf: CsrfField,
    headers: HeaderMap,
    resolved: Option<Extension<Resolved>>,
    signed_in: Option<Extension<SignedIn>>,
) -> Response {
    let i18n = I18n::new(locale);
    let who = resolved
        .as_ref()
        .map(|r| r.principal.display_name.clone())
        .or_else(|| signed_in.as_ref().map(|s| s.0.0.display().to_string()));
    let Some(who) = who else {
        // Nobody to sign out: the sign-in page.
        return no_store(Redirect::to("/ui/login").into_response());
    };
    let mut page = ConsoleMessagePage::new(
        i18n,
        Some(&headers),
        "signout",
        i18n.t("auth-signout-title"),
        i18n.t_arg("auth-signout-text", "user", who),
    );
    page.back_href = Some("/ui".into());
    page.back_label = i18n.t("auth-cancel");
    page.show_sign_out = true;
    page.sign_out_primary = true;
    page.csrf_html = csrf.html();
    message_page(StatusCode::OK, page)
}

/// The console sign-in page.
#[derive(Template)]
#[template(path = "pages/login.html")]
struct ConsoleLoginPage {
    i18n: I18n,
    auth: AuthShell,
    heading: String,
    lede: String,
    notice: Option<Banner>,
    error: Option<Banner>,
    /// The error concerns the credentials (marks both fields invalid).
    field_error: bool,
    show_idp: bool,
    idp_href: String,
    /// Host of the OIDC issuer, shown under the button ("via …").
    idp_host: String,
    show_form: bool,
    next: String,
    user: String,
    show_break_glass_link: bool,
    break_glass_href: String,
    show_idp_link: bool,
    idp_page_href: String,
}

fn query_pair(key: &str, value: &str) -> String {
    form_urlencoded::Serializer::new(String::new())
        .append_pair(key, value)
        .finish()
}

struct LoginView<'h> {
    local: bool,
    next: String,
    user: String,
    notice: Option<Banner>,
    error: Option<Banner>,
    field_error: bool,
    headers: Option<&'h HeaderMap>,
}

/// Host of an issuer URL, for the "via …" line under the SSO button.
fn issuer_host(issuer: &str) -> String {
    reqwest::Url::parse(issuer)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// Renders the sign-in page for the current mode, or `None` when there is
/// nothing to sign in to (mode none with an anonymous role, no `?local=1`).
fn login_view(console: &ConsoleAuth, i18n: I18n, v: LoginView<'_>) -> Option<ConsoleLoginPage> {
    let mode = console.mode();
    let bg = console.break_glass_available();
    let (show_idp, show_form, lede) = match mode {
        ConsoleAuthMode::Oidc if !v.local => (true, false, "console-login-lede-oidc"),
        ConsoleAuthMode::Local => (false, true, "console-login-lede-local"),
        ConsoleAuthMode::None if !v.local && console.anonymous().is_some() => return None,
        _ => (false, true, "console-login-lede-break-glass"),
    };
    let heading = if lede == "console-login-lede-break-glass" {
        i18n.t("admin-login-title")
    } else {
        i18n.t("console-login-title")
    };
    let next_q = query_pair("next", &v.next);
    let mut error = v.error;
    if show_form && !bg && mode != ConsoleAuthMode::Local && error.is_none() {
        error = Some(Banner::warn(i18n.t_arg(
            "admin-login-locked",
            "var",
            "HFS_ADMIN_PASSWORD",
        )));
    }
    let idp_host = console
        .settings()
        .oidc
        .as_ref()
        .map(|o| issuer_host(&o.issuer))
        .unwrap_or_default();
    let lang_suffix = format!("&{next_q}{}", if v.local { "&local=1" } else { "" });
    Some(ConsoleLoginPage {
        auth: AuthShell::new(&i18n, v.headers, &lang_suffix),
        heading,
        lede: i18n.t(lede),
        notice: v.notice,
        error,
        field_error: v.field_error,
        show_idp,
        idp_href: format!("/ui/login/oidc?{next_q}"),
        idp_host,
        show_form: show_form && (bg || mode == ConsoleAuthMode::Local),
        next: v.next,
        user: v.user,
        show_break_glass_link: show_idp && bg,
        break_glass_href: format!("/ui/login?local=1&{next_q}"),
        show_idp_link: mode == ConsoleAuthMode::Oidc && v.local,
        idp_page_href: format!("/ui/login?{next_q}"),
        i18n,
    })
}

async fn console_login_page(
    console: &ConsoleAuth,
    locale: RequestLocale,
    headers: &HeaderMap,
    query: LoginQuery,
) -> Response {
    console.refresh_if_stale().await;
    let next = helios_admin_auth::safe_next(query.next.as_deref(), "/ui", "/ui");
    let signed_out = query.signed_out.is_some();
    if !signed_out && console.resolve(headers).await.is_some() {
        return no_store(Redirect::to(&next).into_response());
    }
    let i18n = I18n::new(locale);
    // A console session cookie that no longer resolves: the session expired
    // (idle / absolute lifetime) or was ended elsewhere — say so, instead of
    // a bare sign-in form that looks like nothing happened.
    let expired = !signed_out && helios_admin_auth::console::session_cookie(headers).is_some();
    let notice = if signed_out {
        Some(Banner::ok(i18n.t("console-login-signed-out")))
    } else if expired {
        Some(Banner::info(i18n.t("auth-session-expired")))
    } else {
        None
    };
    let view = LoginView {
        local: query.local.is_some(),
        next: next.clone(),
        user: String::new(),
        notice,
        error: None,
        field_error: false,
        headers: Some(headers),
    };
    match login_view(console, i18n, view) {
        Some(page) => no_store(crate::render(page)),
        None => no_store(Redirect::to(&next).into_response()),
    }
}

/// `POST /ui/login/local` (form: `username`, `password`, `next`).
pub(crate) async fn login_local_submit(
    locale: RequestLocale,
    console: Option<Extension<Arc<ConsoleAuth>>>,
    connect: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let Some(Extension(console)) = console else {
        return console_not_installed();
    };
    let mut user = String::new();
    let mut password = String::new();
    let mut next = None;
    for (key, value) in form_urlencoded::parse(&body) {
        match key.as_ref() {
            "username" => user = value.into_owned(),
            "password" => password = value.into_owned(),
            "next" => next = Some(value.into_owned()),
            _ => {}
        }
    }
    let next = helios_admin_auth::safe_next(next.as_deref(), "/ui", "/ui");
    let peer = connect.map(|c| c.0.0.ip());
    let i18n = I18n::new(locale);
    let failed = |status: StatusCode, error: Banner, field_error: bool| {
        let view = LoginView {
            local: true,
            next: next.clone(),
            user: user.clone(),
            notice: None,
            error: Some(error),
            field_error,
            headers: Some(&headers),
        };
        let page = login_view(&console, i18n, view)
            .map(crate::render)
            .unwrap_or_else(|| status.into_response());
        let mut response = no_store(page);
        *response.status_mut() = status;
        response
    };
    match console
        .login_password(&headers, peer, user.trim(), &password)
        .await
    {
        LoginResult::Success {
            cookies,
            must_change_password,
        } => {
            let target = if must_change_password {
                console_guard::CHANGE_PASSWORD_PATH.to_string()
            } else {
                next.clone()
            };
            redirect_with(&target, cookies)
        }
        LoginResult::Invalid => failed(
            StatusCode::UNAUTHORIZED,
            Banner::danger(i18n.t("admin-login-invalid")),
            true,
        ),
        LoginResult::RateLimited(left) => {
            let minutes = left.as_secs().div_ceil(60).max(1);
            let mut response = failed(
                StatusCode::TOO_MANY_REQUESTS,
                Banner::warn(i18n.t_arg("admin-login-throttled", "minutes", minutes)),
                false,
            );
            if let Ok(v) = HeaderValue::from_str(&left.as_secs().max(1).to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, v);
            }
            response
        }
        LoginResult::CrossOrigin => failed(
            StatusCode::FORBIDDEN,
            Banner::warn(i18n.t("admin-login-cross-site")),
            false,
        ),
        LoginResult::Unavailable(detail) => failed(
            StatusCode::SERVICE_UNAVAILABLE,
            Banner::danger(i18n.t_arg("console-error-unavailable", "detail", detail)),
            false,
        ),
    }
}

/// `GET /ui/login/oidc?next=` — start an OIDC sign-in.
async fn login_oidc(
    locale: RequestLocale,
    console: Option<Extension<Arc<ConsoleAuth>>>,
    headers: HeaderMap,
    Query(query): Query<LoginQuery>,
) -> Response {
    let Some(Extension(console)) = console else {
        return console_not_installed();
    };
    let next = helios_admin_auth::safe_next(query.next.as_deref(), "/ui", "/ui");
    match console.begin_oidc(&headers, &next, None).await {
        Ok((cookie, url)) => redirect_with(&url, vec![cookie]),
        Err(reason) => {
            tracing::warn!(error = %reason, "console OIDC sign-in could not start");
            let i18n = I18n::new(locale);
            let view = LoginView {
                local: true,
                next,
                user: String::new(),
                notice: None,
                error: Some(
                    Banner::danger(i18n.t("auth-sso-unavailable")).with_detail(reason.to_string()),
                ),
                field_error: false,
                headers: Some(&headers),
            };
            match login_view(&console, i18n, view) {
                Some(page) => {
                    let mut r = no_store(crate::render(page));
                    *r.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
                    r
                }
                None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            }
        }
    }
}

async fn console_callback(
    console: &ConsoleAuth,
    query: CallbackQuery,
    request: Request,
) -> Response {
    let locale = request
        .extensions()
        .get::<RequestLocale>()
        .copied()
        .unwrap_or_default();
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let i18n = I18n::new(locale);
    let outcome = console
        .complete_oidc(
            request.headers(),
            peer,
            query.code.as_deref(),
            query.state.as_deref(),
            query.error.as_deref(),
        )
        .await;
    match outcome {
        OidcOutcome::Success { cookies, next } => redirect_with(&next, cookies),
        OidcOutcome::Tested {
            role,
            display,
            cookies,
        } => {
            let q = form_urlencoded::Serializer::new(String::new())
                .append_pair("tested", if role.is_some() { "ok" } else { "norole" })
                .append_pair("user", &display)
                .append_pair("role", role.map(|r| r.as_str()).unwrap_or(""))
                .finish();
            redirect_with(&format!("/ui/settings/auth?{q}"), cookies)
        }
        OidcOutcome::NoAccess {
            display,
            cookies,
            end_session,
        } => {
            let page = no_access_page(i18n, request.headers(), display, end_session);
            let mut r = message_page(StatusCode::FORBIDDEN, page);
            for c in cookies {
                r.headers_mut().append(header::SET_COOKIE, c);
            }
            r
        }
        OidcOutcome::Failed(detail) => {
            tracing::warn!(error = %detail, "console OIDC sign-in failed");
            let mut page = ConsoleMessagePage::new(
                i18n,
                Some(request.headers()),
                "danger",
                i18n.t("console-login-failed-title"),
                i18n.t("auth-login-failed-text"),
            );
            page.detail = Some(detail);
            page.back_href = Some("/ui/login".into());
            page.back_label = i18n.t("auth-try-again");
            message_page(StatusCode::BAD_REQUEST, page)
        }
        // The server's side failed: its text stays in the log, the browser
        // gets a fixed sentence and 502 (upstream #3351).
        OidcOutcome::Unavailable(detail) => {
            tracing::warn!(error = %detail, "console OIDC sign-in could not be completed");
            let mut page = ConsoleMessagePage::new(
                i18n,
                Some(request.headers()),
                "danger",
                i18n.t("console-login-failed-title"),
                i18n.t("auth-login-unavailable"),
            );
            page.back_href = Some("/ui/login".into());
            page.back_label = i18n.t("auth-try-again");
            message_page(StatusCode::BAD_GATEWAY, page)
        }
    }
}

/// "No access to this console": an OIDC sign-in that maps to no role.
fn no_access_page(
    i18n: I18n,
    headers: &HeaderMap,
    display: String,
    end_session: Option<String>,
) -> ConsoleMessagePage {
    let mut page = ConsoleMessagePage::new(
        i18n,
        Some(headers),
        "lock",
        i18n.t("console-noaccess-title"),
        i18n.t_arg("console-noaccess-text", "user", display),
    );
    page.hint = Some(i18n.t("auth-noaccess-hint"));
    page.end_session_href = end_session;
    page.back_href = Some("/ui/login".into());
    page.back_label = i18n.t("auth-use-other-account");
    page
}

/// Console sign-out (same-site posts only).
pub(crate) async fn console_logout(console: &ConsoleAuth, headers: &HeaderMap) -> Response {
    if !console.same_origin(headers) {
        return (StatusCode::FORBIDDEN, "cross-site request refused").into_response();
    }
    let out = console.logout(headers).await;
    redirect_with(&out.location, out.cookies)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_paths_bypass_the_session_gate() {
        assert!(is_open_path("/ui/login"));
        assert!(is_open_path("/ui/callback"));
        assert!(is_open_path("/ui/logout"));
        assert!(is_open_path("/ui/assets/app.css"));
        assert!(!is_open_path("/ui"));
        assert!(!is_open_path("/ui/resources"));
    }

    #[test]
    fn session_cookie_is_httponly_lax_and_secure_by_default() {
        let c = cookie(helios_auth::HOST_SESSION_COOKIE, "abc", None, true);
        assert_eq!(
            c,
            "__Host-hfs_session=abc; Path=/; HttpOnly; SameSite=Lax; Secure"
        );
        assert!(!c.contains("Domain"));
        let dev = cookie(helios_auth::SESSION_COOKIE, "abc", None, false);
        assert_eq!(dev, "hfs_session=abc; Path=/; HttpOnly; SameSite=Lax");
        let cleared = cookie(helios_auth::HOST_SESSION_COOKIE, "", Some(0), true);
        assert!(cleared.ends_with("Max-Age=0"));
    }

    async fn body_text(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    /// Upstream #3351: a server-side failure of the callback is a `502` with
    /// a fixed sentence; the error text stays in the log.
    #[tokio::test]
    async fn an_internal_failure_is_answered_502_without_its_text() {
        let err = AuthError::InternalError(
            "read pending login: S3 error (HTTP 500, code=InternalError): bucket hfs-sessions at 10.0.0.7:9000".to_string(),
        );
        let response = callback_failed(
            &err,
            helios_auth::HOST_PENDING_COOKIE,
            true,
            RequestLocale::default(),
            &HeaderMap::new(),
        );
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let cleared = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .any(|c| c.to_str().unwrap().starts_with("__Host-hfs_login=;"));
        assert!(cleared, "the pending cookie is cleared");
        let body = body_text(response).await;
        for leaked in [
            "S3",
            "10.0.0.7",
            "hfs-sessions",
            "pending login",
            "Internal auth error",
        ] {
            assert!(!body.contains(leaked), "{leaked} in {body}");
        }
    }

    #[tokio::test]
    async fn a_failure_of_the_request_keeps_its_reason_and_400() {
        let err = AuthError::ValidationError("state mismatch".to_string());
        let response = callback_failed(
            &err,
            helios_auth::HOST_PENDING_COOKIE,
            true,
            RequestLocale::default(),
            &HeaderMap::new(),
        );
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_text(response).await;
        assert!(body.contains("state mismatch"), "{body}");
    }
}

/// The `Authorization` value a self-call made on this request's behalf should
/// carry when the browser sent none of its own: the signed-in user's session
/// bearer (issue #1480). Resolved through the same `access_token` path the
/// REST middleware uses — a token about to lapse is refreshed, a session whose
/// refresh is dead is dropped — so a page's server-side call runs with exactly
/// the credential its browser-side calls run with. `None` when no login is
/// installed or the request carries no valid session; a data self-call then
/// carries no credential at all, and only the conformance reads fall back to
/// the process's outbound service credential (#2692).
pub(crate) async fn session_authorization(
    state: &WebState,
    headers: &axum::http::HeaderMap,
) -> Option<String> {
    let login = state.login.as_ref()?;
    let id = helios_auth::cookie_value(headers, login.sessions.config().session_cookie())?;
    match login.sessions.access_token(&id).await {
        AccessOutcome::Token(token) => Some(format!("Bearer {token}")),
        AccessOutcome::NoSession => None,
    }
}

/// A [`crate::Caller`] for this request: the browser's own `Authorization`
/// when it sent one, else the signed-in session's bearer (#1480), else none —
/// in which case the `$sql-export` self-call carries no credential (#2692),
/// never the outbound service credential. The `$sql-export` self-calls run
/// as the user who clicked.
pub(crate) async fn caller_for(
    state: &WebState,
    headers: &axum::http::HeaderMap,
    tenant: &str,
) -> crate::Caller {
    let mut caller = crate::Caller::from_request(headers, tenant);
    if caller.authorization.is_none() {
        caller.authorization = session_authorization(state, headers).await;
    }
    caller
}

/// The credential a page's own server-side self-call carries under the
/// interactive login (#1480): the browser's `Authorization` when it sent one,
/// else the signed-in session's bearer, else nothing (#2692).
#[cfg(test)]
mod selfcall_tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use axum::http::{HeaderMap, HeaderValue, header};
    use helios_auth::{LoginConfig, Session, SessionPrincipal, SessionStore};

    use super::*;

    const TOKEN: &str = "access-token-1";

    fn store() -> Arc<SessionStore> {
        let store = Arc::new(SessionStore::new(LoginConfig {
            client_id: "hfs-web".to_string(),
            client_secret: None,
            redirect_uri: "http://localhost:8080/ui/callback".to_string(),
            scopes: "openid".to_string(),
            authorization_endpoint: "https://idp.example.com/auth".to_string(),
            token_endpoint: "https://idp.example.com/token".to_string(),
            end_session_endpoint: None,
            cookie_secure: true,
        }));
        store.insert(Session {
            id: "sess-1".to_string(),
            principal: SessionPrincipal {
                subject: "demo-sub".to_string(),
                issuer: "https://idp.example.com".to_string(),
                name: Some("Demo User".to_string()),
                preferred_username: None,
                email: None,
                picture: None,
            },
            access_token: TOKEN.to_string(),
            access_expires_at: Instant::now() + Duration::from_secs(300),
            refresh_token: None,
            id_token: None,
            last_seen: Instant::now(),
            created_at: Utc::now(),
        });
        store
    }

    /// A real `WebState`, with or without a login installed.
    fn web_state(sessions: Option<Arc<SessionStore>>) -> WebState {
        let source: Arc<dyn crate::ConformanceSource> = Arc::new(
            crate::StaticConformanceSource::from_data_dir(std::path::Path::new("../../data")),
        );
        WebState {
            version: "9.9.9",
            sp_catalog: Arc::new(crate::search_params::SpCatalog::new(source.clone())),
            nl: Arc::new(crate::NlSearch::default()),
            compartments: Arc::new(crate::compartments::CompartmentCatalog::new(source.clone())),
            conformance: source,
            tenants: None,
            tenant_inventory: None,
            provisioning: Default::default(),
            data_dir: None,
            public_base_url: "http://localhost:8080".to_string(),
            self_base_url: "http://localhost:8080".to_string(),
            tenant_path_routing: false,
            fhir_version: helios_fhir::FhirVersion::R4,
            default_tenant: "default".to_string(),
            terminology: None,
            terminology_public_url: None,
            settings: None,
            bulk_provider: None,
            write_observer: None,
            patient_name_search: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            login: sessions.map(|sessions| {
                Arc::new(LoginRuntime {
                    sessions,
                    provider: Arc::new(NoScopes),
                })
            }),
            admin_gate: helios_admin_auth::AdminGate::Open,
            manager: None,
        }
    }

    /// A validator that accepts every bearer as an identity with no scopes.
    struct NoScopes;

    #[async_trait::async_trait]
    impl helios_auth::AuthProvider for NoScopes {
        async fn authenticate(
            &self,
            _authorization_header: &str,
        ) -> Result<helios_auth::Principal, helios_auth::AuthError> {
            Ok(helios_auth::Principal::default())
        }

        fn name(&self) -> &str {
            "no-scopes"
        }
    }

    fn cookie(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[tokio::test]
    async fn session_authorization_is_the_session_bearer_only_for_a_valid_cookie() {
        let state = web_state(Some(store()));
        assert_eq!(
            session_authorization(&state, &cookie("hfs_lang=es; __Host-hfs_session=sess-1")).await,
            Some(format!("Bearer {TOKEN}"))
        );
        assert_eq!(session_authorization(&state, &HeaderMap::new()).await, None);
        assert_eq!(
            session_authorization(&state, &cookie("__Host-hfs_session=nope")).await,
            None
        );
        // No login installed: the cookie means nothing.
        let no_login = web_state(None);
        assert_eq!(
            session_authorization(&no_login, &cookie("__Host-hfs_session=sess-1")).await,
            None
        );
    }

    #[tokio::test]
    async fn caller_for_prefers_the_browser_header_then_the_session_then_nothing() {
        let state = web_state(Some(store()));

        let mut both = cookie("__Host-hfs_session=sess-1");
        both.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer browser-token"),
        );
        let caller = caller_for(&state, &both, "clinic-a").await;
        assert_eq!(
            caller.authorization.as_deref(),
            Some("Bearer browser-token")
        );
        assert_eq!(caller.tenant, "clinic-a");

        let caller = caller_for(&state, &cookie("__Host-hfs_session=sess-1"), "clinic-a").await;
        assert_eq!(
            caller.authorization.as_deref(),
            Some(format!("Bearer {TOKEN}").as_str())
        );

        let caller = caller_for(&state, &HeaderMap::new(), "clinic-a").await;
        assert_eq!(caller.authorization, None);
    }

    async fn built_headers(state: &WebState, headers: &HeaderMap) -> reqwest::header::HeaderMap {
        let request = reqwest::Client::new().get("http://127.0.0.1:1/Patient/$export");
        crate::bulk_export::forward_identity(state, request, headers, "clinic-a", "aud")
            .await
            .expect("credential resolved")
            .build()
            .expect("request builds")
            .headers()
            .clone()
    }

    #[tokio::test]
    async fn forward_identity_runs_the_self_call_as_the_signed_in_user() {
        let state = web_state(Some(store()));

        // Session cookie, no browser header: the session's bearer goes on.
        let sent = built_headers(&state, &cookie("__Host-hfs_session=sess-1")).await;
        assert_eq!(
            sent.get("authorization").and_then(|v| v.to_str().ok()),
            Some(format!("Bearer {TOKEN}").as_str())
        );
        assert_eq!(
            sent.get("x-tenant-id").and_then(|v| v.to_str().ok()),
            Some("clinic-a")
        );

        // The browser's own header still wins, verbatim.
        let mut both = cookie("__Host-hfs_session=sess-1");
        both.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer browser-token"),
        );
        let sent = built_headers(&state, &both).await;
        assert_eq!(
            sent.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer browser-token")
        );

        // No session: nothing goes on.
        let sent = built_headers(&state, &HeaderMap::new()).await;
        assert!(sent.get("authorization").is_none());
    }

    /// #2692: a caller that brought no credential sends nothing on a data
    /// self-call (`$export`, its manifest and files, the Patient/Group
    /// lookups, `$bulk-submit`). `WebState` holds no outbound service
    /// credential at all — only the conformance source does — so there is
    /// nothing for these self-calls to fall back to.
    #[tokio::test]
    async fn forward_identity_sends_nothing_for_an_anonymous_caller() {
        let state = web_state(None);
        let sent = built_headers(&state, &HeaderMap::new()).await;
        assert!(
            sent.get("authorization").is_none(),
            "anonymous self-call carried {:?}",
            sent.get("authorization")
        );

        // The browser's own credential still rides, unchanged.
        let mut own = HeaderMap::new();
        own.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer browser-token"),
        );
        let sent = built_headers(&state, &own).await;
        assert_eq!(
            sent.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer browser-token")
        );
    }

    async fn import_headers(
        state: &WebState,
        submission: &crate::bulk_import::Submission,
        headers: &HeaderMap,
    ) -> reqwest::header::HeaderMap {
        let request = reqwest::Client::new().post("http://localhost:8080/$bulk-submit");
        crate::bulk_import::authorize_self_call(state, submission, headers, request, "aud")
            .await
            .expect("credential resolved")
            .build()
            .expect("request builds")
            .headers()
            .clone()
    }

    #[tokio::test]
    async fn the_import_page_submits_to_this_server_as_the_signed_in_user_too() {
        let state = web_state(Some(store()));
        let to_self = crate::bulk_import::Submission {
            auth: "none".to_string(),
            recipient_base_url: "http://localhost:8080".to_string(),
            ..Default::default()
        };

        // Same order as every other page: the session's bearer goes on.
        let sent = import_headers(&state, &to_self, &cookie("__Host-hfs_session=sess-1")).await;
        assert_eq!(
            sent.get("authorization").and_then(|v| v.to_str().ok()),
            Some(format!("Bearer {TOKEN}").as_str())
        );

        // The browser's own header still wins.
        let mut both = cookie("__Host-hfs_session=sess-1");
        both.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer browser-token"),
        );
        let sent = import_headers(&state, &to_self, &both).await;
        assert_eq!(
            sent.get("authorization").and_then(|v| v.to_str().ok()),
            Some("Bearer browser-token")
        );

        // Another server never sees this server's user or service token.
        let elsewhere = crate::bulk_import::Submission {
            auth: "none".to_string(),
            recipient_base_url: "https://recipient.example".to_string(),
            ..Default::default()
        };
        let sent = import_headers(&state, &elsewhere, &cookie("__Host-hfs_session=sess-1")).await;
        assert!(sent.get("authorization").is_none());
    }
}

/// Console sign-in through the real UI router (`crate::mount`): sign-in
/// pages per mode, the role gate over **every** `/ui` route of `lib.rs` in
/// each mode for anonymous/viewer/editor/admin, CSRF on the settings forms,
/// account/settings pages, and the en/zh-Hant catalogs.
#[cfg(test)]
mod console_tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode, header};
    use helios_admin_auth::console::access::{Requirement, requirement};
    use helios_admin_auth::console::testing::{env, runtime, session};
    use helios_admin_auth::console::{ConsoleAuth, ConsoleOptions, NewUser};
    use helios_endpoints::console::{ConsoleVia, SystemRole};
    use tower::ServiceExt;

    const BG: &str = "break-glass-password-1";
    const ORIGIN: &str = "http://hfs.test";

    fn opts() -> ConsoleOptions {
        ConsoleOptions {
            public_base_url: ORIGIN.into(),
            recheck: std::time::Duration::from_secs(0),
            cookie_secure: helios_admin_auth::CookieSecure::Never,
            ..Default::default()
        }
    }

    fn app(console: Arc<ConsoleAuth>) -> Router {
        crate::mount(
            Router::new(),
            "9.9.9",
            None,
            crate::NlSearch::default(),
            None,
            None,
            "default".into(),
            // Self-calls fail fast instead of resolving a test host.
            "http://127.0.0.1:1".into(),
            Arc::new(helios_auth::outbound::NoOpOutboundAuthProvider),
            helios_fhir::FhirVersion::R4,
            None,
            ORIGIN.into(),
            None,
        )
        .layer(axum::Extension(console))
    }

    struct Reply {
        status: StatusCode,
        location: String,
        cookies: Vec<String>,
        body: String,
    }

    async fn call(
        app: &Router,
        method: Method,
        path: &str,
        cookie: &str,
        csrf: &str,
        form: Option<&str>,
    ) -> Reply {
        let mut b = Request::builder()
            .method(method.clone())
            .uri(path)
            .header(header::HOST, "hfs.test");
        if !cookie.is_empty() {
            b = b.header(header::COOKIE, cookie);
        }
        if method != Method::GET {
            b = b.header(header::ORIGIN, ORIGIN);
            if !csrf.is_empty() {
                b = b.header("x-csrf-token", csrf);
            }
        }
        let req = match form {
            Some(f) => b
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(f.to_string()))
                .unwrap(),
            None => b.body(Body::empty()).unwrap(),
        };
        let r = app.clone().oneshot(req).await.unwrap();
        let status = r.status();
        let location = r
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let cookies = r
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .map(str::to_string)
            .collect();
        let bytes = axum::body::to_bytes(r.into_body(), 8 << 20).await.unwrap();
        Reply {
            status,
            location,
            cookies,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    fn cookie_of(reply: &Reply) -> (String, String) {
        let pairs: Vec<&str> = reply
            .cookies
            .iter()
            .filter_map(|c| c.split(';').next())
            .filter(|kv| !kv.ends_with('='))
            .collect();
        let csrf = pairs
            .iter()
            .find_map(|p| p.strip_prefix("hfs_csrf="))
            .unwrap_or_default()
            .to_string();
        (pairs.join("; "), csrf)
    }

    /// Every concrete `/ui` route registered anywhere in the console's
    /// sources (`crates/ui/src/**` and the hfs wiring in
    /// `crates/hfs/src/**`), path parameters filled with `x`. Read from disk
    /// so a route added in any module is covered without editing this list.
    fn all_ui_routes() -> Vec<String> {
        ui_routes(true)
    }

    /// The routes the test app mounts (this crate's own).
    fn mounted_ui_routes() -> Vec<String> {
        ui_routes(false)
    }

    fn ui_routes(with_hfs: bool) -> Vec<String> {
        fn rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    rs_files(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        rs_files(&root.join("src"), &mut files);
        if with_hfs {
            rs_files(&root.join("../hfs/src"), &mut files);
        }
        assert!(files.len() > 20, "sources not found under {root:?}");
        let mut routes: Vec<String> = Vec::new();
        for file in files {
            let src = std::fs::read_to_string(&file).unwrap_or_default();
            for (i, _) in src.match_indices(".route(") {
                let rest = src[i + 7..].trim_start();
                let Some(rest) = rest.strip_prefix('"') else {
                    continue;
                };
                let Some(end) = rest.find('"') else { continue };
                let path = &rest[..end];
                if !path.starts_with("/ui") {
                    continue;
                }
                let filled: String = path
                    .split('/')
                    .map(|seg| if seg.starts_with('{') { "x" } else { seg })
                    .collect::<Vec<_>>()
                    .join("/");
                if !routes.contains(&filled) {
                    routes.push(filled);
                }
            }
        }
        for p in ["/ui/admin/login", "/ui/admin/logout"] {
            if !routes.iter().any(|r| r == p) {
                routes.push(p.into());
            }
        }
        routes
    }

    fn signed_in_redirect(r: &Reply) -> bool {
        (r.status == StatusCode::SEE_OTHER && r.location.starts_with("/ui/login"))
            || r.status == StatusCode::UNAUTHORIZED
    }

    fn console_forbidden(r: &Reply) -> bool {
        r.status == StatusCode::FORBIDDEN && r.body.contains("console-message")
    }

    fn console_not_found(r: &Reply) -> bool {
        r.status == StatusCode::NOT_FOUND && r.body.contains("console-message")
    }

    #[test]
    fn route_inventory_is_complete_enough() {
        let routes = all_ui_routes();
        assert!(routes.len() > 120, "{}", routes.len());
        for p in [
            "/ui",
            "/ui/resources",
            "/ui/packages",
            "/ui/settings/users",
            "/ui/login/local",
            "/ui/e/x/x",
            "/ui/e/x/delete",
            "/ui/sync",
            "/ui/activity",
        ] {
            assert!(routes.iter().any(|r| r == p), "{p}");
        }
    }

    /// Every registered `/ui` route matches an explicit access rule: a new
    /// route that matches none falls to the closed default (system-admin)
    /// and fails here until it is classified in
    /// `helios_admin_auth::console::access`.
    #[test]
    fn every_registered_ui_route_has_an_explicit_access_rule() {
        use helios_admin_auth::console::access::{Rule, classify};
        let mut missing = Vec::new();
        for path in all_ui_routes() {
            // The console's catch-all (unknown pages answer 404).
            if path == "/ui/x" && !all_ui_routes().contains(&"/ui/x".to_string()) {
                continue;
            }
            for method in [Method::GET, Method::POST, Method::PUT, Method::DELETE] {
                if classify(&method, &path) == Some(Rule::Unclassified) {
                    missing.push(format!("{method} {path}"));
                }
            }
        }
        // `/ui/{*rest}` (the not-found page) is the one route with no rule.
        missing.retain(|m| !m.ends_with(" /ui/x"));
        assert!(
            missing.is_empty(),
            "routes without an access rule (add them to console::access): {missing:#?}"
        );
    }

    /// The gate matrix: every route × GET (and POST for the writing ones) ×
    /// {anonymous, user (no assignment), auditor, system-admin} × {none,
    /// local, oidc}. An endpoint the principal holds no role on is a 404
    /// (as an unknown endpoint), never a 403. In mode oidc the principals
    /// are OIDC directory users (their stored role is their system role),
    /// plus a disabled one, whose session no longer counts (sign-in again).
    #[tokio::test(flavor = "multi_thread")]
    async fn every_ui_route_is_gated_by_role_in_every_mode() {
        let routes = mounted_ui_routes();
        for mode in ["none", "local", "oidc"] {
            let mut pairs = vec![("HFS_CONSOLE_AUTH_MODE", mode)];
            if mode == "oidc" {
                // Unreachable on purpose: "Test sign-in" fails fast.
                pairs.push(("HFS_CONSOLE_OIDC_ISSUER", "http://127.0.0.1:1"));
                pairs.push(("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"));
            }
            let (rt, store) = runtime(env(&pairs), Some(BG), opts()).await;
            // An OIDC directory entry with `role` stored; returns its id and
            // subject.
            let directory_user = |sub: String, role: SystemRole, disabled: bool| {
                let store = store.clone();
                async move {
                    use helios_endpoints::console::{ConsoleStore, OidcIdentity};
                    let identity = OidcIdentity {
                        issuer: "http://127.0.0.1:1".into(),
                        sub,
                        email: None,
                        email_verified: false,
                        display_name: None,
                    };
                    let mut u = store
                        .record_oidc_sign_in(&identity, chrono::Utc::now())
                        .await
                        .unwrap();
                    let rev = u.revision;
                    u.role = Some(role);
                    u.disabled = disabled;
                    let u = store.update_oidc_user(u, rev).await.unwrap();
                    (u.id.clone(), u.subject())
                }
            };
            let app = app(rt.clone());
            let via = match mode {
                "local" => ConsoleVia::Local,
                "oidc" => ConsoleVia::Oidc,
                _ => ConsoleVia::BreakGlass,
            };
            let mut principals: Vec<(&str, Option<SystemRole>, String, String)> =
                vec![("anonymous", None, String::new(), String::new())];
            for role in SystemRole::ALL {
                // In mode none only the break-glass administrator signs in.
                if mode == "none" && role != SystemRole::SystemAdmin {
                    continue;
                }
                if via == ConsoleVia::Oidc {
                    let (id, subject) =
                        directory_user(format!("u-{}", role.as_str()), role, false).await;
                    let (c, t) = session(&rt, &subject, role, via, Some(id)).await;
                    principals.push((role.as_str(), Some(role), c, t));
                    continue;
                }
                let user_id = if via == ConsoleVia::Local {
                    let (u, _) = rt
                        .create_user(
                            "t",
                            NewUser {
                                username: format!("u-{}", role.as_str()),
                                role: Some(role),
                                password: Some("tidy-Lantern-41-orbit".into()),
                                ..Default::default()
                            },
                        )
                        .await
                        .unwrap();
                    let mut u2 = u.clone();
                    u2.must_change_password = false;
                    let u2 = rt.store().update_user(u2, u.revision).await.unwrap();
                    Some(u2.id)
                } else {
                    None
                };
                let subject = format!("{}:{}", mode, role.as_str());
                let (c, t) = session(&rt, &subject, role, via, user_id).await;
                principals.push((role.as_str(), Some(role), c, t));
            }
            if via == ConsoleVia::Oidc {
                // Disabled in the directory: the session is refused like
                // no session at all, whatever role it was signed in with.
                let (id, subject) =
                    directory_user("u-disabled".into(), SystemRole::SystemAdmin, true).await;
                let (c, t) = session(&rt, &subject, SystemRole::SystemAdmin, via, Some(id)).await;
                principals.push(("disabled", None, c, t));
            }
            let anonymous_role = rt.anonymous().map(|p| p.role);
            for path in &routes {
                for method in [Method::GET, Method::POST] {
                    let Some(req) = requirement(&method, path) else {
                        continue;
                    };
                    // The refusal page itself always answers 403.
                    if req == Requirement::Public || path == "/ui/console/denied" {
                        continue;
                    }
                    // POST only where a write exists or the rule differs.
                    if method == Method::POST
                        && requirement(&Method::GET, path) == Some(req.clone())
                        && !path.contains("settings")
                    {
                        continue;
                    }
                    for (who, role, cookie, csrf) in &principals {
                        let effective = role.or(anonymous_role);
                        // `None`: refused as not found (no role there).
                        let allowed: Option<bool> = match &req {
                            Requirement::Public => Some(true),
                            Requirement::SignedIn => Some(role.is_some()),
                            Requirement::Console => Some(effective.is_some()),
                            Requirement::System(r) => Some(effective.is_some_and(|e| e >= *r)),
                            Requirement::EndpointRole(_, r) => {
                                match effective.and_then(|e| e.implied_server_role()) {
                                    Some(have) => Some(have >= *r),
                                    None if role.is_some() => None,
                                    None => Some(false),
                                }
                            }
                        };
                        let r = call(&app, method.clone(), path, cookie, csrf, None).await;
                        let ctx = format!(
                            "mode={mode} who={who} {method} {path} -> {} {}",
                            r.status, r.location
                        );
                        match allowed {
                            Some(true) => assert!(
                                !signed_in_redirect(&r)
                                    && !console_forbidden(&r)
                                    && !console_not_found(&r),
                                "allowed but refused: {ctx}"
                            ),
                            _ if role.is_none() => assert!(
                                signed_in_redirect(&r),
                                "anonymous not sent to sign-in: {ctx}"
                            ),
                            Some(false) => {
                                assert!(console_forbidden(&r), "role too low not refused: {ctx}")
                            }
                            None => assert!(
                                console_not_found(&r),
                                "unassigned endpoint not answered 404: {ctx}"
                            ),
                        }
                    }
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_sign_in_page_flow_settings_and_logout() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt.clone());
        // Entry: sign-in required.
        let r = call(&app, Method::GET, "/ui/resources", "", "", None).await;
        assert_eq!(r.status, StatusCode::SEE_OTHER);
        assert_eq!(r.location, "/ui/login?next=/ui/resources");
        let r = call(
            &app,
            Method::GET,
            "/ui/login?next=/ui/resources",
            "",
            "",
            None,
        )
        .await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(r.body.contains(r#"id="signin-form""#), "{}", r.body);
        assert!(r.body.contains("FHIR Server Console"));
        assert!(r.body.contains("— MedWeave</title>"), "title");
        assert!(!r.body.contains("HealthyMind"));
        assert!(!r.body.contains("signin-idp"));
        let zh = call(&app, Method::GET, "/ui/login?lang=zh-Hant", "", "", None).await;
        assert!(
            zh.body.contains("FHIR 伺服器主控台"),
            "zh-Hant product name"
        );

        // Wrong password: 401 and the page again.
        let r = call(
            &app,
            Method::POST,
            "/ui/login/local",
            "",
            "",
            Some("username=admin&password=nope&next=/ui/resources"),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert!(r.body.contains(r#"role="alert""#));
        // Break-glass sign-in.
        let r = call(
            &app,
            Method::POST,
            "/ui/login/local",
            "",
            "",
            Some(&format!("username=admin&password={BG}&next=/ui/resources")),
        )
        .await;
        assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
        assert_eq!(r.location, "/ui/resources");
        let (cookie, csrf) = cookie_of(&r);
        assert!(cookie.contains("hfs_console=") && cookie.contains("hfs_admin="));

        // Users page; create an account through the form (token in the form).
        let r = call(&app, Method::GET, "/ui/settings/users", &cookie, "", None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.body.contains(r#"name="_csrf""#));
        let r = call(
            &app,
            Method::POST,
            "/ui/settings/users",
            &cookie,
            "",
            Some(&format!("_csrf={csrf}&username=ed&role=user")),
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.body.contains(r#"id="one-time-password""#));
        // Without the token: refused, rendered as the localized message.
        let r = call(
            &app,
            Method::POST,
            "/ui/settings/users",
            &cookie,
            "",
            Some("username=ed2"),
        )
        .await;
        assert!(console_forbidden(&r), "{} {}", r.status, r.body);
        assert!(rt.store().user_by_name("ed2").await.unwrap().is_none());

        // Settings page renders with the env pin on the mode.
        let r = call(&app, Method::GET, "/ui/settings/auth", &cookie, "", None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.body.contains("HFS_CONSOLE_AUTH_MODE"));
        assert!(r.body.contains(r#"id="settings-auth-form""#));
        // Saving: the pinned mode stays; an unpinned field changes.
        let rev = rt.stored_settings().1;
        let r = call(&app, Method::POST, "/ui/settings/auth", &cookie, &csrf, Some(&format!("revision={rev}&breakGlass=true&anonymousRole=viewer&sessionIdleMinutes=120&sessionAbsoluteHours=24&local.minPasswordLength=14&local.lockoutFailures=5&local.lockoutMinutes=15&allowedOrigins=&oidc.issuer=&oidc.clientId="))).await;
        assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
        assert_eq!(rt.settings().session_idle_minutes, 120);
        assert_eq!(rt.settings().local.min_password_length, 14);

        // Account page, then sign-out.
        let r = call(&app, Method::GET, "/ui/account", &cookie, "", None).await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(r.body.contains("break-glass"));
        let r = call(&app, Method::POST, "/ui/logout", &cookie, &csrf, None).await;
        assert_eq!(r.status, StatusCode::SEE_OTHER);
        assert_eq!(r.location, "/ui/login?signed_out=1");
        let r = call(&app, Method::GET, "/ui/resources", &cookie, "", None).await;
        assert!(signed_in_redirect(&r));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forced_password_change_through_the_pages() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let (_, otp) = rt
            .create_user(
                "t",
                NewUser {
                    username: "newbie".into(),
                    role: Some(SystemRole::Auditor),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let otp = otp.unwrap();
        let app = app(rt.clone());
        let r = call(
            &app,
            Method::POST,
            "/ui/login/local",
            "",
            "",
            Some(&format!("username=newbie&password={otp}&next=/ui")),
        )
        .await;
        assert_eq!(r.location, "/ui/account/password");
        let (cookie, csrf) = cookie_of(&r);
        let r = call(&app, Method::GET, "/ui/resources", &cookie, "", None).await;
        assert_eq!(r.location, "/ui/account/password");
        let r = call(&app, Method::GET, "/ui/account/password", &cookie, "", None).await;
        assert!(r.body.contains(r#"id="must-change""#));
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some(&format!("current={otp}&new=a&confirm=a")),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some(&format!(
                "current={otp}&new=calm-River-77-stone&confirm=calm-River-77-stone"
            )),
        )
        .await;
        assert_eq!(r.status, StatusCode::SEE_OTHER, "{}", r.body);
        let r = call(&app, Method::GET, "/ui", &cookie, "", None).await;
        assert!(!signed_in_redirect(&r) && r.location != "/ui/account/password");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oidc_sign_in_page_and_none_mode() {
        let (rt, _) = runtime(
            env(&[
                ("HFS_CONSOLE_AUTH_MODE", "oidc"),
                ("HFS_CONSOLE_OIDC_ISSUER", "http://127.0.0.1:1/realms/r"),
                ("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"),
            ]),
            Some(BG),
            opts(),
        )
        .await;
        let oidc_app = app(rt);
        let r = call(
            &oidc_app,
            Method::GET,
            "/ui/login?next=/ui/resources",
            "",
            "",
            None,
        )
        .await;
        assert!(r.body.contains(r#"id="signin-idp""#));
        assert!(r.body.contains("/ui/login/oidc?next=%2Fui%2Fresources"));
        assert!(r.body.contains(r#"id="signin-break-glass""#));
        assert!(!r.body.contains(r#"id="signin-form""#));
        let r = call(&oidc_app, Method::GET, "/ui/login?local=1", "", "", None).await;
        assert!(r.body.contains(r#"id="signin-form""#));
        // The IdP is down: the start fails with a message, not a crash.
        let r = call(
            &oidc_app,
            Method::GET,
            "/ui/login/oidc?next=/ui",
            "",
            "",
            None,
        )
        .await;
        assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);

        let (rt, _) = runtime(env(&[]), Some(BG), opts()).await;
        let none_app = app(rt);
        let app = none_app;
        let r = call(&app, Method::GET, "/ui/resources", "", "", None).await;
        assert_ne!(r.status, StatusCode::SEE_OTHER, "mode none: open console");
        let r = call(&app, Method::GET, "/ui/packages", "", "", None).await;
        assert!(
            r.location.starts_with("/ui/login?local=1"),
            "{}",
            r.location
        );
        let r = call(&app, Method::GET, "/ui/login", "", "", None).await;
        assert_eq!(r.status, StatusCode::SEE_OTHER, "nothing to sign in to");
        let r = call(
            &app,
            Method::GET,
            "/ui/admin/login?next=/ui/packages",
            "",
            "",
            None,
        )
        .await;
        assert_eq!(r.location, "/ui/login?local=1&next=/ui/packages");
    }

    // ---- standalone pages (UI polish): design system, theme, states ----

    async fn call_h(app: &Router, path: &str, headers: &[(&str, &str)]) -> Reply {
        let mut b = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::HOST, "hfs.test");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let r = app
            .clone()
            .oneshot(b.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = r.status();
        let location = r
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let bytes = axum::body::to_bytes(r.into_body(), 8 << 20).await.unwrap();
        Reply {
            status,
            location,
            cookies: Vec::new(),
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    /// A live local-account session (`via` local needs an existing user).
    async fn local_session(rt: &ConsoleAuth, name: &str, role: SystemRole) -> (String, String) {
        let (u, _) = rt
            .create_user(
                "t",
                NewUser {
                    username: name.into(),
                    role: Some(role),
                    password: Some("tidy-Lantern-41-orbit".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let mut u2 = u.clone();
        u2.must_change_password = false;
        let u2 = rt.store().update_user(u2, u.revision).await.unwrap();
        session(rt, name, role, ConsoleVia::Local, Some(u2.id)).await
    }

    /// What every standalone page shares with the console shell.
    fn assert_standalone(body: &str) {
        assert!(body.contains(r#"<body class="ds-auth-page">"#), "{body}");
        assert!(body.contains("/ui/assets/app.css"));
        assert!(body.contains("/ui/assets/theme.js"));
        assert!(body.contains("/ui/assets/auth.js"));
        assert!(body.contains("hfs_theme"), "inline theme boot script");
        assert!(
            body.contains("prefers-color-scheme"),
            "boot follows the system"
        );
        assert!(body.contains("/ui/assets/brand/medweave-logo@2x.png 2x"));
        assert!(body.contains("/ui/assets/brand/medweave-logo-dark@2x.png 2x"));
        assert!(body.contains("/ui/assets/brand/favicon.ico"));
        assert!(body.contains("data-theme-cycle"), "theme button");
        assert!(
            body.contains(r#"class="ds-segmented ds-auth-lang""#),
            "language switch"
        );
        assert!(body.contains(r#"aria-current="true""#));
        assert!(body.contains("Helios FHIR Server"), "attribution footer");
        assert!(
            body.contains(concat!("v", env!("CARGO_PKG_VERSION"))),
            "version"
        );
        assert!(body.contains(r##"class="skip-link" href="#auth-main""##));
        assert_eq!(body.matches("<h1").count(), 1, "one h1");
        assert!(!body.contains(r#"class="sidebar""#), "no console shell");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sign_in_page_is_the_branded_standalone_frame() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt);
        let r = call_h(&app, "/ui/login?next=/ui/e/default", &[]).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_standalone(&r.body);
        // Form: labels, autocomplete, the P3 fields unchanged, affordances.
        for needle in [
            r#"action="/ui/login/local""#,
            r#"<input type="hidden" name="next" value="/ui/e/default">"#,
            r#"for="signin-username""#,
            r#"for="signin-password""#,
            r#"autocomplete="username""#,
            r#"autocomplete="current-password""#,
            "data-pw-reveal",
            "data-caps=",
            r#"aria-describedby="signin-password-msg""#,
            "data-busy-label",
        ] {
            assert!(r.body.contains(needle), "{needle}: {}", r.body);
        }
        // Language links keep `next`; the current one is marked.
        assert!(
            r.body
                .contains("?lang=zh-Hant&amp;next=%2Fui%2Fe%2Fdefault")
                || r.body
                    .contains("?lang=zh-Hant&#38;next=%2Fui%2Fe%2Fdefault"),
            "{}",
            r.body
        );
        assert!(r.body.contains(r#"hreflang="en" aria-current="true""#));
        // The product name under the logo, in the request's language;
        // a plain sign-in card, no marketing panel.
        assert!(
            r.body
                .contains(r#"<p class="ds-auth-logo__name">FHIR Server Console</p>"#)
        );
        assert!(!r.body.contains("tagline"), "no marketing panel");
        let zh = call_h(
            &app,
            "/ui/login",
            &[(header::COOKIE.as_str(), "hfs_lang=zh-Hant")],
        )
        .await;
        assert_standalone(&zh.body);
        assert!(zh.body.contains(r#"<html lang="zh-Hant""#));
        assert!(
            zh.body
                .contains(r#"<p class="ds-auth-logo__name">FHIR 伺服器主控台</p>"#)
        );
        assert!(zh.body.contains("顯示密碼"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn standalone_pages_follow_the_console_theme() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt.clone());
        // The shared theme cookie (written by the console's theme button).
        let r = call_h(
            &app,
            "/ui/login",
            &[(header::COOKIE.as_str(), "hfs_theme=dark")],
        )
        .await;
        assert!(
            r.body
                .contains(r#"<html lang="en" data-theme-pref="dark" data-theme="dark">"#),
            "{}",
            r.body
        );
        let r = call_h(
            &app,
            "/ui/login",
            &[(header::COOKIE.as_str(), "hfs_theme=light")],
        )
        .await;
        assert!(
            r.body
                .contains(r#"data-theme-pref="light" data-theme="light""#)
        );
        // "Follow system": the client hint when the browser sends one …
        let r = call_h(
            &app,
            "/ui/login",
            &[
                (header::COOKIE.as_str(), "hfs_theme=system"),
                ("sec-ch-prefers-color-scheme", "dark"),
            ],
        )
        .await;
        assert!(
            r.body
                .contains(r#"data-theme-pref="system" data-theme="dark""#)
        );
        // … else the inline boot script resolves prefers-color-scheme.
        let r = call_h(&app, "/ui/login", &[]).await;
        assert!(r.body.contains(r#"<html lang="en">"#), "{}", r.body);
        assert!(
            r.body
                .contains(r#"matchMedia("(prefers-color-scheme: dark)")"#)
        );
        // The dark tokens the stamped attribute selects exist in app.css.
        let css = include_str!("../assets/app.css");
        assert!(css.contains("[data-theme=\"dark\"] {\n  color-scheme: dark;"));
        // The sign-in card's dark treatment lives with the auth component (ds.css).
        let ds = include_str!("../assets/ds.css");
        assert!(ds.contains("[data-theme=\"dark\"] .ds-auth-card"));
        assert!(ds.contains("body.ds-auth-page {"));
        // Message pages and the forced password change too.
        let r = call_h(
            &app,
            "/ui/callback?error=access_denied&state=x",
            &[(header::COOKIE.as_str(), "hfs_theme=dark")],
        )
        .await;
        assert!(r.body.contains(r#"data-theme="dark""#), "{}", r.body);
        let (cookie, _) = local_session(&rt, "viewer-1", SystemRole::Auditor).await;
        let r = call_h(
            &app,
            "/ui/settings/auth",
            &[(
                header::COOKIE.as_str(),
                &format!("{cookie}; hfs_theme=dark"),
            )],
        )
        .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN);
        assert!(r.body.contains(r#"data-theme="dark""#));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sign_in_states_signed_out_expired_wrong_password() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt);
        let r = call_h(&app, "/ui/login?signed_out=1", &[]).await;
        assert!(
            r.body.contains(
                r#"<div class="ds-auth-notice" id="signin-notice"><div class="ds-alert ds-alert--ok" role="status">"#
            ),
            "{}",
            r.body
        );
        assert!(r.body.contains("You have signed out."));
        // A console cookie that no longer resolves: the session ended.
        let r = call_h(
            &app,
            "/ui/login?next=/ui",
            &[(header::COOKIE.as_str(), "hfs_console=gone")],
        )
        .await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(r.body.contains("Your session has ended"), "{}", r.body);
        assert!(r.body.contains("ds-alert--info"));
        let r = call_h(&app, "/ui/login", &[]).await;
        assert!(
            !r.body.contains("signin-notice"),
            "no notice on a first visit"
        );
        // Wrong password: 401, the user name kept, both fields marked invalid.
        let r = call(
            &app,
            Method::POST,
            "/ui/login/local",
            "",
            "",
            Some("username=alice&password=nope&next=/ui"),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert!(
            r.body
                .contains(r#"<div class="ds-auth-notice" id="signin-error"><div class="ds-alert ds-alert--danger" role="alert">"#),
            "{}",
            r.body
        );
        assert!(r.body.contains(r#"value="alice""#));
        assert_eq!(r.body.matches(r#"aria-invalid="true""#).count(), 2);
        assert!(!r.body.contains("nope"), "password never echoed");
        assert_standalone(&r.body);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lockout_is_shown_as_a_warning_with_retry_after() {
        let (rt, _) = runtime(
            env(&[
                ("HFS_CONSOLE_AUTH_MODE", "local"),
                ("HFS_CONSOLE_LOCKOUT_FAILURES", "2"),
            ]),
            Some(BG),
            opts(),
        )
        .await;
        let app = app(rt.clone());
        local_session(&rt, "bob", SystemRole::Auditor).await;
        let mut last = None;
        for _ in 0..4 {
            last = Some(
                call(
                    &app,
                    Method::POST,
                    "/ui/login/local",
                    "",
                    "",
                    Some("username=bob&password=nope&next=/ui"),
                )
                .await,
            );
        }
        let r = last.unwrap();
        assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(r.body.contains("ds-alert ds-alert--warn"), "{}", r.body);
        assert!(r.body.contains("Too many failed attempts"));
        assert_standalone(&r.body);
        if let Ok(dir) = std::env::var("UIP_PREVIEW_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(format!("{dir}/login-locked.html"), &r.body).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oidc_sign_in_page_shows_the_idp_and_a_small_break_glass_link() {
        let (rt, _) = runtime(
            env(&[
                ("HFS_CONSOLE_AUTH_MODE", "oidc"),
                (
                    "HFS_CONSOLE_OIDC_ISSUER",
                    "https://sso.example.org/realms/r",
                ),
                ("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"),
            ]),
            Some(BG),
            opts(),
        )
        .await;
        let app = app(rt);
        let r = call_h(&app, "/ui/login", &[]).await;
        assert_standalone(&r.body);
        assert!(r.body.contains(r#"class="ds-btn ds-btn--primary ds-btn--block" href="/ui/login/oidc?next=%2Fui" id="signin-idp""#), "{}", r.body);
        assert!(r.body.contains("via sso.example.org"));
        assert!(r.body.contains(r#"<p class="ds-auth-aside"><a href="/ui/login?local=1&amp;next=%2Fui" id="signin-break-glass">"#) || r.body.contains(r#"id="signin-break-glass""#));
        // Break-glass form: titled as such, with the way back to SSO.
        let r = call_h(&app, "/ui/login?local=1", &[]).await;
        assert!(r.body.contains("Administrator sign-in"));
        assert!(r.body.contains(r#"id="signin-back-to-idp""#));
        assert!(r.body.contains(r#"id="signin-form""#));
    }

    /// The users page lists OIDC and pending users next to the built-in
    /// accounts; a system-admin pre-provisions from it, an auditor only
    /// reads it (no forms).
    #[tokio::test(flavor = "multi_thread")]
    async fn users_page_lists_oidc_and_pending_users_read_only_for_auditors() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt.clone());
        let pat = rt
            .create_pending_oidc_user(
                "t",
                helios_admin_auth::console::NewPendingOidcUser {
                    email: "pat@example.org".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let (admin, csrf) = local_session(&rt, "root-1", SystemRole::SystemAdmin).await;
        let r = call(&app, Method::GET, "/ui/settings/users", &admin, "", None).await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(r.body.contains("pat@example.org"), "{}", r.body);
        assert!(r.body.contains(r#"data-source="oidc""#));
        assert!(r.body.contains(r#"id="oidc-create-form""#));
        assert!(
            r.body
                .contains(&format!(r#"action="/ui/settings/oidc-users/{}""#, pat.id))
        );
        assert!(r.body.contains(&format!(r#"value="{}""#, pat.subject())));
        let r = call(
            &app,
            Method::POST,
            "/ui/settings/oidc-users",
            &admin,
            &csrf,
            Some("email=quin%40example.org&role=auditor&days=7"),
        )
        .await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert!(r.body.contains("quin@example.org"));
        let r = call(
            &app,
            Method::POST,
            "/ui/settings/oidc-users",
            &admin,
            &csrf,
            Some("email=QUIN%40example.org"),
        )
        .await;
        assert_eq!(r.status, StatusCode::CONFLICT);
        let (auditor, _) = local_session(&rt, "aud-1", SystemRole::Auditor).await;
        let r = call(&app, Method::GET, "/ui/settings/users", &auditor, "", None).await;
        assert_eq!(r.status, StatusCode::OK);
        assert!(r.body.contains("pat@example.org"));
        assert!(!r.body.contains(r#"id="oidc-create-form""#));
        assert!(!r.body.contains("/ui/settings/oidc-users/"));
        assert!(!r.body.contains(r#"action="/ui/settings/bindings""#));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn message_pages_role_csrf_callback_failure_and_no_access() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt.clone());
        let (cookie, _) = local_session(&rt, "viewer-1", SystemRole::Auditor).await;
        // (An auditor reads the users page; console settings are a
        // system-admin's.)
        let r = call(&app, Method::GET, "/ui/settings/auth", &cookie, "", None).await;
        assert!(console_forbidden(&r));
        assert_standalone(&r.body);
        assert!(r.body.contains("auth-status--lock"));
        assert!(
            r.body
                .contains("This page needs the System administrator role"),
            "{}",
            r.body
        );
        assert!(
            r.body.contains("You are signed in as viewer-1"),
            "{}",
            r.body
        );
        assert!(r.body.contains(r#"href="/ui" id="console-back""#));
        assert!(r.body.contains(r#"action="/ui/logout""#) && r.body.contains(r#"name="_csrf""#));

        let r = call(
            &app,
            Method::GET,
            "/ui/console/denied?kind=csrf",
            &cookie,
            "",
            None,
        )
        .await;
        assert!(r.body.contains("auth-status--warn"), "{}", r.body);

        let r = call_h(&app, "/ui/callback?error=access_denied&state=x", &[]).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        assert_standalone(&r.body);
        assert!(r.body.contains("auth-status--danger"));
        assert!(r.body.contains(r#"<details class="ds-auth-detail">"#));
        assert!(r.body.contains(r#"href="/ui/login" id="console-back""#));
        assert!(r.body.contains("Try again"));

        // No access (an OIDC account without a role; needs an IdP live, so
        // the page is rendered from its builder).
        let i18n = crate::I18n::new(crate::RequestLocale::default());
        let page = super::no_access_page(
            i18n,
            &axum::http::HeaderMap::new(),
            "Dr. Lin".into(),
            Some("https://sso.example.org/logout".into()),
        );
        let html = askama::Template::render(&page).unwrap();
        assert_standalone(&html);
        assert!(html.contains("No access to this console"));
        assert!(html.contains("Dr. Lin"));
        assert!(html.contains(r#"href="https://sso.example.org/logout" id="console-end-session""#));
        assert!(html.contains(r#"href="/ui/login" id="console-back""#));
        if let Ok(dir) = std::env::var("UIP_PREVIEW_DIR") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(format!("{dir}/no-access.html"), &html).unwrap();
            let i18n = crate::I18n::from_tag("zh-Hant").unwrap();
            let page = super::no_access_page(
                i18n,
                &axum::http::HeaderMap::new(),
                "林醫師".into(),
                Some("https://sso.example.org/logout".into()),
            );
            std::fs::write(
                format!("{dir}/no-access-zh-Hant.html"),
                askama::Template::render(&page).unwrap(),
            )
            .unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sign_out_confirmation_page() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let app = app(rt.clone());
        let (cookie, csrf) = local_session(&rt, "ops", SystemRole::SystemAdmin).await;
        let r = call(&app, Method::GET, "/ui/logout", &cookie, "", None).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.body);
        assert_standalone(&r.body);
        assert!(r.body.contains("Sign out?"));
        assert!(
            r.body
                .contains(r#"<form method="post" action="/ui/logout""#)
        );
        assert!(
            r.body.contains(&format!(r#"name="_csrf" value="{csrf}""#)),
            "{}",
            r.body
        );
        assert!(r.body.contains(r#"id="console-sign-out""#));
        assert!(r.body.contains(r#"href="/ui" id="console-back""#));
        // Not signed in: the sign-in page.
        let r = call(&app, Method::GET, "/ui/logout", "", "", None).await;
        assert!(
            r.location.starts_with("/ui/login"),
            "{} {}",
            r.status,
            r.location
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn forced_password_change_is_standalone_with_field_errors() {
        let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), Some(BG), opts()).await;
        let (_, otp) = rt
            .create_user(
                "t",
                NewUser {
                    username: "newbie".into(),
                    role: Some(SystemRole::User),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let otp = otp.unwrap();
        let app = app(rt.clone());
        let r = call(
            &app,
            Method::POST,
            "/ui/login/local",
            "",
            "",
            Some(&format!("username=newbie&password={otp}&next=/ui")),
        )
        .await;
        let (cookie, csrf) = cookie_of(&r);
        let r = call(&app, Method::GET, "/ui/account/password", &cookie, "", None).await;
        assert_eq!(r.status, StatusCode::OK);
        assert_standalone(&r.body);
        for needle in [
            r#"id="password-form""#,
            r#"name="_csrf""#,
            r#"autocomplete="username" value="newbie""#,
            r#"name="current" autocomplete="current-password""#,
            r#"name="new" autocomplete="new-password""#,
            r#"name="confirm" autocomplete="new-password""#,
            r#"class="ds-auth-policy""#,
            r#"data-rule="length" data-min="12""#,
            r#"id="pw-sign-out""#,
        ] {
            assert!(r.body.contains(needle), "{needle}: {}", r.body);
        }
        // Too short: the error sits on the new-password field.
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some(&format!("current={otp}&new=short&confirm=short")),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(r.body.contains(r#"class="ds-auth-msg ds-auth-msg--error" id="pw-new-msg" aria-live="polite">The password must have at least 12 characters."#), "{}", r.body);
        // Mismatch: on the confirmation.
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some(&format!(
                "current={otp}&new=calm-River-77-stone&confirm=calm-River-77-stonf"
            )),
        )
        .await;
        assert!(
            r.body.contains(
                r#"id="pw-confirm-msg" aria-live="polite">The new passwords do not match."#
            ),
            "{}",
            r.body
        );
        // Wrong current password: on the current field, localized.
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some("current=wrong-one-123&new=calm-River-77-stone&confirm=calm-River-77-stone"),
        )
        .await;
        assert!(
            r.body.contains(
                r#"id="pw-current-msg" aria-live="polite">The current password is wrong."#
            ),
            "{}",
            r.body
        );
        // Done: the regular in-shell account page afterwards.
        let r = call(
            &app,
            Method::POST,
            "/ui/account/password",
            &cookie,
            &csrf,
            Some(&format!(
                "current={otp}&new=calm-River-77-stone&confirm=calm-River-77-stone"
            )),
        )
        .await;
        assert_eq!(r.status, StatusCode::SEE_OTHER);
        let r = call(&app, Method::GET, "/ui/account", &cookie, "", None).await;
        assert!(!r.body.contains("auth-page"), "back in the console shell");
    }

    #[test]
    fn standalone_page_keys_exist_in_en_and_zh_hant() {
        let read = |locale: &str| {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../locales")
                .join(locale);
            let mut all = String::new();
            for f in std::fs::read_dir(dir).unwrap() {
                all.push_str(&std::fs::read_to_string(f.unwrap().path()).unwrap());
            }
            all
        };
        let (en, zh) = (read("en"), read("zh-Hant"));
        let templates = [
            include_str!("../templates/layouts/auth.html"),
            include_str!("../templates/pages/login.html"),
            include_str!("../templates/pages/console-message.html"),
            include_str!("../templates/pages/password-change.html"),
            include_str!("../templates/pages/admin-login.html"),
            include_str!("../../hts-ui/templates/layouts/auth.html"),
            include_str!("../../hts-ui/templates/pages/login.html"),
            include_str!("../../ui-chrome/templates/partials/auth-brand.html"),
            include_str!("../../ui-chrome/templates/partials/auth-toolbar.html"),
            include_str!("../../ui-chrome/templates/partials/auth-footer.html"),
            include_str!("../../ui-chrome/templates/partials/password-toggle.html"),
            include_str!("login.rs"),
            include_str!("account.rs"),
            include_str!("auth_shell.rs"),
            include_str!("../../hts-ui/src/login.rs"),
        ];
        let mut seen = 0;
        for src in templates {
            for (i, _) in src.match_indices("\"auth-") {
                let key: String = src[i + 1..]
                    .chars()
                    .take_while(|c| *c == '-' || c.is_ascii_alphanumeric())
                    .collect();
                // CSS classes (`class="ds-auth-card"`) share the prefix.
                let css = concat!(
                    include_str!("../assets/app.css"),
                    include_str!("../assets/ds.css")
                );
                let is_class = css
                    .match_indices(&format!(".{key}"))
                    .chain(css.match_indices(&format!(".ds-{key}")))
                    .any(|(j, m)| {
                        css[j + m.len()..]
                            .chars()
                            .next()
                            .is_some_and(|c| !(c.is_ascii_alphanumeric() || c == '-'))
                    });
                // File names (`partials/auth-brand.html`) share it too.
                let is_file = src[i + 1 + key.len()..].starts_with('.');
                // Element ids (`id="auth-main"`, the skip link's target) too.
                let is_id = [
                    "id=",
                    "aria-labelledby=",
                    "aria-describedby=",
                    "aria-controls=",
                    "for=",
                ]
                .iter()
                .any(|attr| src[..i].ends_with(attr));
                if key.len() < 7 || key.ends_with('-') || is_class || is_file || is_id {
                    continue;
                }
                seen += 1;
                assert!(en.contains(&format!("\n{key} =")), "en is missing {key}");
                assert!(
                    zh.contains(&format!("\n{key} =")),
                    "zh-Hant is missing {key}"
                );
            }
        }
        assert!(seen > 30, "found only {seen} keys");
    }

    #[test]
    fn console_catalogs_share_keys_and_cover_the_templates() {
        use std::collections::BTreeSet;
        let keys = |locale: &str| -> BTreeSet<String> {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../locales")
                .join(locale)
                .join("console-auth.ftl");
            let src = std::fs::read_to_string(&path).unwrap();
            let res = fluent_syntax::parser::parse(src).unwrap();
            res.body
                .iter()
                .filter_map(|e| match e {
                    fluent_syntax::ast::Entry::Message(m) => Some(m.id.name.clone()),
                    _ => None,
                })
                .collect()
        };
        let en = keys("en");
        assert_eq!(
            en,
            keys("zh-Hant"),
            "zh-Hant/console-auth.ftl must match en"
        );
        let main = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales/en/main.ftl"),
        )
        .unwrap();
        for tpl in [
            include_str!("../templates/pages/login.html"),
            include_str!("../templates/pages/console-message.html"),
            include_str!("../templates/pages/password-change.html"),
            include_str!("../templates/pages/admin-login.html"),
            include_str!("../templates/pages/account.html"),
            include_str!("../templates/pages/settings-auth.html"),
            include_str!("../templates/pages/settings-users.html"),
        ] {
            for (i, _) in tpl.match_indices("(\"console-") {
                let key: String = tpl[i + 2..].chars().take_while(|c| *c != '"').collect();
                assert!(en.contains(&key), "missing {key}");
            }
            for (i, _) in tpl.match_indices("(\"admin-login-") {
                let key: String = tpl[i + 2..].chars().take_while(|c| *c != '"').collect();
                assert!(main.contains(&format!("{key} =")), "missing {key}");
            }
        }
    }
}
