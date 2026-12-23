//! Console sign-in tests: login flows per mode, sessions, CSRF, lockout,
//! expiry, account changes reaching sessions, role gating through the gate
//! middleware, the admin API, and OIDC against an in-process mock IdP.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use helios_endpoints::console::{ConsoleAuthMode, ConsoleRole, ConsoleStore, SystemRole};
use tower::ServiceExt;

use super::guard::{GateOutcome, gate};
use super::testing::{env, runtime};
use super::*;

const BG: &str = "break-glass-password-1";
const HOST: &str = "hfs.test";
const ORIGIN: &str = "http://hfs.test";

fn opts() -> ConsoleOptions {
    ConsoleOptions {
        public_base_url: "http://hfs.test".into(),
        recheck: Duration::from_secs(0),
        cookie_secure: CookieSecure::Never,
        ..Default::default()
    }
}

fn site_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::HOST, HeaderValue::from_static(HOST));
    h.insert(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    h
}

/// `Cookie` header from `Set-Cookie` values (name=value pairs, non-empty).
fn cookie_header(set: &[HeaderValue]) -> String {
    set.iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|v| v.split(';').next())
        .filter(|kv| !kv.ends_with('='))
        .collect::<Vec<_>>()
        .join("; ")
}

fn csrf_of(set: &[HeaderValue]) -> String {
    set.iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix("hfs_csrf="))
        .map(|v| v.split(';').next().unwrap().to_string())
        .unwrap()
}

async fn local_rt(pairs: &[(&str, &str)]) -> (Arc<ConsoleAuth>, Arc<memory::MemoryConsoleStore>) {
    let mut all = vec![("HFS_CONSOLE_AUTH_MODE", "local")];
    all.extend_from_slice(pairs);
    runtime(env(&all), Some(BG), opts()).await
}

async fn add_user(
    rt: &ConsoleAuth,
    name: &str,
    role: SystemRole,
    password: &str,
) -> helios_endpoints::console::ConsoleUser {
    let (mut u, _) = rt
        .create_user(
            "test",
            NewUser {
                username: name.into(),
                role: Some(role),
                password: Some(password.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    // Clear the forced change for tests that are not about it.
    u.must_change_password = false;
    u.password_hash = None;
    let rev = u.revision;
    rt.store().update_user(u, rev).await.unwrap()
}

async fn sign_in(rt: &ConsoleAuth, user: &str, pw: &str) -> Vec<HeaderValue> {
    match rt.login_password(&site_headers(), None, user, pw).await {
        LoginResult::Success { cookies, .. } => cookies,
        other => panic!("sign-in failed: {other:?}"),
    }
}

/// An app with a route per path, behind the console gate (plain refusals).
fn app(rt: Arc<ConsoleAuth>) -> Router {
    async fn gate_mw(request: Request, next: Next) -> Response {
        let rt = request
            .extensions()
            .get::<Arc<ConsoleAuth>>()
            .cloned()
            .unwrap();
        match gate(&rt, request).await {
            GateOutcome::Pass(req, _) => next.run(*req).await,
            other => other.into_plain_response(),
        }
    }
    Router::new()
        .route("/ui/{*rest}", any(|| async { "page" }))
        .route("/ui", get(|| async { "home" }))
        .route(
            "/admin/{*rest}",
            any(|r: Request| async move {
                r.extensions()
                    .get::<crate::AdminUser>()
                    .map(|u| u.0.clone())
                    .unwrap_or_default()
            }),
        )
        .layer(axum::middleware::from_fn(gate_mw))
        .layer(axum::middleware::from_fn_with_state(
            crate::Guard {
                gate: rt.break_glass_gate().clone(),
                protects: |_, p| crate::under(p, "/admin"),
                style: crate::Style::Api { fhir: true },
            },
            crate::guard,
        ))
        .layer(axum::Extension(rt))
}

async fn send(
    app: &Router,
    method: Method,
    path: &str,
    cookies: &str,
    extra: &[(&str, &str)],
) -> Response {
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST);
    if !cookies.is_empty() {
        b = b.header(header::COOKIE, cookies);
    }
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    app.clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

fn location(r: &Response) -> String {
    r.headers()
        .get(header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

// ------------------------------------------------------------------ local

#[tokio::test]
async fn local_mode_requires_sign_in_on_every_page() {
    let (rt, _) = local_rt(&[]).await;
    let app = app(rt.clone());
    for path in [
        "/ui",
        "/ui/resources",
        "/ui/settings/users",
        "/ui/e/lab/data",
    ] {
        let r = send(&app, Method::GET, path, "", &[]).await;
        assert_eq!(r.status(), StatusCode::SEE_OTHER, "{path}");
        assert!(
            location(&r).starts_with("/ui/login?next="),
            "{path}: {}",
            location(&r)
        );
    }
    // htmx gets HX-Redirect; a form post without a session gets 401.
    let r = send(
        &app,
        Method::GET,
        "/ui/resources",
        "",
        &[("hx-request", "true")],
    )
    .await;
    assert!(r.headers().contains_key("hx-redirect"));
    let r = send(&app, Method::POST, "/ui/anything", "", &[]).await;
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    // Public paths stay reachable.
    for path in ["/ui/login", "/ui/assets/app.css", "/ui/callback"] {
        assert_eq!(
            send(&app, Method::GET, path, "", &[]).await.status(),
            StatusCode::OK,
            "{path}"
        );
    }
}

#[tokio::test]
async fn local_sign_in_session_roles_and_logout() {
    let (rt, _) = local_rt(&[]).await;
    add_user(&rt, "vera", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    add_user(&rt, "eddie", SystemRole::User, "tidy-Lantern-41-orbit").await;
    add_user(&rt, "ada", SystemRole::SystemAdmin, "tidy-Lantern-41-orbit").await;
    let app = app(rt.clone());

    let viewer = sign_in(&rt, "VERA", "tidy-Lantern-41-orbit").await;
    let set: Vec<String> = viewer
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    assert!(set.iter().any(|c| c.starts_with("hfs_console=")
        && c.contains("HttpOnly")
        && c.contains("SameSite=Strict")));
    assert!(
        set.iter()
            .any(|c| c.starts_with("hfs_csrf=") && !c.contains("HttpOnly"))
    );
    let vc = cookie_header(&viewer);
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &vc, &[])
            .await
            .status(),
        StatusCode::OK
    );
    // An auditor reads the users page and changes nothing on it.
    assert_eq!(
        send(&app, Method::GET, "/ui/settings/users", &vc, &[])
            .await
            .status(),
        StatusCode::OK
    );
    let csrf = csrf_of(&viewer);
    assert_eq!(
        send(
            &app,
            Method::POST,
            "/ui/settings/oidc-users",
            &vc,
            &[("origin", ORIGIN), ("x-csrf-token", &csrf)],
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let r = send(
        &app,
        Method::POST,
        "/ui/sql/view-definitions",
        &vc,
        &[("origin", ORIGIN), ("x-csrf-token", &csrf)],
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN, "viewer cannot write");

    // A user with an editor binding writes on that endpoint only.
    rt.store()
        .set_role_binding("local:eddie", "lab", ConsoleRole::Editor, "t")
        .await
        .unwrap();
    let editor = sign_in(&rt, "eddie", "tidy-Lantern-41-orbit").await;
    let ec = cookie_header(&editor);
    let et = csrf_of(&editor);
    let r = send(
        &app,
        Method::POST,
        "/ui/e/lab/data/Patient",
        &ec,
        &[("origin", ORIGIN), ("x-csrf-token", &et)],
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    let r = send(
        &app,
        Method::POST,
        "/ui/sql/view-definitions",
        &ec,
        &[("origin", ORIGIN), ("x-csrf-token", &et)],
    )
    .await;
    assert_eq!(
        r.status(),
        StatusCode::FORBIDDEN,
        "unscoped data writes need a system-admin"
    );
    assert_eq!(
        send(&app, Method::GET, "/ui/packages", &ec, &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let admin = sign_in(&rt, "ada", "tidy-Lantern-41-orbit").await;
    let ac = cookie_header(&admin);
    assert_eq!(
        send(&app, Method::GET, "/ui/settings/users", &ac, &[])
            .await
            .status(),
        StatusCode::OK
    );

    // Sign-out ends the session.
    let mut h = site_headers();
    h.insert(header::COOKIE, HeaderValue::from_str(&vc).unwrap());
    let out = rt.logout(&h).await;
    assert_eq!(out.location, "/ui/login?signed_out=1");
    assert!(
        out.cookies
            .iter()
            .any(|c| c.to_str().unwrap().contains("Max-Age=0"))
    );
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &vc, &[])
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
}

#[tokio::test]
async fn csrf_needs_same_origin_and_the_session_token() {
    let (rt, _) = local_rt(&[]).await;
    add_user(
        &rt,
        "eddie",
        SystemRole::SystemAdmin,
        "tidy-Lantern-41-orbit",
    )
    .await;
    let app = app(rt.clone());
    let set = sign_in(&rt, "eddie", "tidy-Lantern-41-orbit").await;
    let c = cookie_header(&set);
    let t = csrf_of(&set);
    // No token.
    let r = send(&app, Method::POST, "/ui/x", &c, &[("origin", ORIGIN)]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    // Wrong token.
    let r = send(
        &app,
        Method::POST,
        "/ui/x",
        &c,
        &[("origin", ORIGIN), ("x-csrf-token", "nope")],
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    // Right token, foreign origin.
    let r = send(
        &app,
        Method::POST,
        "/ui/x",
        &c,
        &[("origin", "https://evil.example"), ("x-csrf-token", &t)],
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    // Right token, no Origin/Referer at all.
    let r = send(&app, Method::POST, "/ui/x", &c, &[("x-csrf-token", &t)]).await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    // Referer is accepted in place of Origin.
    let r = send(
        &app,
        Method::POST,
        "/ui/x",
        &c,
        &[("referer", "http://hfs.test/ui/page"), ("x-csrf-token", &t)],
    )
    .await;
    assert_eq!(r.status(), StatusCode::OK);
    // Form field `_csrf` works for plain forms, and the body still reaches
    // the handler.
    let req = Request::builder()
        .method(Method::POST)
        .uri("/ui/x")
        .header(header::HOST, HOST)
        .header(header::COOKIE, &c)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("a=1&_csrf={t}")))
        .unwrap();
    let echo = Router::new()
        .route(
            "/ui/x",
            axum::routing::post(|body: String| async move { body }),
        )
        .layer(axum::middleware::from_fn(
            |request: Request, next: Next| async move {
                let rt = request
                    .extensions()
                    .get::<Arc<ConsoleAuth>>()
                    .cloned()
                    .unwrap();
                match gate(&rt, request).await {
                    GateOutcome::Pass(req, _) => next.run(*req).await,
                    other => other.into_plain_response(),
                }
            },
        ))
        .layer(axum::Extension(rt.clone()));
    let r = echo.oneshot(req).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    assert!(String::from_utf8_lossy(&body).starts_with("a=1&_csrf="));
    // Reads need no token.
    assert_eq!(
        send(&app, Method::GET, "/ui/x", &c, &[]).await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn lockout_per_account_and_generic_errors() {
    let (rt, _) = local_rt(&[("HFS_CONSOLE_LOCKOUT_FAILURES", "3")]).await;
    add_user(&rt, "bob", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    for _ in 0..2 {
        assert!(matches!(
            rt.login_password(&site_headers(), None, "bob", "wrong")
                .await,
            LoginResult::Invalid
        ));
    }
    // Third failure locks; then even the right password is refused.
    assert!(matches!(
        rt.login_password(&site_headers(), None, "bob", "wrong")
            .await,
        LoginResult::RateLimited(_)
    ));
    assert!(matches!(
        rt.login_password(&site_headers(), None, "bob", "tidy-Lantern-41-orbit")
            .await,
        LoginResult::RateLimited(_)
    ));
    // Unknown users get the same generic answer.
    let (rt2, _) = local_rt(&[]).await;
    assert!(matches!(
        rt2.login_password(&site_headers(), None, "ghost", "whatever")
            .await,
        LoginResult::Invalid
    ));
    // Cross-site posts are refused before anything else.
    let mut h = site_headers();
    h.insert(
        header::ORIGIN,
        HeaderValue::from_static("https://evil.example"),
    );
    assert!(matches!(
        rt2.login_password(&h, None, "ghost", "x").await,
        LoginResult::CrossOrigin
    ));
}

#[tokio::test]
async fn idle_and_absolute_expiry() {
    let (rt, store) = local_rt(&[]).await;
    add_user(&rt, "bob", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    let set = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&set)).unwrap(),
    );
    let r = rt.resolve(&h).await.unwrap();
    // Age the stored session past the idle lifetime.
    let mut s = r.session.clone();
    s.last_seen_unix -= 481 * 60;
    rt.put_session(&r.key, &s).await.unwrap();
    rt.cache_lock().clear();
    assert!(rt.resolve(&h).await.is_none(), "idle expiry");
    // Absolute lifetime.
    let set = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&set)).unwrap(),
    );
    let r = rt.resolve(&h).await.unwrap();
    let mut s = r.session.clone();
    s.created_unix -= 25 * 3600;
    rt.put_session(&r.key, &s).await.unwrap();
    rt.cache_lock().clear();
    assert!(rt.resolve(&h).await.is_none(), "absolute expiry");
    let _ = store;
}

#[tokio::test]
async fn disable_role_change_and_mode_switch_reach_sessions() {
    let (rt, _) = local_rt(&[]).await;
    add_user(&rt, "ada", SystemRole::SystemAdmin, "tidy-Lantern-41-orbit").await;
    let bob = add_user(&rt, "bob", SystemRole::User, "tidy-Lantern-41-orbit").await;
    let set = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&set)).unwrap(),
    );
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::User
    );
    let bob = rt
        .update_user(
            "ada",
            &bob.id,
            UserPatch {
                role: Some(SystemRole::Auditor),
                ..Default::default()
            },
            bob.revision,
        )
        .await
        .unwrap();
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::Auditor,
        "changed"
    );
    rt.update_user(
        "ada",
        &bob.id,
        UserPatch {
            disabled: Some(true),
            ..Default::default()
        },
        bob.revision,
    )
    .await
    .unwrap();
    assert!(rt.resolve(&h).await.is_none(), "disabled ends the session");
    assert!(matches!(
        rt.login_password(&site_headers(), None, "bob", "tidy-Lantern-41-orbit")
            .await,
        LoginResult::Invalid
    ));
}

#[tokio::test]
async fn forced_password_change_and_policy() {
    let (rt, _) = local_rt(&[]).await;
    add_user(&rt, "ada", SystemRole::SystemAdmin, "tidy-Lantern-41-orbit").await;
    let (u, otp) = rt
        .create_user(
            "ada",
            NewUser {
                username: "newbie".into(),
                role: Some(SystemRole::Auditor),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(u.must_change_password);
    let otp = otp.expect("generated one-time password");
    let set = match rt
        .login_password(&site_headers(), None, "newbie", &otp)
        .await
    {
        LoginResult::Success {
            cookies,
            must_change_password,
        } => {
            assert!(must_change_password);
            cookies
        }
        other => panic!("{other:?}"),
    };
    let app = app(rt.clone());
    let c = cookie_header(&set);
    let r = send(&app, Method::GET, "/ui/resources", &c, &[]).await;
    assert_eq!(location(&r), "/ui/account/password");
    assert_eq!(
        send(&app, Method::GET, "/ui/account/password", &c, &[])
            .await
            .status(),
        StatusCode::OK
    );
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, HeaderValue::from_str(&c).unwrap());
    let resolved = rt.resolve(&h).await.unwrap();
    assert!(matches!(
        rt.change_own_password(&resolved, &otp, "short").await,
        Err(ConsoleError::Policy(PolicyViolation::TooShort(12)))
    ));
    assert!(matches!(
        rt.change_own_password(&resolved, "wrong", "a-Much-better-pass-9")
            .await,
        Err(ConsoleError::Invalid(_))
    ));
    rt.change_own_password(&resolved, &otp, "a-Much-better-pass-9")
        .await
        .unwrap();
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &c, &[])
            .await
            .status(),
        StatusCode::OK
    );
    // Reset: one-time password again, sessions end.
    let otp2 = rt.reset_password("ada", &u.id).await.unwrap();
    assert_ne!(otp, otp2);
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &c, &[])
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    // Usernames: reserved and malformed are refused; policy on given passwords.
    for bad in ["admin", "ADMIN", "", "has space", "anonymous"] {
        assert!(
            matches!(
                rt.create_user(
                    "ada",
                    NewUser {
                        username: bad.into(),
                        ..Default::default()
                    }
                )
                .await,
                Err(ConsoleError::Invalid(_))
            ),
            "{bad}"
        );
    }
    assert!(matches!(
        rt.create_user(
            "ada",
            NewUser {
                username: "x1".into(),
                password: Some("unbelievable".into()),
                ..Default::default()
            }
        )
        .await,
        Err(ConsoleError::Policy(PolicyViolation::Common))
    ));
}

