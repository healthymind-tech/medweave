//! The administrator sign-in in front of the terminology management pages
//! (`HTS_ADMIN_PASSWORD`): the page guard, the sign-in form, the session
//! cookie, Sign out in the account menu, and the console's own credential on
//! its calls to the admin API.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, StatusCode, header},
    routing::get,
};
use helios_admin_auth::{AdminGate, AdminSettings};
use http_body_util::BodyExt;
use serde_json::json;
use tower::ServiceExt;

const PASSWORD: &str = "hts-ui-test-password";

/// Authorized `POST /import` calls the mock has seen.
static AUTHORIZED_IMPORTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A mock admin API (and `/import`, which HTS guards the same way when it
/// requires auth for writes) that answers only callers presenting `expected`.
async fn start_mock(expected: String) -> String {
    let check = move |headers: HeaderMap| {
        let ok = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            == Some(expected.as_str());
        async move { ok }
    };
    let c1 = check.clone();
    let c2 = check.clone();
    let c3 = check.clone();
    let router = Router::new()
        .route(
            "/admin",
            get(move |h: HeaderMap| async move {
                if c1(h).await {
                    (
                        StatusCode::OK,
                        axum::Json(json!({"enabled": true, "backend": "sqlite"})),
                    )
                } else {
                    (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(
                            json!({"error": "login", "message": "administrator sign-in required"}),
                        ),
                    )
                }
            }),
        )
        .route(
            "/admin/jobs",
            get(move |h: HeaderMap| async move {
                if c2(h).await {
                    (StatusCode::OK, axum::Json(json!({"jobs": []})))
                } else {
                    (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(
                            json!({"error": "login", "message": "administrator sign-in required"}),
                        ),
                    )
                }
            }),
        )
        .route(
            "/import",
            axum::routing::post(move |h: HeaderMap| async move {
                if c3(h).await {
                    AUTHORIZED_IMPORTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        axum::Json(json!({"code_systems": 1, "value_sets": 0, "concept_maps": 0})),
                    )
                } else {
                    (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(json!({"resourceType": "OperationOutcome"})),
                    )
                }
            }),
        )
        .route(
            "/health",
            get(|| async { axum::Json(json!({"status": "ok"})) }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    format!("http://{addr}")
}

async fn app_with(gate: AdminGate) -> Router {
    let mut upstream = helios_hts_ui::UpstreamClient::new_with_timeouts(
        start_mock(
            gate.auth()
                .map(|a| a.service_authorization().to_str().unwrap().to_string())
                .unwrap_or_default(),
        )
        .await,
        Duration::from_secs(5),
        Duration::from_secs(2),
    )
    .unwrap();
    if let Some(auth) = gate.auth() {
        upstream = upstream.with_admin_authorization(auth.service_authorization());
    }
    let state = Arc::new(helios_hts_ui::HtsUiState {
        fhir_version: "R4",
        version: "9.9.9-test",
        upstream,
        bundled_data_bytes: None,
        metrics_ring: Default::default(),
    });
    Router::new().nest("/ui", helios_hts_ui::router_with_admin(state, None, gate))
}

fn password_gate() -> AdminGate {
    AdminGate::configure(
        "HTS",
        AdminSettings::default().with_password(PASSWORD),
        true,
        helios_hts_ui::ADMIN_COOKIE,
    )
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (StatusCode, HeaderMap, String) {
    let mut req = axum::http::Request::builder().method(method).uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        String::from_utf8_lossy(&bytes).into_owned(),
    )
}

async fn sign_in(app: &Router) -> String {
    let (status, headers, _) = send(
        app,
        "POST",
        "/ui/hts/login",
        &[
            ("host", "tx.example"),
            ("origin", "https://tx.example"),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        &format!("username=admin&password={PASSWORD}&next=%2Fui%2Fhts%2Fjobs"),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    headers[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn management_pages_need_the_administrator_and_browsing_does_not() {
    let app = app_with(password_gate()).await;
    for uri in ["/ui/hts/terminology", "/ui/hts/jobs", "/ui/hts/import"] {
        let (status, headers, _) = send(&app, "GET", uri, &[], "").await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{uri}");
        assert_eq!(
            headers[header::LOCATION],
            format!("/ui/hts/login?next={uri}"),
            "{uri}"
        );
    }
    // htmx polling of a fragment navigates the window to the sign-in page.
    let (status, headers, _) =
        send(&app, "GET", "/ui/hts/jobs", &[("hx-request", "true")], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers.contains_key("hx-redirect"));
    // A management form posted without a session does nothing.
    let (status, _, _) = send(
        &app,
        "POST",
        "/ui/hts/terminology/compact",
        &[("content-type", "application/x-www-form-urlencoded")],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // Browsing stays public, and shows no Sign out.
    let (status, _, html) = send(&app, "GET", "/ui/hts", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("/ui/hts/logout"));
}

#[tokio::test]
async fn signed_in_pages_reach_the_admin_api_and_offer_sign_out() {
    let app = app_with(password_gate()).await;
    let cookie = sign_in(&app).await;
    let (status, _, html) = send(&app, "GET", "/ui/hts/jobs", &[("cookie", &cookie)], "").await;
    assert_eq!(status, StatusCode::OK);
    // The mock admin API answered (it refuses calls without the console's
    // credential, which would surface as an error banner).
    assert!(!html.contains("administrator sign-in required"), "{html}");
    assert!(html.contains(r#"action="/ui/hts/logout""#), "{html}");
    assert!(html.contains("Administrator"), "{html}");

    // The Import page's bundle import goes to the guarded `/import` with
    // the console's credential.
    let before = AUTHORIZED_IMPORTS.load(std::sync::atomic::Ordering::SeqCst);
    let bundle = r#"{"resourceType":"Bundle","type":"collection","entry":[{"resource":{"resourceType":"CodeSystem","url":"http://x/cs","status":"active","content":"complete"}}]}"#;
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("bundle", bundle);
    let (status, _, _) = send(
        &app,
        "POST",
        "/ui/hts/import",
        &[
            ("cookie", &cookie),
            ("host", "tx.example"),
            ("origin", "https://tx.example"),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        &form.finish(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        AUTHORIZED_IMPORTS.load(std::sync::atomic::Ordering::SeqCst),
        before + 1
    );

    // Signed in, the sign-in page just forwards.
    let (status, headers, _) = send(
        &app,
        "GET",
        "/ui/hts/login?next=/ui/hts/terminology",
        &[("cookie", &cookie)],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/ui/hts/terminology");
}

#[tokio::test]
async fn sign_in_page_is_translated_and_wrong_passwords_are_throttled() {
    let app = app_with(password_gate()).await;
    let (status, _, html) = send(
        &app,
        "GET",
        "/ui/hts/login",
        &[("accept-language", "zh-TW")],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("管理員登入"), "{html}");
    assert!(html.contains(r#"type="password""#));

    let form = [
        ("host", "tx.example"),
        ("origin", "https://tx.example"),
        ("content-type", "application/x-www-form-urlencoded"),
    ];
    for _ in 0..4 {
        let (status, headers, html) = send(
            &app,
            "POST",
            "/ui/hts/login",
            &form,
            "username=admin&password=nope",
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(!headers.contains_key(header::SET_COOKIE));
        assert!(html.contains("Wrong user name or password"), "{html}");
        // The password is never echoed back into the page.
        assert!(!html.contains("nope"), "{html}");
    }
    let (status, headers, _) = send(
        &app,
        "POST",
        "/ui/hts/login",
        &form,
        "username=admin&password=nope",
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.contains_key(header::RETRY_AFTER));
}

#[tokio::test]
async fn locked_gate_explains_and_open_gate_needs_no_sign_in() {
    let locked = AdminGate::configure(
        "HTS",
        AdminSettings::default(),
        true,
        helios_hts_ui::ADMIN_COOKIE,
    );
    let app = app_with(locked).await;
    let (status, _, _) = send(&app, "GET", "/ui/hts/jobs", &[], "").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    let (status, _, html) = send(&app, "GET", "/ui/hts/login", &[], "").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(html.contains("HTS_ADMIN_PASSWORD"), "{html}");
    assert!(!html.contains(r#"type="password""#));

    let open = app_with(AdminGate::Open).await;
    let (status, _, _) = send(&open, "GET", "/ui/hts/jobs", &[], "").await;
    assert_eq!(status, StatusCode::OK);
    let (status, headers, _) = send(&open, "GET", "/ui/hts/login?next=/ui/hts/jobs", &[], "").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/ui/hts/jobs");
}

/// The sign-in page is the shared standalone frame (UI polish): centred card
/// with the official logo and the product name, language segmented
/// control, theme button, the console's stylesheet and theme boot, and the
/// stored dark theme stamped on `<html>` before any script runs.
#[tokio::test]
async fn sign_in_page_uses_the_shared_standalone_frame_and_theme() {
    let app = app_with(password_gate()).await;
    let (status, _, html) = send(
        &app,
        "GET",
        "/ui/hts/login?next=/ui/hts/jobs",
        &[("cookie", "hfs_lang=zh-Hant; hfs_theme=dark")],
        "",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains(r#"data-theme-pref="dark" data-theme="dark""#),
        "{html}"
    );
    assert!(html.contains(r#"<body class="ds-auth-page">"#));
    assert!(html.contains("/ui/hts/assets/app.css"));
    assert!(html.contains("/ui/hts/assets/auth.js"));
    assert!(html.contains("hfs_theme"), "theme boot script");
    assert!(html.contains("/ui/hts/assets/brand/medweave-logo@2x.png 2x"));
    assert!(html.contains("/ui/hts/assets/brand/medweave-logo-dark@2x.png 2x"));
    assert!(
        html.contains(r#"<p class="ds-auth-logo__name">MedWeave 術語伺服器</p>"#),
        "{html}"
    );
    assert!(!html.contains("auth-brand"), "no marketing panel");
    assert!(
        html.contains(r#"href="?lang=en&amp;next=%2Fui%2Fhts%2Fjobs""#)
            || html.contains("?lang=en&#38;next=%2Fui%2Fhts%2Fjobs"),
        "{html}"
    );
    assert!(html.contains(r#"hreflang="zh-Hant" aria-current="true""#));
    assert!(html.contains("data-theme-cycle"));
    assert!(html.contains("data-pw-reveal"));
    assert!(html.contains(r#"autocomplete="current-password""#));
    assert!(html.contains("Helios FHIR Server"), "attribution footer");
    assert_eq!(html.matches("<h1").count(), 1);
    // The administrator lede is about terminology, not the HFS pages.
    assert!(!html.contains("tenants"), "{html}");

    let (_, _, html) = send(&app, "GET", "/ui/hts/login", &[], "").await;
    assert!(
        !html.contains("data-theme=\""),
        "no stored theme: the boot script decides"
    );
}
