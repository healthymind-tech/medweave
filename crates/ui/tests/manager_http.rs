//! The manager console (package P5) end to end through the mounted router:
//! every page renders in en and zh-Hant without a missing catalog key, forms
//! save / refuse / conflict as designed, roles hide and refuse admin actions,
//! old addresses redirect, data pages are scoped to their endpoint.
//!
//! One binary, one installed manager: `set_manager` is process-global, and
//! each test gets a fresh store through [`fixture`] (the runtime is replaced
//! under a lock so tests do not see each other's endpoints).

use std::sync::Arc;

use tokio::sync::{Mutex, MutexGuard};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use helios_endpoints::{
    Actor, AuthMode, ConsolePrincipal, ConsoleRole, EndpointName, EndpointRegistry, EndpointSpec,
    EndpointStatus, EndpointStore, FhirRelease, MemoryEndpointStore, SystemRole,
};
use helios_ui::manager::{EndpointRouting, ManagerRuntime, StoreBackend, set_manager};
use http_body_util::BodyExt;
use tower::ServiceExt;

static LOCK: Mutex<()> = Mutex::const_new(());

struct Fixture {
    app: Router,
    store: Arc<dyn EndpointStore>,
    _guard: MutexGuard<'static, ()>,
}

async fn fixture() -> Fixture {
    fixture_as(None).await
}

/// The app with an optional console principal stamped on every request (what
/// the P3 console guard will do).
async fn fixture_as(role: Option<SystemRole>) -> Fixture {
    fixture_bound(role, &[]).await
}