// -------------------------------------------------------------- break-glass

#[tokio::test]
async fn break_glass_works_in_every_mode_and_can_be_disabled() {
    for mode in ["none", "local", "oidc"] {
        let mut pairs = vec![("HFS_CONSOLE_AUTH_MODE", mode)];
        if mode == "oidc" {
            pairs.push(("HFS_CONSOLE_OIDC_ISSUER", "https://idp.example"));
            pairs.push(("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"));
        }
        let (rt, _) = runtime(env(&pairs), Some(BG), opts()).await;
        let set = sign_in(&rt, "admin", BG).await;
        assert!(
            set.iter()
                .any(|c| c.to_str().unwrap().starts_with("hfs_admin=")),
            "{mode}: legacy admin session too"
        );
        let app = app(rt.clone());
        let c = cookie_header(&set);
        assert_eq!(
            send(&app, Method::GET, "/ui/settings/auth", &c, &[])
                .await
                .status(),
            StatusCode::OK,
            "{mode}"
        );
        assert!(matches!(
            rt.login_password(&site_headers(), None, "admin", "wrong")
                .await,
            LoginResult::Invalid
        ));
    }
    let (rt, _) = runtime(
        env(&[
            ("HFS_CONSOLE_AUTH_MODE", "local"),
            ("HFS_CONSOLE_BREAK_GLASS", "false"),
        ]),
        Some(BG),
        opts(),
    )
    .await;
    assert!(!rt.break_glass_available());
    assert!(matches!(
        rt.login_password(&site_headers(), None, "admin", BG).await,
        LoginResult::Invalid
    ));
    // No password configured: no break-glass.
    let (rt, _) = runtime(env(&[("HFS_CONSOLE_AUTH_MODE", "local")]), None, opts()).await;
    assert!(!rt.break_glass_available());
}

// ------------------------------------------------------------------- none

#[tokio::test]
async fn none_mode_is_todays_console() {
    let (rt, _) = runtime(env(&[]), Some(BG), opts()).await;
    assert_eq!(rt.mode(), ConsoleAuthMode::None);
    let app = app(rt.clone());
    assert_eq!(
        send(&app, Method::GET, "/ui", "", &[]).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", "", &[])
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::POST, "/ui/editor/render", "", &[])
            .await
            .status(),
        StatusCode::OK,
        "previews open"
    );
    let r = send(&app, Method::GET, "/ui/packages", "", &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert!(
        location(&r).starts_with("/ui/login?local=1&next="),
        "{}",
        location(&r)
    );
    assert_eq!(
        send(&app, Method::POST, "/ui/sql/queries", "", &[])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    // Local accounts cannot sign in outside mode local.
    assert!(matches!(
        rt.login_password(&site_headers(), None, "bob", "tidy-Lantern-41-orbit")
            .await,
        LoginResult::Invalid
    ));
    // anonymousRole none = sign-in required even in mode none.
    let (rt, _) = runtime(
        env(&[("HFS_CONSOLE_ANONYMOUS_ROLE", "none")]),
        Some(BG),
        opts(),
    )
    .await;
    let r = send(&app_of(rt), Method::GET, "/ui", "", &[]).await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
}

fn app_of(rt: Arc<ConsoleAuth>) -> Router {
    app(rt)
}

#[tokio::test]
async fn endpoint_bindings_raise_or_lower_the_role_per_endpoint() {
    let (rt, store) = local_rt(&[]).await;
    add_user(&rt, "bob", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    store
        .set_role_binding("local:bob", "lab", ConsoleRole::Editor, "t")
        .await
        .unwrap();
    let app = app(rt.clone());
    let set = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    let c = cookie_header(&set);
    let t = csrf_of(&set);
    let w = [("origin", ORIGIN), ("x-csrf-token", t.as_str())];
    assert_eq!(
        send(&app, Method::POST, "/ui/e/lab/data/Patient", &c, &w)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::POST, "/ui/e/other/data/Patient", &c, &w)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, Method::POST, "/ui/e/lab/security", &c, &w)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}

// -------------------------------------------------------------- admin API

#[tokio::test]
async fn admin_api_accepts_console_admins_with_csrf_and_break_glass_basic() {
    let (rt, _) = local_rt(&[]).await;
    add_user(&rt, "ada", SystemRole::SystemAdmin, "tidy-Lantern-41-orbit").await;
    add_user(&rt, "eddie", SystemRole::User, "tidy-Lantern-41-orbit").await;
    let app = app(rt.clone());
    assert_eq!(
        send(&app, Method::GET, "/admin/packages", "", &[])
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let ed = cookie_header(&sign_in(&rt, "eddie", "tidy-Lantern-41-orbit").await);
    assert_eq!(
        send(&app, Method::GET, "/admin/packages", &ed, &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let set = sign_in(&rt, "ada", "tidy-Lantern-41-orbit").await;
    let ac = cookie_header(&set);
    let r = send(&app, Method::GET, "/admin/packages", &ac, &[]).await;
    assert_eq!(r.status(), StatusCode::OK);
    let body = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
    assert_eq!(
        &body[..],
        b"local:ada",
        "AdminUser stamped for the audit agent"
    );
    assert_eq!(
        send(
            &app,
            Method::POST,
            "/admin/packages",
            &ac,
            &[("origin", ORIGIN)]
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let t = csrf_of(&set);
    assert_eq!(
        send(
            &app,
            Method::POST,
            "/admin/packages",
            &ac,
            &[("origin", ORIGIN), ("x-csrf-token", &t)]
        )
        .await
        .status(),
        StatusCode::OK
    );
    // Break-glass credentials for scripts.
    let basic = format!("Basic {}", STANDARD.encode(format!("admin:{BG}")));
    assert_eq!(
        send(
            &app,
            Method::POST,
            "/admin/packages",
            "",
            &[("authorization", &basic)]
        )
        .await
        .status(),
        StatusCode::OK
    );
    let bad = format!("Basic {}", STANDARD.encode("admin:nope"));
    assert_eq!(
        send(
            &app,
            Method::GET,
            "/admin/packages",
            "",
            &[("authorization", &bad)]
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    // The legacy admin cookie alone is not a console credential.
    assert_eq!(
        send(
            &app,
            Method::GET,
            "/admin/packages",
            "hfs_admin=whatever",
            &[]
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
}

async fn api_call(
    app: &Router,
    method: Method,
    path: &str,
    body: Option<serde_json::Value>,
    if_match: Option<u64>,
) -> (StatusCode, HeaderMap, serde_json::Value) {
    let basic = format!("Basic {}", STANDARD.encode(format!("admin:{BG}")));
    let mut b = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, HOST)
        .header(header::AUTHORIZATION, basic);
    if let Some(r) = if_match {
        b = b.header(header::IF_MATCH, format!("\"{r}\""));
    }
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status();
    let headers = r.headers().clone();
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    let v = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, headers, v)
}

fn api_app(rt: Arc<ConsoleAuth>) -> Router {
    api::router(rt.clone())
        .layer(axum::middleware::from_fn_with_state(
            crate::Guard {
                gate: rt.break_glass_gate().clone(),
                protects: |_, p| crate::under(p, "/admin"),
                style: crate::Style::Api { fhir: true },
            },
            crate::guard,
        ))
        .layer(axum::Extension(rt))
}

#[tokio::test]
async fn admin_api_settings_and_users() {
    let (rt, _) = runtime(
        env(&[("HFS_CONSOLE_SESSION_IDLE_MINUTES", "60")]),
        Some(BG),
        opts(),
    )
    .await;
    let app = api_app(rt.clone());
    // Unauthenticated: refused by the guard.
    let r = app
        .clone()
        .oneshot(
            Request::get("/admin/console/settings")
                .header(header::HOST, HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    // The router itself refuses a request no guard admitted.
    let bare = api::router(rt.clone());
    let r = bare
        .oneshot(
            Request::get("/admin/console/settings")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    let (s, h, v) = api_call(&app, Method::GET, "/admin/console/settings", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::ETAG], "\"0\"");
    assert_eq!(v["effective"]["mode"], "none");
    assert_eq!(v["effective"]["sessionIdleMinutes"], 60);
    assert!(
        v["pinned"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("sessionIdleMinutes"))
    );

    let mut body = v["effective"].clone();
    // No If-Match: 428.
    assert_eq!(
        api_call(
            &app,
            Method::PUT,
            "/admin/console/settings",
            Some(body.clone()),
            None
        )
        .await
        .0,
        StatusCode::PRECONDITION_REQUIRED
    );
    // Pinned field changed: 422 naming it.
    body["sessionIdleMinutes"] = serde_json::json!(30);
    let (s, _, v) = api_call(
        &app,
        Method::PUT,
        "/admin/console/settings",
        Some(body.clone()),
        Some(0),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v["issue"][0]["expression"][0], "sessionIdleMinutes");
    // Switching to local without an admin account: refused.
    body["sessionIdleMinutes"] = serde_json::json!(60);
    body["mode"] = serde_json::json!("local");
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        "/admin/console/settings",
        Some(body.clone()),
        Some(0),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    // The former global role names are refused, not silently mapped.
    let (s, _, _) = api_call(
        &app,
        Method::POST,
        "/admin/console/users",
        Some(serde_json::json!({"username": "ada", "role": "admin"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    // Create a system-admin through the API, then switch.
    let (s, h, v) = api_call(
        &app,
        Method::POST,
        "/admin/console/users",
        Some(serde_json::json!({"username": "ada", "role": "system-admin"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert!(h.contains_key(header::ETAG));
    let otp = v["oneTimePassword"].as_str().unwrap().to_string();
    assert!(v["user"].get("passwordHash").is_none());
    let id = v["user"]["id"].as_str().unwrap().to_string();
    let (s, h, _) = api_call(
        &app,
        Method::PUT,
        "/admin/console/settings",
        Some(body.clone()),
        Some(0),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h[header::ETAG], "\"1\"");
    assert_eq!(rt.mode(), ConsoleAuthMode::Local);
    // Stale revision: 412.
    assert_eq!(
        api_call(
            &app,
            Method::PUT,
            "/admin/console/settings",
            Some(body.clone()),
            Some(0)
        )
        .await
        .0,
        StatusCode::PRECONDITION_FAILED
    );
    // A client secret cannot be stored without a key ring.
    let mut with_oidc = body.clone();
    with_oidc["oidc"] = serde_json::json!({"issuer": "https://idp.example", "clientId": "c"});
    with_oidc["secrets"] = serde_json::json!({"oidc.clientSecret": {"set": "x"}});
    let (s, _, v) = api_call(
        &app,
        Method::PUT,
        "/admin/console/settings",
        Some(with_oidc),
        Some(1),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // Users: get, update with If-Match, last-admin rule, reset, delete.
    let (s, h, _) = api_call(
        &app,
        Method::GET,
        &format!("/admin/console/users/{id}"),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let rev: u64 = h[header::ETAG]
        .to_str()
        .unwrap()
        .trim_matches('"')
        .parse()
        .unwrap();
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        &format!("/admin/console/users/{id}"),
        Some(serde_json::json!({"role": "auditor"})),
        Some(rev),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "last admin");
    let (s, _, v) = api_call(
        &app,
        Method::PUT,
        &format!("/admin/console/users/{id}"),
        Some(serde_json::json!({"displayName": "Ada L."})),
        Some(rev),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["displayName"], "Ada L.");
    let (s, _, v) = api_call(
        &app,
        Method::POST,
        &format!("/admin/console/users/{id}/$reset-password"),
        None,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_ne!(v["oneTimePassword"].as_str().unwrap(), otp);
    let (s, _, v) = api_call(
        &app,
        Method::POST,
        "/admin/console/users",
        Some(serde_json::json!({"username": "Ada"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    assert_eq!(
        api_call(
            &app,
            Method::DELETE,
            &format!("/admin/console/users/{id}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (_, _, v) = api_call(&app, Method::GET, "/admin/console/users", None, None).await;
    assert_eq!(v["users"].as_array().unwrap().len(), 1);
    // Bindings and sessions.
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        "/admin/console/bindings/local%3Aada/lab",
        Some(serde_json::json!({"role": "editor"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, v) = api_call(&app, Method::GET, "/admin/console/bindings", None, None).await;
    assert_eq!(v["bindings"][0]["subject"], "local:ada");
    assert_eq!(
        api_call(
            &app,
            Method::DELETE,
            "/admin/console/bindings/local%3Aada/lab",
            None,
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let _ = sign_in(&rt, "admin", BG).await;
    let (_, _, v) = api_call(&app, Method::GET, "/admin/console/sessions", None, None).await;
    let key = v["sessions"][0]["key"].as_str().unwrap().to_string();
    assert_eq!(
        api_call(
            &app,
            Method::DELETE,
            &format!("/admin/console/sessions/{key}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        api_call(
            &app,
            Method::DELETE,
            &format!("/admin/console/sessions/{key}"),
            None,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn mode_none_refuses_break_glass_off_and_anonymous_admin() {
    let (rt, _) = runtime(env(&[]), Some(BG), opts()).await;
    let mut s = rt.settings();
    s.break_glass = false;
    assert!(matches!(
        rt.save_settings("t", s, SecretInput::Keep, 0, OidcSwitchCheck::Probe)
            .await,
        Err(ConsoleError::Invalid(_))
    ));
    let mut s = rt.settings();
    s.anonymous_role = Some(SystemRole::SystemAdmin);
    assert!(matches!(
        rt.save_settings("t", s, SecretInput::Keep, 0, OidcSwitchCheck::Probe)
            .await,
        Err(ConsoleError::Invalid(_))
    ));
}

// ------------------------------------------------------------------- OIDC

/// An issued code: PKCE challenge, nonce, roles.
type IssuedCode = (String, String, Vec<String>);

#[derive(Default)]
struct IdpState {
    /// code → issued code
    codes: Mutex<std::collections::HashMap<String, IssuedCode>>,
    refreshes: Mutex<u32>,
    refresh_roles: Mutex<Vec<String>>,
    /// Claims merged into every ID token issued next (`sub`, `email`,
    /// `email_verified`, …); `Null` = none.
    claims: Mutex<serde_json::Value>,
}

fn jwt(claims: serde_json::Value) -> String {
    format!(
        "{}.{}.sig",
        URL_SAFE_NO_PAD.encode(br#"{"alg":"none"}"#),
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap())
    )
}

/// An in-process OpenID provider: discovery, token endpoint (code with PKCE
/// check, refresh), end-session. Returns its base URL.
async fn mock_idp(state: Arc<IdpState>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let issuer = base.clone();
    let app = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get({
                let base = base.clone();
                move || async move {
                    axum::Json(serde_json::json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"),
                        "end_session_endpoint": format!("{base}/logout"),
                    }))
                }
            }),
        )
        .route(
            "/token",
            axum::routing::post({
                let state = state.clone();
                move |form: axum::Form<std::collections::HashMap<String, String>>| {
                    let state = state.clone();
                    let issuer = issuer.clone();
                    async move {
                        let now = unix_now();
                        let f = form.0;
                        let (sub_roles, nonce) = match f.get("grant_type").map(String::as_str) {
                            Some("authorization_code") => {
                                let code = f.get("code").cloned().unwrap_or_default();
                                let Some((challenge, nonce, roles)) = state.codes.lock().unwrap().remove(&code) else {
                                    return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error": "invalid_grant"}))).into_response();
                                };
                                let verifier = f.get("code_verifier").cloned().unwrap_or_default();
                                if helios_auth::code_challenge_s256(&verifier) != challenge {
                                    return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error": "invalid_grant", "error_description": "PKCE"}))).into_response();
                                }
                                (roles, Some(nonce))
                            }
                            Some("refresh_token") => {
                                *state.refreshes.lock().unwrap() += 1;
                                if f.get("refresh_token").map(String::as_str) != Some("rt-1") {
                                    return (StatusCode::BAD_REQUEST, axum::Json(serde_json::json!({"error": "invalid_grant"}))).into_response();
                                }
                                (state.refresh_roles.lock().unwrap().clone(), None)
                            }
                            _ => return StatusCode::BAD_REQUEST.into_response(),
                        };
                        let mut id = serde_json::json!({
                            "iss": issuer, "aud": "hfs-web", "sub": "user-1", "exp": now + 300,
                            "name": "Olive IdP", "groups": sub_roles,
                        });
                        if let Some(n) = nonce {
                            id["nonce"] = serde_json::json!(n);
                        }
                        if let Some(extra) = state.claims.lock().unwrap().as_object() {
                            for (k, v) in extra {
                                id[k] = v.clone();
                            }
                        }
                        axum::Json(serde_json::json!({
                            "access_token": jwt(serde_json::json!({"sub": "user-1", "realm_access": {"roles": sub_roles}})),
                            "id_token": jwt(id),
                            "refresh_token": "rt-1",
                            "expires_in": 1,
                        }))
                        .into_response()
                    }
                }
            }),
        );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    base
}

/// The browser's trip to the IdP: parse the authorize URL and issue a code.
fn authorize(state: &IdpState, url: &str, roles: &[&str]) -> (String, String) {
    let u = url::Url::parse(url).unwrap();
    let q: std::collections::HashMap<String, String> = u.query_pairs().into_owned().collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["redirect_uri"], "http://hfs.test/ui/callback");
    let code = format!("code-{}", helios_auth::random_token(8));
    state.codes.lock().unwrap().insert(
        code.clone(),
        (
            q["code_challenge"].clone(),
            q["nonce"].clone(),
            roles.iter().map(|s| s.to_string()).collect(),
        ),
    );
    (code, q["state"].clone())
}

async fn oidc_rt(idp: &str, extra: &[(&str, &str)]) -> Arc<ConsoleAuth> {
    let mut pairs = vec![
        ("HFS_CONSOLE_AUTH_MODE", "oidc"),
        ("HFS_CONSOLE_OIDC_ISSUER", idp),
        ("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"),
        ("HFS_CONSOLE_OIDC_ROLE_CLAIM", "groups"),
        ("HFS_CONSOLE_OIDC_ADMIN_VALUES", "hfs-admin"),
        ("HFS_CONSOLE_OIDC_EDITOR_VALUES", "hfs-editor"),
    ];
    pairs.extend_from_slice(extra);
    runtime(env(&pairs), Some(BG), opts()).await.0
}

fn with_cookie(set: &HeaderValue) -> HeaderMap {
    let mut h = site_headers();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(set.to_str().unwrap().split(';').next().unwrap()).unwrap(),
    );
    h
}

#[tokio::test(flavor = "multi_thread")]
async fn oidc_code_pkce_flow_role_mapping_refresh_and_logout() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let rt = oidc_rt(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "none")]).await;
    // The mock's access tokens live one second, so every resolve refreshes.
    *idp_state.refresh_roles.lock().unwrap() = vec!["hfs-editor".into()];

    let (pending, url) = rt
        .begin_oidc(&site_headers(), "/ui/resources", None)
        .await
        .unwrap();
    let pc = pending.to_str().unwrap().to_string();
    assert!(
        pc.starts_with("hfs_console_login=")
            && pc.contains("SameSite=Lax")
            && pc.contains("HttpOnly")
    );
    let (code, state) = authorize(&idp_state, &url, &["hfs-editor"]);
    // Wrong state is refused (and consumes the pending login).
    let h = with_cookie(&pending);
    assert!(matches!(
        rt.complete_oidc(&h, None, Some(&code), Some("forged"), None)
            .await,
        OidcOutcome::Failed(_)
    ));
    // Start again: success.
    let (pending, url) = rt
        .begin_oidc(&site_headers(), "/ui/resources", None)
        .await
        .unwrap();
    let (code, state2) = authorize(&idp_state, &url, &["hfs-editor"]);
    assert_ne!(state, state2);
    let h = with_cookie(&pending);
    let cookies = match rt
        .complete_oidc(&h, None, Some(&code), Some(&state2), None)
        .await
    {
        OidcOutcome::Success { cookies, next } => {
            assert_eq!(next, "/ui/resources");
            cookies
        }
        other => panic!("{other:?}"),
    };
    // Replay of the same callback is refused.
    assert!(matches!(
        rt.complete_oidc(&h, None, Some(&code), Some(&state2), None)
            .await,
        OidcOutcome::Failed(_)
    ));
    let mut sh = HeaderMap::new();
    sh.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&cookies)).unwrap(),
    );
    let r = rt.resolve(&sh).await.unwrap();
    // The legacy editor mapping signs in read-only (auditor).
    assert_eq!(r.principal.role, SystemRole::Auditor);
    assert_eq!(r.principal.display_name, "Olive IdP");
    assert_eq!(r.principal.subject, format!("oidc:{idp}|user-1"));

    // The access token expired (expires_in 1): the next resolve refreshes and
    // re-maps the role from the new tokens.
    *idp_state.refresh_roles.lock().unwrap() = vec!["hfs-admin".into()];
    tokio::time::sleep(Duration::from_millis(50)).await;
    let r = rt.resolve(&sh).await.unwrap();
    assert!(*idp_state.refreshes.lock().unwrap() >= 1);
    assert_eq!(r.principal.role, SystemRole::SystemAdmin);
    // A refresh whose tokens map to no role ends the session.
    *idp_state.refresh_roles.lock().unwrap() = vec!["nobody".into()];
    let mut s = r.session.clone();
    s.oidc.as_mut().unwrap().access_expires_unix = 0;
    rt.put_session(&r.key, &s).await.unwrap();
    rt.cache_lock().clear();
    assert!(rt.resolve(&sh).await.is_none());

    // Sign-out sends the browser to the IdP's end-session endpoint.
    *idp_state.refresh_roles.lock().unwrap() = vec!["hfs-admin".into()];
    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let (code, st) = authorize(&idp_state, &url, &["hfs-admin"]);
    let OidcOutcome::Success { cookies, .. } = rt
        .complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
        .await
    else {
        panic!()
    };
    let mut lh = site_headers();
    lh.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&cookies)).unwrap(),
    );
    let out = rt.logout(&lh).await;
    assert!(
        out.location.starts_with(&format!("{idp}/logout?")),
        "{}",
        out.location
    );
    assert!(out.location.contains("id_token_hint="));
}

/// A changed role mapping takes effect on live OIDC sessions without waiting
/// for the IdP token to expire: the role is re-mapped from the claim values
/// the session signed in with; no role (or another claim path) ends it.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_sessions_follow_a_changed_role_mapping() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let rt = oidc_rt(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "none")]).await;
    // The mock's access tokens live one second: a refresh keeps the editor role.
    *idp_state.refresh_roles.lock().unwrap() = vec!["hfs-editor".into()];
    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let (code, st) = authorize(&idp_state, &url, &["hfs-editor"]);
    let OidcOutcome::Success { cookies, .. } = rt
        .complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
        .await
    else {
        panic!()
    };
    let mut sh = HeaderMap::new();
    sh.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&cookies)).unwrap(),
    );
    let r = rt.resolve(&sh).await.unwrap();
    assert_eq!(r.principal.role, SystemRole::Auditor);
    let tokens = r.session.oidc.clone().unwrap();
    assert_eq!(tokens.role_claim.as_deref(), Some("groups"));
    assert_eq!(tokens.role_values, vec!["hfs-editor".to_string()]);
    assert!(tokens.mapping_fp.is_some());

    // The session was mapped under another mapping (it said admin then);
    // the IdP token is still valid, so no refresh happens.
    let stale = |values: &[&str], claim: &str| {
        let mut s = r.session.clone();
        s.role = SystemRole::SystemAdmin;
        let t = s.oidc.as_mut().unwrap();
        t.access_expires_unix = i64::MAX / 2;
        t.mapping_fp = Some("an-older-mapping".into());
        t.role_claim = Some(claim.into());
        t.role_values = values.iter().map(|v| v.to_string()).collect();
        s
    };
    let refreshes = *idp_state.refreshes.lock().unwrap();
    rt.put_session(&r.key, &stale(&["hfs-editor"], "groups"))
        .await
        .unwrap();
    rt.cache_lock().clear();
    let again = rt.resolve(&sh).await.unwrap();
    assert_eq!(
        again.principal.role,
        SystemRole::Auditor,
        "re-mapped under the current mapping"
    );
    assert_eq!(
        *idp_state.refreshes.lock().unwrap(),
        refreshes,
        "no IdP round trip"
    );

    // Values the current mapping does not map: the session ends.
    rt.put_session(&r.key, &stale(&["staff"], "groups"))
        .await
        .unwrap();
    rt.cache_lock().clear();
    assert!(rt.resolve(&sh).await.is_none());
}

/// No mapped claim value: the default role decides — refused when unset,
/// `none`, invalid or an administrator role (fail closed); `user` only when
/// set explicitly (signed in, no endpoint until bound to one).
#[tokio::test(flavor = "multi_thread")]
async fn oidc_without_a_matching_role_is_refused_unless_user_is_set() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    for refused in [
        &[][..],
        &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "none")][..],
        &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "bogus")][..],
        &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "admin")][..],
        &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "system-admin")][..],
    ] {
        let rt = oidc_rt(&idp, refused).await;
        let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
        let (code, st) = authorize(&idp_state, &url, &["staff"]);
        assert!(
            matches!(
                rt.complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
                    .await,
                OidcOutcome::NoAccess { .. }
            ),
            "{refused:?}"
        );
    }
    let rt = oidc_rt(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "user")]).await;
    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let (code, st) = authorize(&idp_state, &url, &["staff"]);
    let cookies = match rt
        .complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
        .await
    {
        OidcOutcome::Success { cookies, .. } => cookies,
        other => panic!("{other:?}"),
    };
    let mut sh = HeaderMap::new();
    sh.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&cookies)).unwrap(),
    );
    let p = rt.resolve(&sh).await.unwrap().principal;
    assert_eq!(p.role, SystemRole::User);
    assert!(!p.can_see("lab"), "a user sees no endpoint until bound");
    // A legacy viewer default reads as auditor, never more.
    let rt = oidc_rt(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "viewer")]).await;
    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let (code, st) = authorize(&idp_state, &url, &["staff"]);
    assert!(matches!(
        rt.complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
            .await,
        OidcOutcome::Success { .. }
    ));
    // IdP error and missing pending cookie.
    assert!(matches!(
        rt.complete_oidc(&site_headers(), None, None, None, Some("access_denied"))
            .await,
        OidcOutcome::Failed(_)
    ));
    assert!(matches!(
        rt.complete_oidc(&site_headers(), None, Some("c"), Some("s"), None)
            .await,
        OidcOutcome::Failed(_)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn switching_to_oidc_in_the_console_needs_a_passed_test_sign_in() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    // Console-typed issuer: the outbound policy must allow the loopback IdP.
    let mut o = opts();
    o.outbound = helios_endpoints::OutboundPolicy::parse("127.0.0.1/32");
    let (rt, _) = runtime(env(&[]), Some(BG), o).await;
    let admin = sign_in(&rt, "admin", BG).await;
    let mut ah = site_headers();
    ah.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&admin)).unwrap(),
    );
    let admin_session = rt.resolve(&ah).await.unwrap();

    // Save the OIDC client while staying in mode none.
    let mut s = rt.settings();
    s.oidc = Some(helios_endpoints::console::OidcClientSettings {
        issuer: idp.clone(),
        client_id: "hfs-web".into(),
        client_secret: None,
        scopes: "openid profile".into(),
        authorization_endpoint: None,
        token_endpoint: None,
        end_session_endpoint: None,
        role_claim: "groups".into(),
        role_mapping: helios_endpoints::console::RoleMapping {
            admin: vec!["hfs-admin".into()],
            ..Default::default()
        },
        default_role: None,
    });
    let rev = rt
        .save_settings(
            "admin",
            s.clone(),
            SecretInput::Keep,
            0,
            OidcSwitchCheck::Tested(None),
        )
        .await
        .unwrap();
    // Switch without a test: refused.
    let mut sw = s.clone();
    sw.mode = ConsoleAuthMode::Oidc;
    assert!(matches!(
        rt.save_settings(
            "admin",
            sw.clone(),
            SecretInput::Keep,
            rev,
            OidcSwitchCheck::Tested(None)
        )
        .await,
        Err(ConsoleError::Forbidden(_))
    ));
    // Test sign-in round trip in the admin's session.
    let (pending, url) = rt
        .begin_oidc(&ah, "/ui/settings/auth", Some(&admin_session.key))
        .await
        .unwrap();
    let (code, st) = authorize(&idp_state, &url, &["hfs-admin"]);
    match rt
        .complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
        .await
    {
        OidcOutcome::Tested { role, .. } => assert_eq!(role, Some(SystemRole::SystemAdmin)),
        other => panic!("{other:?}"),
    }
    let passed = rt.resolve(&ah).await.unwrap().session.oidc_test_passed;
    assert_eq!(passed, rt.oidc_fingerprint());
    rt.save_settings(
        "admin",
        sw,
        SecretInput::Keep,
        rev,
        OidcSwitchCheck::Tested(passed),
    )
    .await
    .unwrap();
    assert_eq!(rt.mode(), ConsoleAuthMode::Oidc);
    // The break-glass session survives the switch.
    assert!(rt.resolve(&ah).await.is_some());

    // A strict policy refuses the loopback IdP for console-typed issuers.
    let (strict, _) = runtime(env(&[]), Some(BG), opts()).await;
    let o = s.oidc.clone().unwrap();
    assert!(strict.probe_oidc(&o).await.is_err());
}