/// [`fixture_as`] with per-endpoint server roles on the principal.
async fn fixture_bound(role: Option<SystemRole>, bindings: &[(&str, ConsoleRole)]) -> Fixture {
    let endpoint_roles: std::collections::BTreeMap<String, ConsoleRole> =
        bindings.iter().map(|(e, r)| (e.to_string(), *r)).collect();
    let guard = LOCK.lock().await;
    let store: Arc<dyn EndpointStore> = Arc::new(MemoryEndpointStore::new());
    store
        .create(
            EndpointSpec::default_endpoint("default", FhirRelease::R4),
            &Actor::bootstrap(),
        )
        .await
        .unwrap();
    let mut tw = EndpointSpec::named(EndpointName::parse("twcore").unwrap(), "TW Core sandbox");
    tw.description = Some("Taiwan Core IG testing".into());
    tw.labels.insert("env".into(), "test".into());
    store.create(tw, &Actor::bootstrap()).await.unwrap();
    let mut lab = EndpointSpec::named(EndpointName::parse("lab").unwrap(), "Lab");
    lab.status = EndpointStatus::Disabled;
    store.create(lab, &Actor::bootstrap()).await.unwrap();

    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let backend = Arc::new(StoreBackend::new(store.clone()).with_registry(registry.clone()));
    set_manager(ManagerRuntime::new(backend, registry).with_routing(EndpointRouting::TenantHeader));

    let mut app = helios_ui::mount_with_conformance_source(
        Router::new(),
        "9.9.9",
        Some(std::path::PathBuf::from("../../data")),
        helios_ui::NlSearch::default(),
        None,
        None,
        "default".to_string(),
        Arc::new(helios_ui::StaticConformanceSource::from_data_dir(
            std::path::Path::new("../../data"),
        )),
        helios_fhir::FhirVersion::R4,
        None,
        "http://localhost:8080/fhir".to_string(),
        None,
    );
    if let Some(role) = role {
        app = app.layer(axum::middleware::from_fn(
            move |mut req: axum::extract::Request, next: axum::middleware::Next| {
                let endpoint_roles = endpoint_roles.clone();
                async move {
                    req.extensions_mut().insert(ConsolePrincipal {
                        subject: "local:test".into(),
                        display_name: "Test".into(),
                        role,
                        endpoint_roles,
                        via: helios_endpoints::console::ConsoleVia::Local,
                    });
                    next.run(req).await
                }
            },
        ));
    }
    Fixture {
        app,
        store,
        _guard: guard,
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn get(app: &Router, uri: &str) -> (StatusCode, String) {
    let (s, _, b) = send(app, Request::get(uri).body(Body::empty()).unwrap()).await;
    (s, b)
}

async fn get_lang(app: &Router, uri: &str, lang: &str) -> (StatusCode, String) {
    let (s, _, b) = send(
        app,
        Request::get(uri)
            .header(header::COOKIE, format!("hfs_lang={lang}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    (s, b)
}

async fn post(app: &Router, uri: &str, form: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    send(
        app,
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_string()))
            .unwrap(),
    )
    .await
}

const PAGES: &[&str] = &[
    "/ui",
    "/ui/endpoints/new",
    "/ui/e/twcore",
    "/ui/e/twcore/config",
    "/ui/e/twcore/security",
    "/ui/e/twcore/validation",
    "/ui/e/twcore/terminology",
    "/ui/e/twcore/sync",
    "/ui/e/twcore/audit",
    "/ui/e/twcore/history",
    "/ui/e/twcore/duplicate",
    "/ui/e/twcore/delete",
    "/ui/e/default",
    "/ui/e/default/config",
    "/ui/about",
];

#[tokio::test]
async fn every_manager_page_renders_in_en_and_zh_hant_without_missing_keys() {
    let f = fixture().await;
    for lang in ["en", "zh-Hant"] {
        for page in PAGES {
            let (status, html) = get_lang(&f.app, page, lang).await;
            assert_eq!(status, StatusCode::OK, "{page} [{lang}]");
            assert!(
                !html.contains("mgr-"),
                "{page} [{lang}] shows an untranslated key near: {}",
                &html[html.find("mgr-").unwrap().saturating_sub(80)..][..160]
            );
            assert!(html.contains(&format!(r#"<html lang="{lang}">"#)), "{page}");
            // One h1, the skip link, the attribution footer, the brand.
            assert_eq!(html.matches("<h1").count(), 1, "{page} [{lang}] h1 count");
            assert!(
                html.contains(r##"class="skip-link" href="#main""##),
                "{page}"
            );
            assert!(html.contains("Helios FHIR Server"), "{page} attribution");
            assert!(
                html.contains("/ui/assets/brand/medweave-mark.png"),
                "{page}"
            );
            // The company name appears only in the About page's credits.
            if *page != "/ui/about" {
                assert!(!html.contains("HealthyMind"), "{page} [{lang}] old brand");
            }
            assert!(!html.contains("logo-horizontal"), "{page} [{lang}]");
        }
    }
    let (_, zh) = get_lang(&f.app, "/ui", "zh-Hant").await;
    // The brand block is English in every language (it is the wordmark);
    // the footer names the product and its upstream.
    assert!(zh.contains(r#"<span class="brand__product">FHIR Server</span>"#));
    assert!(zh.contains("<span>MedWeave</span>"), "footer brand");
    let (_, en) = get_lang(&f.app, "/ui", "en").await;
    assert!(en.contains("MedWeave"));
    assert!(en.contains("Based on Helios FHIR Server"));
}

#[tokio::test]
async fn overview_lists_endpoints_with_badges_and_filters() {
    let f = fixture().await;
    let (status, html) = get(&f.app, "/ui").await;
    assert_eq!(status, StatusCode::OK);
    for needle in [
        r#"href="/ui/e/twcore""#,
        "TW Core sandbox",
        "http://localhost:8080/fhir/twcore",
        "http://localhost:8080/fhir",
        "FHIR R4",
        "env=test",
        r#"href="/ui/endpoints/new""#,
        "health-strip",
        "ds-dot--muted",
    ] {
        assert!(html.contains(needle), "overview lacks {needle}");
    }
    let (_, filtered) = get(&f.app, "/ui?q=tw").await;
    assert!(filtered.contains("TW Core sandbox"));
    assert!(!filtered.contains(r#"class="ds-card__title-link" href="/ui/e/lab""#));
    let (_, disabled) = get(&f.app, "/ui?status=disabled").await;
    assert!(disabled.contains(r#"class="ds-card__title-link" href="/ui/e/lab""#));
    assert!(!disabled.contains(r#"class="ds-card__title-link" href="/ui/e/twcore""#));
    let (_, none) = get(&f.app, "/ui?q=zzz").await;
    assert!(none.contains("ds-empty"));
}

#[tokio::test]
async fn unknown_endpoints_get_the_not_found_page() {
    let f = fixture().await;
    let (status, html) = get(&f.app, "/ui/e/nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(html.contains("error-page"));
    let (status, _) = get(&f.app, "/ui/e/twcore/bogus").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn saving_a_section_validates_then_persists() {
    let f = fixture().await;
    // Auth on without issuer / JWKS: 422 with the errors on their fields.
    let (status, _, html) = post(
        &f.app,
        "/ui/e/twcore/security",
        "revision=1&auth_mode=full&scopes_allow_user=on&cors_inherit=on&rl_inherit=on",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        html.contains(r#"id="f-auth_issuer-err""#),
        "issuer error shown"
    );
    assert!(html.contains(r#"aria-invalid="true""#));
    assert_eq!(f.store.get("twcore").await.unwrap().unwrap().revision, 1);

    // The IdP does not exist: verification fails, so Save is stopped with
    // the checklist and an explicit "Save anyway" (UX-06).
    let body = "revision=1&auth_mode=write-protect&auth_issuer=https%3A%2F%2Fidp.example%2Fr\
         &auth_jwks_url=https%3A%2F%2Fidp.example%2Fc&auth_audience=tw&scopes_allow_user=on\
         &cors_inherit=on&rl_inherit=on";
    let (status, _, html) = post(&f.app, "/ui/e/twcore/security", body).await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "failing verification blocks"
    );
    assert!(html.contains("verify-block"), "the block explains why");
    assert!(html.contains(r#"name="verify_override" value="1""#));
    assert_eq!(f.store.get("twcore").await.unwrap().unwrap().revision, 1);
    let (status, headers, _) = post(
        &f.app,
        "/ui/e/twcore/security",
        &format!("{body}&verify_override=1"),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER, "save anyway redirects");
    assert_eq!(headers[header::LOCATION], "/ui/e/twcore/security?saved=1");
    let stored = f.store.get("twcore").await.unwrap().unwrap();
    assert_eq!(
        stored.spec.auth.as_ref().unwrap().mode,
        AuthMode::WriteProtect
    );
    assert!(stored.spec.cors.is_none());

    let (_, html) = get(&f.app, "/ui/e/twcore/security?saved=1").await;
    assert!(html.contains("ds-alert--ok"));
    // The page now reflects the override and the new revision.
    assert!(html.contains(r#"value="https://idp.example/r""#));
    let (_, history) = get(&f.app, "/ui/e/twcore/history").await;
    assert!(history.contains("auth"), "history shows the auth diff");
}

#[tokio::test]
async fn a_stale_revision_shows_the_conflict_banner() {
    let f = fixture().await;
    let (s, _, _) = post(
        &f.app,
        "/ui/e/twcore/config",
        "revision=1&display_name=First",
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (status, _, html) = post(
        &f.app,
        "/ui/e/twcore/config",
        "revision=1&display_name=Second",
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(html.contains("ds-alert--warn"));
    assert!(
        html.contains(r#"name="revision" value="2""#),
        "overwrite button"
    );
    assert_eq!(
        f.store
            .get("twcore")
            .await
            .unwrap()
            .unwrap()
            .spec
            .display_name,
        "First"
    );
}

#[tokio::test]
async fn preview_shows_a_field_diff() {
    let f = fixture().await;
    let (status, _, html) = post(
        &f.app,
        "/ui/e/twcore/validation/preview",
        "val_mode=enforce&val_terminology=embedded",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<code>validation.mode</code>"), "{html}");
    assert!(!html.contains("mgr-"));
}

#[tokio::test]
async fn creating_an_endpoint_end_to_end() {
    let f = fixture().await;
    let (status, _, html) = post(&f.app, "/ui/endpoints", "name=UI&display_name=").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains(r#"id="f-name-err""#));
    let (status, _, html) = post(&f.app, "/ui/endpoints", "name=twcore&display_name=Dup").await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "duplicate name refused"
    );
    assert!(html.contains("twcore"));

    let (status, headers, _) = post(
        &f.app,
        "/ui/endpoints",
        "display_name=Partner+A&name=partner-a&fhir_version=R4&data_source=empty&auth_choice=inherit&val_choice=custom&val_mode=log&val_terminology=embedded",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/ui/e/partner-a?created=1");
    let created = f.store.get("partner-a").await.unwrap().unwrap();
    assert_eq!(created.tenant_id(), "partner-a");
    let (status, html) = get(&f.app, "/ui/e/partner-a").await;
    assert_eq!(status, StatusCode::OK, "the registry was reloaded");
    assert!(html.contains("Partner A"));

    // Duplicate is not available before P6: a friendly error, not a 500.
    let (status, _, html) = post(
        &f.app,
        "/ui/endpoints",
        "display_name=Copy&name=copy&data_source=duplicate&duplicate_from=twcore&duplicate_data=current",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("ds-alert--danger"));
}

#[tokio::test]
async fn availability_check_and_new_preview() {
    let f = fixture().await;
    let (_, taken) = get(&f.app, "/ui/endpoints/check?name=twcore").await;
    assert!(taken.contains("availability--bad"));
    let (_, reserved) = get(&f.app, "/ui/endpoints/check?name=admin").await;
    assert!(reserved.contains("availability--bad"));
    let (_, free) = get(&f.app, "/ui/endpoints/check?name=fresh").await;
    assert!(free.contains("availability--ok"));
    assert!(free.contains("http://localhost:8080/fhir/fresh"));
    let (status, _, preview) = post(
        &f.app,
        "/ui/endpoints/preview",
        "display_name=X&name=x&auth_choice=custom&auth_mode=full&auth_issuer=https%3A%2F%2Fi.example&auth_jwks_url=https%3A%2F%2Fi.example%2Fk&scopes_allow_user=on",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(preview.contains("ds-json-preview"));
    assert!(preview.contains("ds-alert--warn"), "no-audience warning");
}

#[tokio::test]
async fn adopt_is_disabled_with_the_reason_when_no_tenant_is_free() {
    // C9: with every tenant bound to an endpoint the wizard offered "Adopt an
    // existing tenant" and then refused it ("choose the tenant to adopt")
    // for a field it never showed, reopening on the wrong step.
    let f = fixture().await;
    let (status, html) = get(&f.app, "/ui/endpoints/new").await;
    assert_eq!(status, StatusCode::OK);
    let adopt = html
        .split("<label")
        .find(|l| l.contains(r#"name="data_source" value="adopt""#))
        .expect("the adopt card");
    assert!(
        adopt.contains(" disabled"),
        "adopt is not selectable: {adopt}"
    );
    assert!(adopt.contains("ds-radio-card--disabled"));
    assert!(
        adopt.contains("Every tenant is already bound to an endpoint."),
        "{adopt}"
    );
    assert!(!html.contains(r#"name="adopt_tenant""#));
}

#[tokio::test]
async fn disabling_and_deleting_with_typed_confirmation() {
    let f = fixture().await;
    let (status, headers, _) =
        post(&f.app, "/ui/e/twcore/status", "action=disable&revision=1").await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/ui/e/twcore");
    let ep = f.store.get("twcore").await.unwrap().unwrap();
    assert_eq!(ep.spec.status, EndpointStatus::Disabled);

    let (status, _, html) = post(
        &f.app,
        "/ui/e/twcore/status",
        "action=delete&revision=2&confirm=wrong",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // The page itself deletes through the dialog now (`/ui/e/{ep}/delete`);
    // this older form post still works and still checks the typed name.
    assert!(html.contains("danger-zone"));
    let (status, headers, _) = post(
        &f.app,
        "/ui/e/twcore/status",
        "action=delete&revision=2&confirm=twcore",
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        headers[header::LOCATION],
        "/ui?deleted=twcore&tenant=twcore"
    );
    assert!(f.store.get("twcore").await.unwrap().is_none());
    // The default endpoint can never be disabled from the console.
    let (status, _, _) = post(&f.app, "/ui/e/default/status", "action=disable").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_typed_status_address_lands_on_the_endpoint_home() {
    // The status switch is a form post; opening its address directly (a
    // bookmark, a pasted link) redirects instead of answering a bare 405.
    let f = fixture().await;
    let (status, headers, _) = send(
        &f.app,
        Request::get("/ui/e/default/status")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(headers[header::LOCATION], "/ui/e/default");
}

#[tokio::test]
async fn viewers_see_no_admin_actions_and_are_refused() {
    let f = fixture_as(Some(SystemRole::Auditor)).await;
    let (_, overview) = get(&f.app, "/ui").await;
    assert!(!overview.contains(r#"href="/ui/endpoints/new""#));
    let (_, config) = get(&f.app, "/ui/e/twcore/config").await;
    assert!(config.contains("<fieldset class=\"ds-fieldset ds-fieldset--sections\" disabled>"));
    assert!(!config.contains("save-bar"));
    let (status, _) = get(&f.app, "/ui/endpoints/new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(&f.app, "/ui/e/twcore/config", "revision=1&display_name=X").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(&f.app, "/ui/endpoints", "name=x&display_name=X").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Admin sees everything.
    drop(f);
    let f = fixture_as(Some(SystemRole::SystemAdmin)).await;
    let (_, overview) = get(&f.app, "/ui").await;
    assert!(overview.contains(r#"href="/ui/endpoints/new""#));
}

/// A `user` sees only the endpoints assigned to them, everywhere the
/// console lists endpoints; a server admin manages that endpoint but never
/// creates, duplicates or deletes one.
#[tokio::test]
async fn users_see_only_their_assigned_endpoints() {
    let f = fixture_bound(Some(SystemRole::User), &[("twcore", ConsoleRole::Admin)]).await;
    let (_, overview) = get(&f.app, "/ui").await;
    assert!(overview.contains("/ui/e/twcore"), "{overview}");
    assert!(
        !overview.contains("/ui/e/default"),
        "hidden endpoint listed"
    );
    assert!(!overview.contains(r#"href="/ui/endpoints/new""#));
    let (_, home) = get(&f.app, "/ui/e/twcore").await;
    assert!(
        !home.contains("/ui/e/default"),
        "hidden endpoint in the chrome"
    );
    assert!(
        !home.contains("/duplicate"),
        "server admin offered duplicate"
    );
    let (_, danger) = get(&f.app, "/ui/e/twcore/danger").await;
    assert!(
        !danger.contains("/ui/e/twcore/delete"),
        "server admin offered delete"
    );
    let (status, _) = get(&f.app, "/ui/endpoints/new").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = post(&f.app, "/ui/endpoints", "name=x&display_name=X").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, about) = get(&f.app, "/ui/about").await;
    assert_eq!(
        about_endpoint_count(&about).as_deref(),
        Some("1"),
        "About counts only the endpoints the user is assigned to"
    );
    drop(f);
    // No assignment: no endpoint at all.
    let f = fixture_bound(Some(SystemRole::User), &[]).await;
    let (_, overview) = get(&f.app, "/ui").await;
    assert!(!overview.contains("/ui/e/twcore") && !overview.contains("/ui/e/default"));
}

/// Opening an endpoint's FHIR API to anonymous callers (auth `off` or
/// `write-protect`, set or inherited) is a system-admin decision: the
/// endpoint's server admin gets a field error and nothing is saved.
#[tokio::test]
async fn only_a_system_admin_opens_an_endpoints_fhir_api() {
    let f = fixture_bound(Some(SystemRole::User), &[("twcore", ConsoleRole::Admin)]).await;
    let cur = f.store.get("twcore").await.unwrap().unwrap();
    let mut spec = cur.spec.clone();
    let mut auth = helios_endpoints::EndpointAuth {
        mode: AuthMode::Full,
        issuer: Some("https://idp.example/r".into()),
        jwks_url: Some("https://idp.example/c".into()),
        ..Default::default()
    };
    auth.scopes.allow_user = true;
    spec.auth = Some(auth);
    let cur = f
        .store
        .update("twcore", cur.revision, spec, &Actor::bootstrap())
        .await
        .unwrap();
    for body in [
        format!(
            "revision={}&auth_mode=off&scopes_allow_user=on&cors_inherit=on&rl_inherit=on",
            cur.revision
        ),
        // Inheriting the server's mode (off here) opens it too.
        format!(
            "revision={}&auth_inherit=on&cors_inherit=on&rl_inherit=on",
            cur.revision
        ),
    ] {
        let (status, _, html) = post(&f.app, "/ui/e/twcore/security", &body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(
            html.contains("needs the system administrator role"),
            "{body}"
        );
        let stored = f.store.get("twcore").await.unwrap().unwrap();
        assert_eq!(stored.revision, cur.revision, "{body}: nothing saved");
        assert_eq!(stored.spec.auth.unwrap().mode, AuthMode::Full);
    }
}

/// The "Endpoints" figure of the About page (`<dt>Endpoints</dt><dd>n</dd>`).
fn about_endpoint_count(html: &str) -> Option<String> {
    let doc = scraper::Html::parse_document(html);
    let row = scraper::Selector::parse(".ds-dl__row").unwrap();
    let dt = scraper::Selector::parse("dt").unwrap();
    let dd = scraper::Selector::parse("dd").unwrap();
    doc.select(&row).find_map(|r| {
        let term: String = r.select(&dt).next()?.text().collect();
        (term.trim() == "Endpoints")
            .then(|| {
                r.select(&dd)
                    .next()
                    .map(|d| d.text().collect::<String>().trim().to_string())
            })
            .flatten()
    })
}

/// A `user` bound to one endpoint, through the **real** console gate and
/// manager dispatcher (a signed-in session, not a stamped principal): every
/// way of addressing another endpoint answers `404` like an unknown one —
/// its URL, a data page scoped by `HX-Current-URL` or `Referer`, and the
/// remembered `hm_ep` cookie never puts it in the chrome.
#[tokio::test]
async fn a_bound_user_gets_404_for_other_endpoints_through_the_real_gate() {
    use helios_admin_auth::console::testing::{env, runtime, session};
    use helios_admin_auth::console::{ConsoleOptions, NewUser};
    let mut f = fixture_bound(None, &[]).await;
    let (console, _) = runtime(
        env(&[("HFS_CONSOLE_AUTH_MODE", "local")]),
        Some("break-glass-password-1"),
        ConsoleOptions {
            public_base_url: "http://hfs.test".into(),
            recheck: std::time::Duration::from_secs(0),
            cookie_secure: helios_admin_auth::CookieSecure::Never,
            ..Default::default()
        },
    )
    .await;
    let (ann, _) = console
        .create_user(
            "test",
            NewUser {
                username: "Ann".into(),
                role: Some(SystemRole::User),
                password: Some("tidy-Lantern-41-orbit".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    console
        .set_binding("test", "local:ann", "twcore", ConsoleRole::Viewer)
        .await
        .unwrap();
    let (cookie, _) = session(
        &console,
        "local:ann",
        SystemRole::User,
        helios_endpoints::console::ConsoleVia::Local,
        Some(ann.id.clone()),
    )
    .await;
    f.app = f.app.layer(axum::Extension(console));
    let call = |uri: &str, extra: &[(&str, &str)]| {
        let cookie = extra
            .iter()
            .find(|(k, _)| *k == "cookie")
            .map(|(_, v)| v.to_string())
            .unwrap_or_else(|| cookie.clone());
        let mut b = Request::get(uri)
            .header(header::HOST, "hfs.test")
            .header(header::COOKIE, cookie);
        for (k, v) in extra.iter().filter(|(k, _)| *k != "cookie") {
            b = b.header(*k, *v);
        }
        let app = f.app.clone();
        let req = b.body(Body::empty()).unwrap();
        async move { send(&app, req).await }
    };

    // Its own endpoint is served.
    let (status, _, home) = call("/ui/e/twcore", &[]).await;
    assert_eq!(status, StatusCode::OK, "{home}");
    // Another endpoint, by URL, answers like an unknown one.
    let (unknown, _, _) = call("/ui/e/nosuch", &[]).await;
    assert_eq!(unknown, StatusCode::NOT_FOUND);
    for uri in [
        "/ui/e/default",
        "/ui/e/default/config",
        "/ui/e/default/data",
        "/ui/e/default/data/resources?type=Patient",
        "/ui/e/lab",
        "/ui/e/lab/audit",
    ] {
        let (status, _, _) = call(uri, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    // An unscoped data page inherits the referring page's endpoint: hidden
    // there means 404, whether the scope comes from htmx or the Referer.
    for (name, value) in [
        (
            "hx-current-url",
            "http://hfs.test/ui/e/default/data/resources",
        ),
        ("hx-current-url", "/ui/e/lab/data"),
        ("referer", "http://hfs.test/ui/e/default/data/resources"),
    ] {
        let mut extra = vec![(name, value)];
        if name == "hx-current-url" {
            extra.push(("hx-request", "true"));
        }
        let (status, _, _) = call("/ui/resources?type=Patient", &extra).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}: {value}");
    }
    // ... and its own endpoint's scope is served.
    let (status, _, _) = call(
        "/ui/resources?type=Patient",
        &[
            ("hx-current-url", "/ui/e/twcore/data/resources"),
            ("hx-request", "true"),
        ],
    )
    .await;
    assert_ne!(status, StatusCode::NOT_FOUND, "own endpoint scoped by htmx");
    // A remembered endpoint (`hm_ep`) the user cannot see never reaches the
    // chrome of a page outside any endpoint.
    for remembered in ["default", "lab"] {
        let c = format!("{cookie}; hm_ep={remembered}");
        let (status, _, body) = call("/ui/about", &[("cookie", &c)]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            !body.contains(&format!("/ui/e/{remembered}")),
            "hm_ep={remembered} leaked into the chrome"
        );
        assert_eq!(about_endpoint_count(&body).as_deref(), Some("1"));
    }
}

#[tokio::test]
async fn old_addresses_redirect_to_the_endpoint_they_came_from() {
    let f = fixture().await;
    let (status, headers, _) = send(
        &f.app,
        Request::get("/ui/resources?type=Patient")
            .header("sec-fetch-mode", "navigate")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(
        headers[header::LOCATION],
        "/ui/e/default/data/resources?type=Patient"
    );
    let (_, headers, _) = send(
        &f.app,
        Request::get("/ui/batch")
            .header("sec-fetch-mode", "navigate")
            .header(
                header::REFERER,
                "http://localhost/ui/e/twcore/data/resources",
            )
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(headers[header::LOCATION], "/ui/e/twcore/data/batch");
}

#[tokio::test]
async fn data_pages_are_scoped_to_their_endpoint() {
    let f = fixture().await;
    let (status, html) = get(&f.app, "/ui/e/twcore/data/batch").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(r#"<meta name="hfs-tenant" content="twcore">"#));
    // TenantHeader routing: the FHIR base stays the server's, the tenant
    // header selects the endpoint's data.
    assert!(html.contains(r#"<meta name="hfs-fhir-base" content="/fhir">"#));
    // The sidebar carries the endpoint's sections with scoped links (the
    // Settings entry opens General; Security is one of its route tabs), and
    // this page's own route tabs are its Data tools siblings.
    assert!(html.contains(r#"href="/ui/e/twcore/data/resources""#));
    assert!(html.contains(r#"href="/ui/e/twcore/config""#));
    assert!(html.contains(r#"<nav class="route-tabs ds-route-tabs""#));
    assert!(html.contains(r#"href="/ui/e/twcore/data/validate""#));
    assert!(html.contains("TW Core sandbox"));
    let (status, _) = get(&f.app, "/ui/e/twcore/data").await;
    assert_eq!(status, StatusCode::OK, "the endpoint dashboard");
}

#[tokio::test]
async fn about_names_the_brand_and_the_upstream_license() {
    let f = fixture().await;
    let (_, html) = get(&f.app, "/ui/about").await;
    assert!(html.contains("/ui/assets/brand/medweave-logo@2x.png"));
    assert!(html.contains("/ui/assets/brand/medweave-logo-dark@2x.png"));
    assert!(html.contains("MedWeave is based on Helios FHIR Server by Helios Software (MIT)"));
    assert!(html.contains("MIT"));
    assert!(html.contains("github.com/HeliosSoftware/hfs"));
}

#[tokio::test]
async fn brand_assets_are_served() {
    let f = fixture().await;
    for asset in [
        "/ui/assets/brand/favicon.ico",
        "/ui/assets/brand/favicon-16.png",
        "/ui/assets/brand/favicon-32.png",
        "/ui/assets/brand/favicon-48.png",
        "/ui/assets/brand/apple-touch-icon-180.png",
        "/ui/assets/brand/icon-192.png",
        "/ui/assets/brand/icon-512.png",
        "/ui/assets/brand/icon-maskable-512.png",
        "/ui/assets/brand/medweave-mark.png",
        "/ui/assets/brand/medweave-mark@2x.png",
        "/ui/assets/brand/medweave-mark@3x.png",
        "/ui/assets/brand/medweave-wordmark.png",
        "/ui/assets/brand/medweave-wordmark@2x.png",
        "/ui/assets/brand/medweave-wordmark@3x.png",
        "/ui/assets/brand/medweave-wordmark-dark.png",
        "/ui/assets/brand/medweave-wordmark-dark@2x.png",
        "/ui/assets/brand/medweave-wordmark-dark@3x.png",
        "/ui/assets/brand/medweave-logo.png",
        "/ui/assets/brand/medweave-logo@2x.png",
        "/ui/assets/brand/medweave-logo@3x.png",
        "/ui/assets/brand/medweave-logo-dark.png",
        "/ui/assets/brand/medweave-logo-dark@2x.png",
        "/ui/assets/brand/medweave-logo-dark@3x.png",
        "/ui/assets/brand/manifest.webmanifest",
        "/ui/assets/manager.js",
        "/ui/assets/request-busy.js",
    ] {
        let (status, _) = get(&f.app, asset).await;
        assert_eq!(status, StatusCode::OK, "{asset}");
    }
}

/// The `<a class="{class}" …>…</a>` element of `html`.
fn element<'a>(html: &'a str, class: &str) -> &'a str {
    let open = format!(r#"<a class="{class}""#);
    let start = html.find(&open).unwrap_or_else(|| panic!("{open} in page"));
    let end = start + html[start..].find("</a>").expect("closing </a>") + 4;
    &html[start..end]
}

/// The sidebar brand and its topbar twin: MedWeave icon + wordmark (light
/// and dark cut) in every language, linking home, no version line, no
/// Chinese characters.
#[tokio::test]
async fn brand_block_is_the_icon_and_the_wordmark_in_every_language() {
    let f = fixture().await;
    for lang in ["en", "zh-Hant"] {
        let (_, html) = get_lang(&f.app, "/ui", lang).await;
        for class in ["brand", "topbar__brand"] {
            let a = element(&html, class);
            assert!(a.contains(r#"href="/ui""#), "{class} [{lang}]: {a}");
            assert!(a.contains("/ui/assets/brand/medweave-mark.png"), "{a}");
            assert!(
                a.contains("/ui/assets/brand/medweave-mark@2x.png 2x"),
                "{a}"
            );
            assert!(a.contains("/ui/assets/brand/medweave-wordmark.png"), "{a}");
            assert!(
                a.contains("/ui/assets/brand/medweave-wordmark-dark.png"),
                "{a}"
            );
            assert!(
                a.contains(r#"<span class="visually-hidden">MedWeave</span>"#),
                "{a}"
            );
            assert!(
                a.contains(r#"<span class="brand__product">FHIR Server</span>"#),
                "{a}"
            );
            assert!(!a.contains("brand__version"), "version left the block: {a}");
            // Only the screen-reader-only "Home" hint follows the language.
            let visible = match a.find(r#"<span class="visually-hidden"> — "#) {
                Some(i) => &a[..i],
                None => a,
            };
            assert!(
                !visible
                    .chars()
                    .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                "Chinese characters in the {class} brand [{lang}]: {a}"
            );
        }
    }
}

/// Loading feedback (request-busy.js): the layout loads it, and the
/// stylesheet carries the dimmed target, its ring and the field ring.
#[tokio::test]
async fn layout_loads_the_request_busy_indicator() {
    let f = fixture().await;
    let (_, html) = get(&f.app, "/ui").await;
    assert!(html.contains(r#"/request-busy.js" defer></script>"#));
    let css = include_str!("../assets/ds.css");
    for needle in [
        ".ds-is-loading {",
        ".ds-is-loading > * {",
        ".ds-is-loading::after {",
    ] {
        assert!(css.contains(needle), "{needle} in ds.css");
    }
    let js = include_str!("../assets/request-busy.js");
    for needle in [
        "htmx:beforeSend",
        r#"setAttribute("aria-busy", "true")"#,
        "loadend",
        "is-loading",
        "is-requesting",
        "var DELAY = 300;",
    ] {
        assert!(js.contains(needle), "{needle} in request-busy.js");
    }
}

#[test]
fn design_tokens_in_the_stylesheet_match_the_asserted_ones() {
    let css = include_str!("../assets/app.css").to_lowercase();
    for theme in helios_ui_chrome::tokens::THEMES {
        for value in [
            theme.bg,
            theme.surface,
            theme.text,
            theme.muted,
            theme.primary,
            theme.on_primary,
            theme.accent,
            theme.info,
            theme.ok,
            theme.warn,
            theme.danger,
            theme.ok_pill.0,
            theme.ok_pill.1,
            theme.warn_pill.0,
            theme.warn_pill.1,
            theme.danger_pill.0,
            theme.danger_pill.1,
            theme.muted_pill.0,
            theme.muted_pill.1,
            theme.focus,
            theme.surface_2,
            theme.text_3,
        ] {
            assert!(
                css.contains(value),
                "{} token {value} missing from app.css",
                theme.name
            );
        }
    }
    assert!(css.contains(helios_ui_chrome::tokens::BRAND_GRADIENT));
    for (name, value) in helios_ui_chrome::tokens::SCALE {
        assert!(
            css.contains(&format!("{name}: {value};")),
            "scale token {name}: {value} missing from app.css"
        );
    }
}

/// Every `mgr-*` key a template or the manager code uses exists in the
/// English catalog, and zh-Hant defines exactly the same keys.
#[test]
fn manager_catalog_is_complete_in_en_and_zh_hant() {
    use std::collections::BTreeSet;
    fn keys(locale: &str) -> BTreeSet<String> {
        let path = format!("../../locales/{locale}/manager.ftl");
        let src = std::fs::read_to_string(&path).unwrap();
        let res =
            fluent_syntax::parser::parse(src).unwrap_or_else(|(_, e)| panic!("{path}: {e:?}"));
        res.body
            .iter()
            .filter_map(|e| match e {
                fluent_syntax::ast::Entry::Message(m) => Some(m.id.name.clone()),
                _ => None,
            })
            .collect()
    }
    let en = keys("en");
    let zh = keys("zh-Hant");
    assert_eq!(
        en.symmetric_difference(&zh).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "en and zh-Hant manager.ftl differ"
    );
    let mut used = BTreeSet::new();
    let mut stack = vec![
        std::path::PathBuf::from("templates"),
        std::path::PathBuf::from("src/manager"),
    ];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let mut rest = text.as_str();
            while let Some(i) = rest.find("\"mgr-") {
                let tail = &rest[i + 1..];
                let end = tail
                    .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                    .unwrap_or(tail.len());
                let key = &tail[..end];
                // Prefix probes (`w.starts_with("mgr-warn")`) are not keys.
                if !key.ends_with('-') && key != "mgr-warn" {
                    used.insert(key.to_string());
                }
                rest = &tail[end..];
            }
        }
    }
    let missing: Vec<_> = used.difference(&en).collect();
    assert!(
        missing.is_empty(),
        "keys used but not in en/manager.ftl: {missing:?}"
    );
}

/// The endpoint switcher (console redesign §5.2) is a chip with the
/// endpoint's state dot and its full name — no initials avatar any more, so
/// a name with brackets ("Sandbox (demo)") or in Chinese shows as written.
#[tokio::test]
async fn switcher_initials_skip_punctuation_and_handle_cjk() {
    let f = fixture().await;
    let (s, _, _) = post(
        &f.app,
        "/ui/e/twcore/config",
        "revision=1&display_name=Sandbox+%28demo%29",
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (_, html) = get(&f.app, "/ui/e/twcore").await;
    assert!(
        html.contains(r#"<span class="endpoint-switch__name">Sandbox (demo)</span>"#),
        "the chip names the endpoint"
    );
    assert!(!html.contains(">S(<"), "no bracket as an initial");

    let (s, _, _) = post(
        &f.app,
        "/ui/e/twcore/config",
        "revision=2&display_name=%E8%87%BA%E5%A4%A7+%E6%B8%AC%E8%A9%A6",
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (_, html) = get(&f.app, "/ui/e/twcore").await;
    assert!(
        html.contains(r#"<span class="endpoint-switch__name">臺大 測試</span>"#),
        "a CJK name as written"
    );
}

/// hm/vd-layout: the collapsible sidebar. The toggle sits in the sidebar with
/// its shortcut and both translated labels, the endpoint chip carries the
/// avatar the icon rail shows, and the page loads the script that wires it.
#[tokio::test]
async fn the_manager_sidebar_carries_its_collapse_toggle_in_both_languages() {
    let f = fixture().await;
    for (lang, collapse, expand) in [
        ("en", "Collapse sidebar", "Expand sidebar"),
        ("zh-Hant", "收合側邊欄", "展開側邊欄"),
    ] {
        let (status, html) = get_lang(&f.app, "/ui/e/default", lang).await;
        assert_eq!(status, StatusCode::OK);
        let aside = &html[html.find(r#"<aside class="sidebar""#).unwrap()..];
        let aside = &aside[..aside.find("</aside>").unwrap()];
        assert!(
            aside.contains("data-sb-toggle"),
            "[{lang}] toggle inside the sidebar"
        );
        assert!(aside.contains(r#"aria-controls="sidebar""#));
        assert!(aside.contains(r#"aria-keyshortcuts="Control+B Meta+B""#));
        assert!(
            aside.contains(&format!(r#"data-label-collapse="{collapse}""#)),
            "[{lang}]"
        );
        assert!(
            aside.contains(&format!(r#"data-label-expand="{expand}""#)),
            "[{lang}]"
        );
        assert!(
            aside.contains(r#"class="ep-chip__avatar""#),
            "[{lang}] endpoint avatar"
        );
        assert!(html.contains("/sidebar-collapse.js"), "[{lang}] script");
    }
}

/// Phase C: every manager console page declares its page type (DESIGN.md
/// § 6) — the layout puts `data-page-type` on `<main>`, which the
/// page-template guard reads to know which geometry to assert.
#[tokio::test]
async fn every_manager_page_declares_its_page_type() {
    let f = fixture().await;
    for (path, kind) in [
        ("/ui", "dashboard"),
        ("/ui/e/twcore", "dashboard"),
        ("/ui/e/twcore/config", "settings"),
        ("/ui/e/twcore/security", "settings"),
        ("/ui/e/twcore/validation", "settings"),
        ("/ui/e/twcore/terminology", "settings"),
        ("/ui/e/twcore/sync", "list"),
        ("/ui/e/twcore/audit", "list"),
        ("/ui/e/twcore/history", "list"),
        ("/ui/e/twcore/duplicate", "wizard"),
        ("/ui/e/lab/delete", "wizard"),
        ("/ui/endpoints/new", "wizard"),
        ("/ui/about", "detail"),
        ("/ui/e/nope", "message"),
    ] {
        let (status, html) = get(&f.app, path).await;
        assert!(
            status.is_success() || status == StatusCode::NOT_FOUND,
            "{path}: {status}"
        );
        assert!(
            html.contains(&format!(r#"data-page-type="{kind}""#)),
            "{path} must render the {kind} page template"
        );
    }
}