#[tokio::test]
async fn resolver_trait_reads_the_cookie_header() {
    let (rt, _) = local_rt(&[]).await;
    add_user(&rt, "bob", SystemRole::User, "tidy-Lantern-41-orbit").await;
    let set = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    let resolver: Arc<dyn helios_endpoints::console::ConsoleSessionResolver> = rt.clone();
    let p = resolver.resolve(&cookie_header(&set)).await.unwrap();
    assert_eq!(p.subject, "local:bob");
    assert_eq!(p.role, SystemRole::User);
    assert!(resolver.resolve("hfs_console=bogus").await.is_none());
    assert!(resolver.resolve("").await.is_none());
}

#[tokio::test]
async fn client_secret_is_sealed_and_rewrapped_under_the_active_key() {
    let k1 = helios_endpoints::SecretKeyRing::generate_spec("k1");
    let k2 = helios_endpoints::SecretKeyRing::generate_spec("k2");
    let ring1 = Arc::new(helios_endpoints::SecretKeyRing::parse(&k1).unwrap());
    let ring2 = Arc::new(helios_endpoints::SecretKeyRing::parse(&format!("{k2},{k1}")).unwrap());
    let store = Arc::new(memory::MemoryConsoleStore::new());
    let make = |ring: Arc<helios_endpoints::SecretKeyRing>| {
        let store = store.clone();
        async move {
            ConsoleAuth::new(
                env(&[]),
                store,
                Arc::new(MemorySessionStore::default()),
                Arc::new(crate::store::testing::MemoryStore::default()),
                AdminGate::Open,
                ConsoleOptions {
                    key_ring: Some(ring),
                    ..opts()
                },
            )
            .await
        }
    };
    let a = make(ring1).await;
    let mut s = a.settings();
    s.oidc = Some(helios_endpoints::console::OidcClientSettings {
        issuer: "https://idp.example".into(),
        client_id: "c".into(),
        client_secret: None,
        scopes: "openid".into(),
        authorization_endpoint: None,
        token_endpoint: None,
        end_session_endpoint: None,
        role_claim: "roles".into(),
        role_mapping: Default::default(),
        default_role: None,
    });
    a.save_settings(
        "t",
        s,
        SecretInput::Set("top-secret".into()),
        0,
        OidcSwitchCheck::Probe,
    )
    .await
    .unwrap();
    let sealed = a
        .stored_settings()
        .0
        .unwrap()
        .oidc
        .unwrap()
        .client_secret
        .unwrap();
    assert_eq!(sealed.key_id(), "k1");
    assert!(!sealed.envelope().contains("top-secret"));
    // The API never shows it.
    let shown = api::redacted_settings(&a.settings()).to_string();
    assert!(
        !shown.contains(sealed.envelope()) && !shown.contains("top-secret"),
        "{shown}"
    );
    assert_eq!(
        a.rewrap_secrets("t").await.unwrap(),
        0,
        "already under the active key"
    );
    // Rotate: k2 active, k1 still readable.
    let b = make(ring2.clone()).await;
    assert_eq!(b.rewrap_secrets("t").await.unwrap(), 1);
    let resealed = b
        .stored_settings()
        .0
        .unwrap()
        .oidc
        .unwrap()
        .client_secret
        .unwrap();
    assert_eq!(resealed.key_id(), "k2");
    assert_eq!(
        ring2
            .open(&resealed, settings::CLIENT_SECRET_AAD)
            .unwrap()
            .expose_str(),
        Some("top-secret")
    );
    // Keep leaves it, Clear removes it.
    let s = b.stored_settings().0.unwrap();
    let rev = b.stored_settings().1;
    b.save_settings(
        "t",
        s.clone(),
        SecretInput::Keep,
        rev,
        OidcSwitchCheck::Probe,
    )
    .await
    .unwrap();
    assert!(
        b.stored_settings()
            .0
            .unwrap()
            .oidc
            .unwrap()
            .client_secret
            .is_some()
    );
    b.save_settings("t", s, SecretInput::Clear, rev + 1, OidcSwitchCheck::Probe)
        .await
        .unwrap();
    assert!(
        b.stored_settings()
            .0
            .unwrap()
            .oidc
            .unwrap()
            .client_secret
            .is_none()
    );
}

#[tokio::test]
async fn admin_api_viewers_read_endpoints_only() {
    let (rt, store) = local_rt(&[]).await;
    let v = add_user(&rt, "vera", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    store
        .set_role_binding("local:vera", "lab", ConsoleRole::Admin, "t")
        .await
        .unwrap();
    let app = app(rt.clone());
    let set = sign_in(&rt, "vera", "tidy-Lantern-41-orbit").await;
    let c = cookie_header(&set);
    let t = csrf_of(&set);
    let w = [("origin", ORIGIN), ("x-csrf-token", t.as_str())];
    assert_eq!(
        send(&app, Method::GET, "/admin/endpoints", &c, &[])
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::PUT, "/admin/endpoints/lab", &c, &w)
            .await
            .status(),
        StatusCode::OK,
        "endpoint admin binding"
    );
    assert_eq!(
        send(&app, Method::DELETE, "/admin/endpoints/lab", &c, &w)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    // An auditor reads the user directory (not sessions or settings).
    assert_eq!(
        send(&app, Method::GET, "/admin/console/users", &c, &[])
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        send(&app, Method::GET, "/admin/console/sessions", &c, &[])
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, HeaderValue::from_str(&c).unwrap());
    assert!(matches!(
        rt.authorize_admin_request(&Method::GET, "/admin/endpoints/lab", &h)
            .await,
        Some(Ok(_))
    ));
    assert!(matches!(
        rt.authorize_admin_request(&Method::POST, "/admin/endpoints", &h)
            .await,
        Some(Err(_))
    ));
    assert!(
        rt.authorize_admin_request(&Method::GET, "/admin/endpoints", &HeaderMap::new())
            .await
            .is_none()
    );
    let _ = v;
}

#[tokio::test]
async fn console_actions_reach_the_audit_hook() {
    let (rt, _) = local_rt(&[]).await;
    let hook = Arc::new(audit::MemoryAuditHook::default());
    assert!(rt.set_audit_hook(hook.clone()));
    assert!(!rt.set_audit_hook(hook.clone()), "installed once");
    let bob = add_user(&rt, "bob", SystemRole::User, "tidy-Lantern-41-orbit").await;
    assert!(matches!(
        rt.login_password(&site_headers(), None, "bob", "wrong")
            .await,
        LoginResult::Invalid
    ));
    let _ = sign_in(&rt, "bob", "tidy-Lantern-41-orbit").await;
    rt.set_binding("local:root", "local:bob", "lab", ConsoleRole::Admin)
        .await
        .unwrap();
    rt.remove_binding("local:root", "local:bob", "lab")
        .await
        .unwrap();
    rt.delete_user("local:root", &bob.id).await.unwrap();
    let got = hook.descriptions();
    for want in [
        "console user created",
        "console sign-in failed",
        "console sign-in",
        "console role binding set",
        "console role binding removed",
        "console user deleted",
    ] {
        assert!(got.iter().any(|d| d == want), "{want} not in {got:?}");
    }
    let events = hook.0.lock().unwrap();
    let failed = events
        .iter()
        .find(|e| e.description == "console sign-in failed")
        .unwrap();
    assert!(!failed.success);
    assert_eq!(failed.actor, "bob");
    let signed_in = events
        .iter()
        .find(|e| e.description == "console sign-in")
        .unwrap();
    assert_eq!(signed_in.actor, "local:bob");
    assert_eq!(signed_in.via, "local");
}

/// Upstream #3351 in the console's own OIDC flow: a callback the server
/// cannot complete because its side failed (here the token endpoint is out
/// of reach) is `Unavailable` — the detail for the log, not the browser —
/// while a callback the request got wrong stays `Failed` with its reason.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_callback_server_side_failure_is_unavailable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    // Nothing listens on port 1: the code exchange cannot connect.
    let app = Router::new().route(
        "/.well-known/openid-configuration",
        get({
            let base = base.clone();
            move || async move {
                axum::Json(serde_json::json!({
                    "issuer": base,
                    "authorization_endpoint": format!("{base}/authorize"),
                    "token_endpoint": "http://127.0.0.1:1/token",
                }))
            }
        }),
    );
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let rt = oidc_rt(&base, &[]).await;

    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let state = url::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    let h = with_cookie(&pending);
    match rt
        .complete_oidc(&h, None, Some("the-code"), Some(&state), None)
        .await
    {
        OidcOutcome::Unavailable(detail) => {
            assert!(detail.contains("token endpoint"), "{detail}")
        }
        other => panic!("{other:?}"),
    }

    // A forged state is the request's own failure.
    let (pending, _) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let h = with_cookie(&pending);
    assert!(matches!(
        rt.complete_oidc(&h, None, Some("the-code"), Some("forged"), None)
            .await,
        OidcOutcome::Failed(_)
    ));
}

// ------------------------------------------------- `__Host-` cookie names

fn set_cookie_strings(set: &[HeaderValue]) -> Vec<String> {
    set.iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect()
}

async fn local_rt_with(
    cookie_secure: CookieSecure,
    base: &str,
) -> (Arc<ConsoleAuth>, Arc<memory::MemoryConsoleStore>) {
    let options = ConsoleOptions {
        public_base_url: base.into(),
        recheck: Duration::from_secs(0),
        cookie_secure,
        ..Default::default()
    };
    runtime(
        env(&[("HFS_CONSOLE_AUTH_MODE", "local")]),
        Some(BG),
        options,
    )
    .await
}

/// The session token a sign-in set, whatever the cookie's name.
fn token_of(set: &[HeaderValue], name: &str) -> String {
    set_cookie_strings(set)
        .iter()
        .find_map(|c| c.strip_prefix(&format!("{name}=")))
        .map(|v| v.split(';').next().unwrap().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| panic!("no {name} in {set:?}"))
}

/// Over HTTPS the console cookies are `__Host-` cookies (`Secure`,
/// `Path=/`, no `Domain`), the sign-in clears the plain-named cookies of an
/// earlier session, and the plain name is not read: the same token under
/// `hfs_console` is not a session (a cookie a sibling host could plant, or
/// the cookie of a session from before the rename).
#[tokio::test]
async fn https_sign_in_sets_host_cookies_and_ignores_the_plain_name() {
    let (rt, _) = local_rt_with(CookieSecure::Always, "https://hfs.test").await;
    add_user(&rt, "vera", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    let app = app(rt.clone());

    let mut site = HeaderMap::new();
    site.insert(header::HOST, HeaderValue::from_static(HOST));
    site.insert(header::ORIGIN, HeaderValue::from_static("https://hfs.test"));
    let set = match rt
        .login_password(&site, None, "vera", "tidy-Lantern-41-orbit")
        .await
    {
        LoginResult::Success { cookies, .. } => cookies,
        other => panic!("sign-in failed: {other:?}"),
    };
    let strings = set_cookie_strings(&set);
    let session = strings
        .iter()
        .find(|c| c.starts_with(&format!("{HOST_SESSION_COOKIE}=")))
        .expect("a __Host- session cookie");
    assert!(
        session.contains("Secure")
            && session.contains("Path=/")
            && session.contains("HttpOnly")
            && !session.contains("Domain"),
        "{session}"
    );
    let csrf = strings
        .iter()
        .find(|c| c.starts_with(&format!("{HOST_CSRF_COOKIE}=")))
        .expect("a __Host- CSRF cookie");
    assert!(
        csrf.contains("Secure") && !csrf.contains("HttpOnly"),
        "{csrf}"
    );
    for old in [SESSION_COOKIE, CSRF_COOKIE] {
        assert!(
            strings
                .iter()
                .any(|c| c.starts_with(&format!("{old}=;")) && c.contains("Max-Age=0")),
            "the sign-in clears the old {old}: {strings:?}"
        );
    }

    let token = token_of(&set, HOST_SESSION_COOKIE);
    let host = format!("{HOST_SESSION_COOKIE}={token}");
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &host, &[])
            .await
            .status(),
        StatusCode::OK
    );
    let plain = format!("{SESSION_COOKIE}={token}");
    assert_ne!(
        send(&app, Method::GET, "/ui/resources", &plain, &[])
            .await
            .status(),
        StatusCode::OK,
        "the plain name is not read over HTTPS"
    );
    // With both, the `__Host-` one is the session.
    let both = format!("{SESSION_COOKIE}=planted; {host}");
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &both, &[])
            .await
            .status(),
        StatusCode::OK
    );

    // Sign-out clears both pairs, the `__Host-` ones `Secure`.
    let mut h = site.clone();
    h.insert(header::COOKIE, HeaderValue::from_str(&host).unwrap());
    let out = set_cookie_strings(&rt.logout(&h).await.cookies);
    for name in [
        SESSION_COOKIE,
        CSRF_COOKIE,
        HOST_SESSION_COOKIE,
        HOST_CSRF_COOKIE,
    ] {
        assert!(
            out.iter()
                .any(|c| c.starts_with(&format!("{name}=;")) && c.contains("Max-Age=0")),
            "{name}: {out:?}"
        );
    }
    assert!(
        out.iter()
            .filter(|c| c.starts_with("__Host-"))
            .all(|c| c.contains("Secure")),
        "{out:?}"
    );
    assert_ne!(
        send(&app, Method::GET, "/ui/resources", &host, &[])
            .await
            .status(),
        StatusCode::OK,
        "signed out"
    );
}

/// Over plain HTTP a browser drops `__Host-` cookies, so the console keeps the
/// plain names there and sign-in works as before.
#[tokio::test]
async fn http_sign_in_keeps_the_plain_names() {
    let (rt, _) = local_rt_with(CookieSecure::Auto, "http://hfs.test").await;
    add_user(&rt, "vera", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    let app = app(rt.clone());

    let set = sign_in(&rt, "vera", "tidy-Lantern-41-orbit").await;
    let strings = set_cookie_strings(&set);
    assert!(
        strings.iter().all(|c| !c.starts_with("__Host-")),
        "{strings:?}"
    );
    assert!(
        strings
            .iter()
            .any(|c| c.starts_with(&format!("{SESSION_COOKIE}=")) && !c.contains("Secure")),
        "{strings:?}"
    );
    let token = token_of(&set, SESSION_COOKIE);
    assert_eq!(
        send(
            &app,
            Method::GET,
            "/ui/resources",
            &format!("{SESSION_COOKIE}={token}"),
            &[]
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        csrf_cookie(&{
            let mut h = HeaderMap::new();
            h.insert(
                header::COOKIE,
                HeaderValue::from_str(&cookie_header(&set)).unwrap(),
            );
            h
        }),
        Some(csrf_of(&set))
    );
}

/// `HFS_ADMIN_COOKIE_SECURE=auto` behind a TLS-terminating proxy that does
/// not say so: the sign-in (whose `Origin` is `https://`) sets `__Host-`
/// cookies, and a later request without any HTTPS evidence (a bookmark: no
/// `Origin`, no `X-Forwarded-Proto`) still finds its session under that name.
/// The plain name is read only on a request that would get plain cookies.
#[tokio::test]
async fn auto_mode_reads_the_host_cookie_without_https_evidence() {
    let (rt, _) = local_rt_with(CookieSecure::Auto, "http://hfs.test").await;
    add_user(&rt, "vera", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    let app = app(rt.clone());

    let mut h = HeaderMap::new();
    h.insert(header::HOST, HeaderValue::from_static(HOST));
    h.insert(header::ORIGIN, HeaderValue::from_static("https://hfs.test"));
    let set = match rt
        .login_password(&h, None, "vera", "tidy-Lantern-41-orbit")
        .await
    {
        LoginResult::Success { cookies, .. } => cookies,
        other => panic!("sign-in failed: {other:?}"),
    };
    let token = token_of(&set, HOST_SESSION_COOKIE);
    assert_eq!(
        send(
            &app,
            Method::GET,
            "/ui/resources",
            &format!("{HOST_SESSION_COOKIE}={token}"),
            &[]
        )
        .await
        .status(),
        StatusCode::OK
    );
    let plain = format!("{SESSION_COOKIE}={token}");
    assert_ne!(
        send(
            &app,
            Method::GET,
            "/ui/resources",
            &plain,
            &[("x-forwarded-proto", "https")]
        )
        .await
        .status(),
        StatusCode::OK,
        "an HTTPS request does not read the plain name"
    );
    assert_eq!(
        send(&app, Method::GET, "/ui/resources", &plain, &[])
            .await
            .status(),
        StatusCode::OK,
        "a plain-HTTP request still does"
    );
}

/// Stores that fail on demand (a database restart, a rolling upgrade whose
/// new schema the old instance cannot read): every call errors while `down`.
#[derive(Default)]
struct Flaky {
    accounts: memory::MemoryConsoleStore,
    sessions: MemorySessionStore,
    accounts_down: std::sync::atomic::AtomicBool,
    sessions_down: std::sync::atomic::AtomicBool,
}

impl Flaky {
    fn accounts_up(&self) -> Result<(), helios_endpoints::console::ConsoleStoreError> {
        if self.accounts_down.load(std::sync::atomic::Ordering::SeqCst) {
            Err(helios_endpoints::console::ConsoleStoreError::Unavailable(
                "down".into(),
            ))
        } else {
            Ok(())
        }
    }
    fn sessions_up(&self) -> Result<(), String> {
        if self.sessions_down.load(std::sync::atomic::Ordering::SeqCst) {
            Err("down".into())
        } else {
            Ok(())
        }
    }
}

struct FlakyAccounts(Arc<Flaky>);
struct FlakySessions(Arc<Flaky>);

#[async_trait::async_trait]
impl ConsoleStore for FlakyAccounts {
    async fn settings(
        &self,
    ) -> Result<
        Option<(helios_endpoints::console::ConsoleAuthSettings, u64)>,
        helios_endpoints::console::ConsoleStoreError,
    > {
        self.0.accounts_up()?;
        self.0.accounts.settings().await
    }
    async fn save_settings(
        &self,
        s: &helios_endpoints::console::ConsoleAuthSettings,
        rev: u64,
        actor: &str,
    ) -> Result<u64, helios_endpoints::console::ConsoleStoreError> {
        self.0.accounts_up()?;
        self.0.accounts.save_settings(s, rev, actor).await
    }
    async fn list_users(
        &self,
    ) -> Result<
        Vec<helios_endpoints::console::ConsoleUser>,
        helios_endpoints::console::ConsoleStoreError,
    > {
        self.0.accounts_up()?;
        self.0.accounts.list_users().await
    }
    async fn user_by_name(
        &self,
        n: &str,
    ) -> Result<
        Option<helios_endpoints::console::ConsoleUser>,
        helios_endpoints::console::ConsoleStoreError,
    > {
        self.0.accounts_up()?;
        self.0.accounts.user_by_name(n).await
    }
    async fn user_by_id(
        &self,
        id: &str,
    ) -> Result<
        Option<helios_endpoints::console::ConsoleUser>,
        helios_endpoints::console::ConsoleStoreError,
    > {
        self.0.accounts_up()?;
        self.0.accounts.user_by_id(id).await
    }
    async fn create_user(
        &self,
        u: helios_endpoints::console::ConsoleUser,
    ) -> Result<helios_endpoints::console::ConsoleUser, helios_endpoints::console::ConsoleStoreError>
    {
        self.0.accounts_up()?;
        self.0.accounts.create_user(u).await
    }
    async fn update_user(
        &self,
        u: helios_endpoints::console::ConsoleUser,
        rev: u64,
    ) -> Result<helios_endpoints::console::ConsoleUser, helios_endpoints::console::ConsoleStoreError>
    {
        self.0.accounts_up()?;
        self.0.accounts.update_user(u, rev).await
    }
    async fn delete_user(
        &self,
        id: &str,
    ) -> Result<(), helios_endpoints::console::ConsoleStoreError> {
        self.0.accounts_up()?;
        self.0.accounts.delete_user(id).await
    }
    async fn record_login(
        &self,
        id: &str,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), helios_endpoints::console::ConsoleStoreError> {
        self.0.accounts_up()?;
        self.0.accounts.record_login(id, at).await
    }
    async fn endpoint_roles(
        &self,
        subject: &str,
    ) -> Result<
        std::collections::BTreeMap<String, ConsoleRole>,
        helios_endpoints::console::ConsoleStoreError,
    > {
        self.0.accounts_up()?;
        self.0.accounts.endpoint_roles(subject).await
    }
}

#[async_trait::async_trait]
impl ConsoleSessionStore for FlakySessions {
    async fn put(
        &self,
        key: &str,
        kind: &str,
        data: &serde_json::Value,
        expires_unix: i64,
    ) -> Result<(), String> {
        self.0.sessions_up()?;
        self.0.sessions.put(key, kind, data, expires_unix).await
    }
    async fn get(&self, key: &str, kind: &str) -> Result<Option<serde_json::Value>, String> {
        self.0.sessions_up()?;
        self.0.sessions.get(key, kind).await
    }
    async fn delete(&self, key: &str, kind: &str) -> Result<bool, String> {
        self.0.sessions_up()?;
        self.0.sessions.delete(key, kind).await
    }
    async fn delete_subject(&self, subject: &str) -> Result<u64, String> {
        self.0.sessions_up()?;
        self.0.sessions.delete_subject(subject).await
    }
    async fn list(&self, kind: &str) -> Result<Vec<(String, serde_json::Value)>, String> {
        self.0.sessions_up()?;
        self.0.sessions.list(kind).await
    }
}

/// A store outage no longer keeps cached sessions valid indefinitely: they
/// resolve from the instance's cache for the grace period after their last
/// successful check, then are refused until the store answers; an instance
/// with nothing cached (a fresh instance of a rolling upgrade) refuses at
/// once. Covers both the session store and the account store failing.
#[tokio::test]
async fn store_outage_denies_after_the_grace_period() {
    use std::sync::atomic::Ordering::SeqCst;
    let flaky = Arc::new(Flaky::default());
    let grace = Duration::from_millis(300);
    let make = || {
        let flaky = flaky.clone();
        async move {
            ConsoleAuth::new(
                env(&[("HFS_CONSOLE_AUTH_MODE", "local")]),
                Arc::new(FlakyAccounts(flaky.clone())),
                Arc::new(FlakySessions(flaky)),
                Arc::new(crate::store::testing::MemoryStore::default()),
                AdminGate::Open,
                ConsoleOptions {
                    store_outage_grace: grace,
                    ..opts()
                },
            )
            .await
        }
    };
    let old = make().await;
    add_user(&old, "bob", SystemRole::Auditor, "tidy-Lantern-41-orbit").await;
    let set = sign_in(&old, "bob", "tidy-Lantern-41-orbit").await;
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&set)).unwrap(),
    );
    assert!(old.resolve(&h).await.is_some());

    for (what, flag) in [
        ("session store", &flaky.sessions_down),
        ("account store", &flaky.accounts_down),
    ] {
        // Last successful check, then the store goes down.
        assert!(old.resolve(&h).await.is_some(), "{what}: up");
        flag.store(true, SeqCst);
        assert!(
            old.resolve(&h).await.is_some(),
            "{what}: within the grace period the cached session holds"
        );
        // A new instance (rolling upgrade) has nothing cached: refused.
        let fresh = make().await;
        assert!(
            fresh.resolve(&h).await.is_none(),
            "{what}: nothing cached, refused"
        );
        tokio::time::sleep(grace + Duration::from_millis(50)).await;
        assert!(
            old.resolve(&h).await.is_none(),
            "{what}: past the grace period, refused"
        );
        assert!(
            old.resolve(&h).await.is_none(),
            "{what}: the grace does not renew itself"
        );
        flag.store(false, SeqCst);
        assert!(
            old.resolve(&h).await.is_some(),
            "{what}: back once the store answers"
        );
        assert!(
            fresh.resolve(&h).await.is_some(),
            "{what}: the new instance too"
        );
    }
}

// ---------------------------------------------------------------------------
// The OIDC user directory (user and permission phase 2).

async fn oidc_rt_store(
    idp: &str,
    extra: &[(&str, &str)],
) -> (Arc<ConsoleAuth>, Arc<memory::MemoryConsoleStore>) {
    let mut pairs = vec![
        ("HFS_CONSOLE_AUTH_MODE", "oidc"),
        ("HFS_CONSOLE_OIDC_ISSUER", idp),
        ("HFS_CONSOLE_OIDC_CLIENT_ID", "hfs-web"),
        ("HFS_CONSOLE_OIDC_ROLE_CLAIM", "groups"),
        ("HFS_CONSOLE_OIDC_ADMIN_VALUES", "hfs-admin"),
        ("HFS_CONSOLE_OIDC_EDITOR_VALUES", "hfs-editor"),
    ];
    pairs.extend_from_slice(extra);
    runtime(env(&pairs), Some(BG), opts()).await
}

/// One trip through the mock IdP as the person `claims` describe.
async fn oidc_sign_in_as(
    rt: &ConsoleAuth,
    idp: &IdpState,
    roles: &[&str],
    claims: serde_json::Value,
) -> OidcOutcome {
    *idp.claims.lock().unwrap() = claims;
    // The mock's tokens live one second: refreshes keep these roles.
    *idp.refresh_roles.lock().unwrap() = roles.iter().map(|r| r.to_string()).collect();
    let (pending, url) = rt.begin_oidc(&site_headers(), "/ui", None).await.unwrap();
    let (code, st) = authorize(idp, &url, roles);
    rt.complete_oidc(&with_cookie(&pending), None, Some(&code), Some(&st), None)
        .await
}

fn person(sub: &str, email: &str, verified: bool) -> serde_json::Value {
    serde_json::json!({"sub": sub, "email": email, "email_verified": verified, "name": sub})
}

fn session_of(outcome: OidcOutcome) -> HeaderMap {
    let OidcOutcome::Success { cookies, .. } = outcome else {
        panic!("not signed in: {outcome:?}");
    };
    let mut h = HeaderMap::new();
    h.insert(
        header::COOKIE,
        HeaderValue::from_str(&cookie_header(&cookies)).unwrap(),
    );
    h
}

fn pending_entry(email: &str, expires: chrono::Duration) -> helios_endpoints::console::OidcUser {
    let now = Utc::now();
    helios_endpoints::console::OidcUser {
        id: String::new(),
        issuer: None,
        sub: None,
        email: Some(email.into()),
        email_verified: false,
        display_name: None,
        role: Some(SystemRole::User),
        disabled: false,
        pending_expires_at: Some(now + expires),
        first_login_at: None,
        last_login_at: None,
        created_by: Some("t".into()),
        revision: 0,
        created_at: now,
        updated_at: now,
    }
}

fn pending_of(email: &str, role: SystemRole) -> NewPendingOidcUser {
    NewPendingOidcUser {
        email: email.into(),
        role: Some(role),
        ..Default::default()
    }
}

/// Pre-provisioning: a system-admin grants a role and a server before the
/// person ever signs in; the first sign-in (verified e-mail, configured
/// issuer, one match) links the entry once, keyed by (iss, sub) from then
/// on, and the person sees exactly the assigned server — with the default
/// role "refused" for everyone the mapping does not know.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_pre_provisioned_user_is_linked_once_and_sees_the_assigned_server() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, store) = oidc_rt_store(&idp, &[]).await;
    let hook = Arc::new(audit::MemoryAuditHook::default());
    rt.set_audit_hook(hook.clone());

    let ann = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of(" Ann@Example.org ", SystemRole::User),
        )
        .await
        .unwrap();
    assert!(ann.is_pending() && !ann.is_expired(Utc::now()));
    assert_eq!(ann.email.as_deref(), Some("Ann@Example.org"));
    let expires = ann.pending_expires_at.unwrap() - Utc::now();
    assert!(
        expires > chrono::Duration::days(29),
        "default 30 days: {expires}"
    );
    rt.set_binding("local:root", &ann.subject(), "lab", ConsoleRole::Editor)
        .await
        .unwrap();
    // The same e-mail cannot be pre-provisioned twice while one is pending.
    assert!(matches!(
        rt.create_pending_oidc_user(
            "local:root",
            pending_of("ann@example.org", SystemRole::Auditor)
        )
        .await,
        Err(ConsoleError::DuplicateEmail(_))
    ));
    assert!(matches!(
        rt.create_pending_oidc_user("local:root", pending_of("not-an-address", SystemRole::User))
            .await,
        Err(ConsoleError::Invalid(_))
    ));

    // First sign-in: no role claim maps and the default refuses, but the
    // pre-provisioned entry admits her.
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["staff"],
            person("ann-1", "ann@EXAMPLE.org", true),
        )
        .await,
    );
    let p = rt.resolve(&h).await.unwrap().principal;
    assert_eq!(p.subject, format!("oidc:{idp}|ann-1"));
    assert_eq!(p.role, SystemRole::User);
    assert_eq!(p.role_for("lab"), Some(ConsoleRole::Editor));
    assert!(!p.can_see("other"), "only the assigned server");
    let linked = store.oidc_user_by_id(&ann.id).await.unwrap().unwrap();
    assert!(!linked.is_pending());
    assert_eq!(linked.sub.as_deref(), Some("ann-1"));
    assert!(linked.email_verified && linked.first_login_at.is_some());
    assert!(
        store
            .endpoint_roles(&ann.subject())
            .await
            .unwrap()
            .is_empty()
    );
    let events = hook.0.lock().unwrap().clone();
    let link = events
        .iter()
        .find(|e| e.description == "console OIDC user linked")
        .expect("link audited");
    assert_eq!(link.actor, format!("oidc:{idp}|ann-1"));
    assert!(
        events
            .iter()
            .any(|e| e.description == "console OIDC user pre-provisioned")
    );

    // Later sign-ins use the same entry (no second link, no new entry).
    let _ = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "ann@example.org", true),
        )
        .await,
    );
    assert_eq!(store.list_oidc_users().await.unwrap().len(), 1);
    // A pending entry for an e-mail a linked user has: 409.
    assert!(matches!(
        rt.create_pending_oidc_user(
            "local:root",
            pending_of("ANN@example.org", SystemRole::User)
        )
        .await,
        Err(ConsoleError::DuplicateEmail(_))
    ));
    // The access-token refresh keeps the stored role (no claim maps).
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut s = rt.resolve(&h).await.unwrap().session;
    s.oidc.as_mut().unwrap().access_expires_unix = 0;
    let key = rt.resolve(&h).await.unwrap().key;
    rt.put_session(&key, &s).await.unwrap();
    let after = rt
        .resolve(&h)
        .await
        .expect("still signed in after a refresh");
    assert_eq!(after.principal.role, SystemRole::User);
}

/// Pending entries that must not link: an unverified e-mail, another
/// issuer, two matches, an expired entry. Each is audited and the sign-in
/// falls back to the role mapping (refused by default, admitted when a
/// role claim maps — without the pre-provisioned role or servers).
#[tokio::test(flavor = "multi_thread")]
async fn oidc_pre_provisioning_refusals_fall_back_to_the_role_mapping() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, store) = oidc_rt_store(&idp, &[]).await;
    let hook = Arc::new(audit::MemoryAuditHook::default());
    rt.set_audit_hook(hook.clone());
    let reasons = |hook: &audit::MemoryAuditHook| -> Vec<String> {
        hook.0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.description == "console OIDC user not linked" && !e.success)
            .filter_map(|e| {
                e.details
                    .iter()
                    .find(|(k, _)| *k == "reason")
                    .map(|d| d.1.clone())
            })
            .collect()
    };

    // Unverified e-mail.
    let u = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("uma@example.org", SystemRole::SystemAdmin),
        )
        .await
        .unwrap();
    rt.set_binding("local:root", &u.subject(), "lab", ConsoleRole::Admin)
        .await
        .unwrap();
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["staff"],
            person("uma-1", "uma@example.org", false)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    assert!(
        store
            .oidc_user_by_id(&u.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    // ... and with a mapped role claim: signed in through the mapping only.
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-editor"],
            person("uma-1", "uma@example.org", false),
        )
        .await,
    );
    let p = rt.resolve(&h).await.unwrap().principal;
    assert_eq!(
        p.role,
        SystemRole::Auditor,
        "not the pre-provisioned system-admin"
    );
    assert!(
        p.endpoint_roles.is_empty(),
        "not the pre-provisioned servers"
    );
    assert!(
        store
            .oidc_user_by_id(&u.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    assert_eq!(reasons(&hook).len(), 2);
    assert!(reasons(&hook)[0].contains("did not verify"));

    // Two live pending entries for one e-mail (the store refuses to create
    // the second; an older build could have left them): neither links.
    let a = store
        .create_pending_oidc_user(pending_entry("twin@example.org", chrono::Duration::days(1)))
        .await
        .unwrap();
    assert!(matches!(
        store
            .create_pending_oidc_user(pending_entry("TWIN@example.org", chrono::Duration::days(1)))
            .await,
        Err(helios_endpoints::console::ConsoleStoreError::DuplicateEmail(_))
    ));
    let b = helios_endpoints::console::OidcUser {
        id: "twin-b".into(),
        email: Some("TWIN@example.org".into()),
        ..a.clone()
    };
    store.insert_oidc_user_unchecked(b.clone());
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("twin-1", "twin@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    for id in [&a.id, &b.id] {
        assert!(
            store
                .oidc_user_by_id(id)
                .await
                .unwrap()
                .unwrap()
                .is_pending()
        );
    }
    assert!(reasons(&hook).last().unwrap().contains("more than one"));

    // Expired.
    let old = store
        .create_pending_oidc_user(pending_entry(
            "old@example.org",
            -chrono::Duration::hours(1),
        ))
        .await
        .unwrap();
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("old-1", "old@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    assert!(
        store
            .oidc_user_by_id(&old.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    assert!(reasons(&hook).last().unwrap().contains("expired"));
    // An expired entry does not block pre-provisioning the address again.
    rt.create_pending_oidc_user(
        "local:root",
        pending_of("old@example.org", SystemRole::User),
    )
    .await
    .expect("the expired entry does not count");

    // Another issuer: the console is configured with `localhost`, the
    // provider says `127.0.0.1` (its tokens pass the ID-token checks, which
    // compare with the discovered issuer).
    let other = idp.replace("127.0.0.1", "localhost");
    let (rt2, store2) = oidc_rt_store(&other, &[]).await;
    let w = rt2
        .create_pending_oidc_user(
            "local:root",
            pending_of("wes@example.org", SystemRole::User),
        )
        .await
        .unwrap();
    assert!(matches!(
        oidc_sign_in_as(
            &rt2,
            &idp_state,
            &[],
            person("wes-1", "wes@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    assert!(
        store2
            .oidc_user_by_id(&w.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
}

/// Security review of phase 2: a lookalike (non-ASCII) e-mail never links
/// or pre-provisions; an unverified linked e-mail does not block
/// pre-provisioning; concurrent creates make one pending entry; a disabled
/// pending entry is not linked.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_pre_provisioning_review_regressions() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, store) = oidc_rt_store(&idp, &[]).await;
    let hook = Arc::new(audit::MemoryAuditHook::default());
    rt.set_audit_hook(hook.clone());
    let events = |d: &str| -> Vec<ConsoleAuditEvent> {
        hook.0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.description == d)
            .cloned()
            .collect()
    };
    let reason = |e: &ConsoleAuditEvent| -> String {
        e.details
            .iter()
            .find(|(k, _)| *k == "reason")
            .map(|d| d.1.clone())
            .unwrap_or_default()
    };

    // 1. KELVIN SIGN + "ate" lowercases to "kate" under Unicode rules: it
    //    must not link Kate's system-admin entry.
    let kate = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("kate@example.org", SystemRole::SystemAdmin),
        )
        .await
        .unwrap();
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("mallory-1", "\u{212A}ate@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    assert!(
        store
            .oidc_user_by_id(&kate.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    let refused = events("console OIDC user not linked");
    assert!(
        reason(refused.last().unwrap()).contains("non-ASCII"),
        "{refused:?}"
    );
    assert!(!refused.last().unwrap().success);
    // With a role from the mapping the lookalike signs in — as itself, with
    // the mapped role only, still not linked.
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-editor"],
            person("mallory-1", "\u{212A}ate@example.org", true),
        )
        .await,
    );
    let p = rt.resolve(&h).await.unwrap().principal;
    assert_eq!(p.subject, format!("oidc:{idp}|mallory-1"));
    assert_ne!(p.role, SystemRole::SystemAdmin);
    assert!(
        store
            .oidc_user_by_id(&kate.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    // A non-ASCII address cannot be pre-provisioned; the refusal is audited.
    assert!(matches!(
        rt.create_pending_oidc_user(
            "local:root",
            pending_of("k\u{0430}te@example.org", SystemRole::User)
        )
        .await,
        Err(ConsoleError::Invalid(_))
    ));
    let pre = events("console OIDC user pre-provisioning refused");
    assert_eq!(pre.len(), 1, "{pre:?}");
    assert!(!pre[0].success && reason(&pre[0]).contains("non-ASCII"));

    // 2. Someone signing in with an unverified address does not block the
    //    address's owner from being pre-provisioned.
    let _ = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-editor"],
            person("squat-1", "lee@example.org", false),
        )
        .await,
    );
    rt.create_pending_oidc_user(
        "local:root",
        pending_of("lee@example.org", SystemRole::User),
    )
    .await
    .expect("an unverified linked e-mail does not block");
    // A verified one still does.
    let _ = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-editor"],
            person("vic-1", "vic@example.org", true),
        )
        .await,
    );
    assert!(matches!(
        rt.create_pending_oidc_user(
            "local:root",
            pending_of("VIC@example.org", SystemRole::User)
        )
        .await,
        Err(ConsoleError::DuplicateEmail(_))
    ));

    // 3. Concurrent creates for one address: exactly one entry.
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let rt = rt.clone();
        tasks.push(tokio::spawn(async move {
            rt.create_pending_oidc_user(
                "local:root",
                pending_of("race@example.org", SystemRole::User),
            )
            .await
        }));
    }
    let mut ok = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => ok += 1,
            Err(ConsoleError::DuplicateEmail(_)) => {}
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(ok, 1);
    assert_eq!(
        store
            .oidc_users_by_email("race@example.org")
            .await
            .unwrap()
            .len(),
        1
    );

    // 4. A disabled pending entry is not linked.
    let dan = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("dan@example.org", SystemRole::User),
        )
        .await
        .unwrap();
    rt.update_oidc_user(
        "local:root",
        &dan.id,
        OidcUserPatch {
            disabled: Some(true),
            ..Default::default()
        },
        dan.revision,
    )
    .await
    .unwrap();
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("dan-1", "dan@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    let dan_now = store.oidc_user_by_id(&dan.id).await.unwrap().unwrap();
    assert!(dan_now.is_pending() && dan_now.disabled);
    assert!(reason(events("console OIDC user not linked").last().unwrap()).contains("disabled"));
}

/// Security review of phase 2: role bindings name somebody — an existing
/// local account, a still-pending entry, or a directory user of the
/// configured issuer — and pre-upgrade OIDC sessions (no directory id) are
/// counted for the startup warning.
#[tokio::test(flavor = "multi_thread")]
async fn binding_subjects_must_exist_and_legacy_sessions_are_counted() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, _store) = oidc_rt_store(&idp, &[]).await;
    let refused = |r: Result<(), helios_endpoints::console::ConsoleStoreError>| {
        assert!(
            matches!(
                r,
                Err(helios_endpoints::console::ConsoleStoreError::Forbidden(_))
            ),
            "{r:?}"
        );
    };
    for subject in [
        "",
        "local:",
        "local:nobody",
        "pending:",
        "pending:no-such-id",
        "oidc:",
        "oidc:|x",
        &format!("oidc:{idp}|"),
        &format!("oidc:{idp}|ghost"),
        "oidc:https://other.example/realms/r|pat-1",
        "token:https://idp|svc",
        "bob",
    ] {
        refused(
            rt.set_binding("local:root", subject, "lab", ConsoleRole::Viewer)
                .await,
        );
    }
    // Existing subjects are accepted.
    rt.create_user(
        "t",
        NewUser {
            username: "bob".into(),
            role: Some(SystemRole::User),
            password: Some("tidy-Lantern-41-orbit".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    rt.set_binding("local:root", "local:bob", "lab", ConsoleRole::Viewer)
        .await
        .expect("an existing local account");
    let p = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("pat@example.org", SystemRole::User),
        )
        .await
        .unwrap();
    rt.set_binding("local:root", &p.subject(), "lab", ConsoleRole::Editor)
        .await
        .expect("a pending entry");
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("pat-1", "pat@example.org", true),
        )
        .await,
    );
    // Linked: the pending subject names nobody any more; the OIDC one does.
    refused(
        rt.set_binding("local:root", &p.subject(), "lab", ConsoleRole::Viewer)
            .await,
    );
    rt.set_binding(
        "local:root",
        &format!("oidc:{idp}|pat-1"),
        "lab",
        ConsoleRole::Viewer,
    )
    .await
    .expect("a directory user of the configured issuer");
    // The same person spelled with another issuer form is another subject,
    // a binding no session would ever use: refused.
    refused(
        rt.set_binding(
            "local:root",
            &format!("oidc:{idp}/|pat-1"),
            "lab",
            ConsoleRole::Editor,
        )
        .await,
    );
    // Removing never checks (stale bindings stay removable).
    let _ = rt.remove_binding("local:root", "local:nobody", "lab").await;

    // Item 6: a session from before the directory has no directory id.
    assert_eq!(rt.legacy_oidc_sessions().await.unwrap(), 0);
    let r = rt.resolve(&h).await.unwrap();
    let mut s = r.session.clone();
    s.user_id = None;
    rt.put_session(&r.key, &s).await.unwrap();
    assert_eq!(rt.legacy_oidc_sessions().await.unwrap(), 1);
}

/// After linking, the identity provider's e-mail never moves access: the
/// linked person changing their address does not take over a pending entry
/// for the new one, and someone else getting the old address gets nothing
/// of theirs. Disabling refuses sign-in whatever the claims say and ends
/// live sessions; deleting ends them and drops the assignments.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_directory_email_changes_disable_and_delete() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, store) = oidc_rt_store(&idp, &[]).await;
    let hook = Arc::new(audit::MemoryAuditHook::default());
    rt.set_audit_hook(hook.clone());
    let ann = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("ann@example.org", SystemRole::User),
        )
        .await
        .unwrap();
    rt.set_binding("local:root", &ann.subject(), "lab", ConsoleRole::Viewer)
        .await
        .unwrap();
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "ann@example.org", true),
        )
        .await,
    );
    let ann_subject = format!("oidc:{idp}|ann-1");
    assert_eq!(rt.resolve(&h).await.unwrap().principal.subject, ann_subject);

    // Ann's address changes to Bob's, who is pre-provisioned with more.
    let bob = rt
        .create_pending_oidc_user(
            "local:root",
            pending_of("bob@example.org", SystemRole::Auditor),
        )
        .await
        .unwrap();
    rt.set_binding("local:root", &bob.subject(), "ward", ConsoleRole::Admin)
        .await
        .unwrap();
    let h2 = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "bob@example.org", true),
        )
        .await,
    );
    let p = rt.resolve(&h2).await.unwrap().principal;
    assert_eq!(p.subject, ann_subject);
    assert_eq!(p.role, SystemRole::User);
    assert_eq!(p.role_for("lab"), Some(ConsoleRole::Viewer));
    assert!(!p.can_see("ward"), "Bob's server stays Bob's");
    assert!(
        store
            .oidc_user_by_id(&bob.id)
            .await
            .unwrap()
            .unwrap()
            .is_pending()
    );
    // Someone else now has Ann's former address: nothing of Ann's.
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("eve-1", "ann@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    let eve = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-editor"],
            person("eve-1", "ann@example.org", true),
        )
        .await,
    );
    let e = rt.resolve(&eve).await.unwrap().principal;
    assert_eq!(e.subject, format!("oidc:{idp}|eve-1"));
    assert!(e.endpoint_roles.is_empty());

    // Disable Ann: her sessions end, and the IdP's admin claim does not help.
    let entry = store.oidc_user_by_id(&ann.id).await.unwrap().unwrap();
    rt.update_oidc_user(
        "local:root",
        &ann.id,
        OidcUserPatch {
            disabled: Some(true),
            ..Default::default()
        },
        entry.revision,
    )
    .await
    .unwrap();
    assert!(rt.resolve(&h).await.is_none());
    assert!(rt.resolve(&h2).await.is_none());
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-admin"],
            person("ann-1", "ann@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    // A session another instance still holds ends at its next recheck.
    let entry = store.oidc_user_by_id(&ann.id).await.unwrap().unwrap();
    rt.update_oidc_user(
        "local:root",
        &ann.id,
        OidcUserPatch {
            disabled: Some(false),
            ..Default::default()
        },
        entry.revision,
    )
    .await
    .unwrap();
    let h3 = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "ann@example.org", true),
        )
        .await,
    );
    assert!(rt.resolve(&h3).await.is_some());
    let mut entry = store.oidc_user_by_id(&ann.id).await.unwrap().unwrap();
    let rev = entry.revision;
    entry.disabled = true;
    store.update_oidc_user(entry, rev).await.unwrap();
    assert!(
        rt.resolve(&h3).await.is_none(),
        "the recheck reads the directory"
    );

    // Delete: entry, assignments and sessions go.
    let entry = store.oidc_user_by_id(&ann.id).await.unwrap().unwrap();
    let rev = entry.revision;
    let mut enable = entry;
    enable.disabled = false;
    store.update_oidc_user(enable, rev).await.unwrap();
    let h4 = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "ann@example.org", true),
        )
        .await,
    );
    rt.delete_oidc_user("local:root", &ann.id).await.unwrap();
    assert!(rt.resolve(&h4).await.is_none());
    assert!(store.endpoint_roles(&ann_subject).await.unwrap().is_empty());
    assert!(matches!(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &[],
            person("ann-1", "ann@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
    let got = hook.descriptions();
    for want in [
        "console OIDC user disabled",
        "console OIDC user enabled",
        "console OIDC user deleted",
        "console OIDC sign-in refused: user disabled",
    ] {
        assert!(got.iter().any(|d| d == want), "{want} not in {got:?}");
    }
}

/// The effective system role is the higher of the stored role and the
/// claim mapping; claim-derived system-admin only through the explicit
/// mapping, never through the default role.
#[tokio::test(flavor = "multi_thread")]
async fn oidc_effective_role_is_the_higher_of_stored_and_mapped() {
    let idp_state = Arc::new(IdpState::default());
    let idp = mock_idp(idp_state.clone()).await;
    let (rt, store) = oidc_rt_store(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "user")]).await;
    // First sign-in through the default role: an entry with no stored role.
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["staff"],
            person("cy-1", "cy@example.org", true),
        )
        .await,
    );
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::User
    );
    let entry = store
        .oidc_user_by_subject(&idp, "cy-1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.role, None);
    // Stored auditor > mapped user.
    rt.update_oidc_user(
        "local:root",
        &entry.id,
        OidcUserPatch {
            role: Some(Some(SystemRole::Auditor)),
            ..Default::default()
        },
        entry.revision,
    )
    .await
    .unwrap();
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::Auditor
    );
    // Mapped system-admin (explicit mapping) > stored auditor.
    let h = session_of(
        oidc_sign_in_as(
            &rt,
            &idp_state,
            &["hfs-admin"],
            person("cy-1", "cy@example.org", true),
        )
        .await,
    );
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::SystemAdmin
    );
    // A stored system-admin needs no claim at all.
    let entry = store.oidc_user_by_id(&entry.id).await.unwrap().unwrap();
    rt.update_oidc_user(
        "local:root",
        &entry.id,
        OidcUserPatch {
            role: Some(Some(SystemRole::SystemAdmin)),
            ..Default::default()
        },
        entry.revision,
    )
    .await
    .unwrap();
    let h = session_of(
        oidc_sign_in_as(&rt, &idp_state, &[], person("cy-1", "cy@example.org", true)).await,
    );
    assert_eq!(
        rt.resolve(&h).await.unwrap().principal.role,
        SystemRole::SystemAdmin
    );
    // With no stored role, a default never yields system-admin.
    let (rt2, _) = oidc_rt_store(&idp, &[("HFS_CONSOLE_OIDC_DEFAULT_ROLE", "system-admin")]).await;
    assert!(matches!(
        oidc_sign_in_as(
            &rt2,
            &idp_state,
            &["staff"],
            person("dee-1", "dee@example.org", true)
        )
        .await,
        OidcOutcome::NoAccess { .. }
    ));
}

/// `/admin/console/oidc-users`: create a pending entry (strict role names,
/// 409 for a taken e-mail), read, update with If-Match (`role: null` = none
/// stored), assign a server through the bindings API, delete.
#[tokio::test]
async fn admin_api_oidc_users() {
    let (rt, _) = runtime(env(&[]), Some(BG), opts()).await;
    let app = api_app(rt.clone());
    let (s, _, _) = api_call(
        &app,
        Method::POST,
        "/admin/console/oidc-users",
        Some(serde_json::json!({"email": "ann@example.org", "role": "admin"})),
        None,
    )
    .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "legacy role names refused"
    );
    let (s, h, v) = api_call(
        &app,
        Method::POST,
        "/admin/console/oidc-users",
        Some(serde_json::json!({
            "email": "ann@example.org", "role": "auditor", "displayName": "Ann",
            "expiresInDays": 7
        })),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(h[header::ETAG], "\"1\"");
    assert_eq!(v["status"], "pending");
    assert_eq!(v["source"], "oidc");
    assert_eq!(v["role"], "auditor");
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(v["subject"], format!("pending:{id}"));
    let (s, _, v) = api_call(
        &app,
        Method::POST,
        "/admin/console/oidc-users",
        Some(serde_json::json!({"email": "ANN@example.org"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["issue"][0]["expression"][0], "email");
    let (s, _, _) = api_call(
        &app,
        Method::POST,
        "/admin/console/oidc-users",
        Some(serde_json::json!({"email": "x@example.org", "expiresInDays": 0})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    // Assign a server to the pending subject.
    let subject = format!("pending:{id}");
    let enc: String = url::form_urlencoded::byte_serialize(subject.as_bytes()).collect();
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        &format!("/admin/console/bindings/{enc}/lab"),
        Some(serde_json::json!({"role": "editor"})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, _, v) = api_call(&app, Method::GET, "/admin/console/oidc-users", None, None).await;
    assert_eq!(v["users"].as_array().unwrap().len(), 1);
    let path = format!("/admin/console/oidc-users/{id}");
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        &path,
        Some(serde_json::json!({"disabled": true})),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::PRECONDITION_REQUIRED);
    let (s, h, v) = api_call(
        &app,
        Method::PUT,
        &path,
        Some(serde_json::json!({"disabled": true, "role": null})),
        Some(1),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(h[header::ETAG], "\"2\"");
    assert_eq!(v["status"], "disabled");
    assert!(v["role"].is_null(), "{v}");
    let (s, _, _) = api_call(
        &app,
        Method::PUT,
        &path,
        Some(serde_json::json!({"disabled": false})),
        Some(1),
    )
    .await;
    assert_eq!(s, StatusCode::PRECONDITION_FAILED);
    let (s, _, v) = api_call(&app, Method::GET, &path, None, None).await;
    assert_eq!((s, v["revision"].as_u64()), (StatusCode::OK, Some(2)));
    let (s, _, _) = api_call(&app, Method::DELETE, &path, None, None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _, _) = api_call(&app, Method::GET, &path, None, None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, _, v) = api_call(&app, Method::GET, "/admin/console/bindings", None, None).await;
    assert!(v["bindings"].as_array().unwrap().is_empty(), "{v}");
}
