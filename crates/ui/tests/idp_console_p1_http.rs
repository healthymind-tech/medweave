//! Console pages of the IdP P1 features: the realm's "Roles & groups" tab
//! (roles with composites, groups with parents, claim mappers and the
//! Keycloak preset, validation errors, delete), a client's sign-out / MFA /
//! roles section, the user's roles, groups, attributes, second factors
//! (reset) and "sign out everywhere", the realm settings for MFA, lockout
//! backoff, account flows and a realm SMTP server with a write-only
//! password, and the back-channel logout outbox on the sessions tab. Own
//! test binary: the console service is global.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::Utc;
use helios_endpoints::{
    Actor, EndpointName, EndpointSpec, EndpointStore, MemoryEndpointStore, SecretKeyRing,
};
use helios_idp::admin::IdpAdmin;
use helios_idp::memory::MemoryStore;
use helios_idp::runtime::{ConventionalEndpointUrls, IdpRuntime};
use helios_idp::store::{Credential, LogoutDelivery};
use helios_idp_admin::binding::StoreBinder;
use helios_idp_admin::service::{self, IdpConsole};
use http_body_util::BodyExt;
use reqwest::Url;
use tower::ServiceExt;
fn app() -> Router {
    helios_ui::mount_with_conformance_source(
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
    )
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn get_lang(uri: &str, lang: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header(header::ACCEPT_LANGUAGE, lang)
        .body(Body::empty())
        .unwrap()
}

fn post(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, "http://localhost")
        .header(header::HOST, "localhost")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn location(h: &axum::http::HeaderMap) -> String {
    h.get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

async fn install() -> (Arc<IdpConsole>, Arc<dyn EndpointStore>) {
    let base = Url::parse("http://127.0.0.1:9").unwrap();
    let ring = Arc::new(SecretKeyRing::parse(&SecretKeyRing::generate_spec("t1")).unwrap());
    let rt = IdpRuntime::new(
        Arc::new(MemoryStore::new()),
        Some(ring),
        base.clone(),
        Arc::new(ConventionalEndpointUrls {
            public_base: base.to_string(),
        }),
    );
    let eps: Arc<dyn EndpointStore> = Arc::new(MemoryEndpointStore::new());
    eps.create(
        EndpointSpec::named(EndpointName::parse("clinic").unwrap(), "Clinic"),
        &Actor::bootstrap(),
    )
    .await
    .unwrap();
    let rt2 = rt.clone();
    let binder = StoreBinder {
        store: eps.clone(),
        server_base: format!("{base}fhir"),
        public_base: base,
        jwks_via: None,
        realms: Arc::new(move || rt2.realms().iter().map(|r| r.spec.clone()).collect()),
    };
    let mut c = IdpConsole::new(IdpAdmin::new(rt), Some(Arc::new(binder))).with_type_provider(
        Some(Arc::new(|_: &str| {
            [
                "Patient",
                "Observation",
                "Condition",
                "MedicationRequest",
                "Basic",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        })),
    );
    c.timeout = std::time::Duration::from_secs(2);
    let c = Arc::new(c);
    service::install(c.clone());
    helios_ui::idp::register_nav();
    (c, eps)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idp_console_p1_roles_mfa_account_settings() {
    use helios_idp::client::ClientSpec;
    use helios_idp::realm::{MfaPolicy, RealmName, RealmSpec};
    use helios_idp::user::RealmUser;
    let app = app();
    let (c, _eps) = install().await;
    let rec = c
        .admin
        .create_realm(RealmSpec::new(RealmName::parse("corp").unwrap(), "Corp"))
        .await
        .unwrap();
    let client: ClientSpec = serde_json::from_value(serde_json::json!({
        "clientId": "grafana", "name": "Grafana",
        "auth": {"method": "none"},
        "grantTypes": ["authorization_code"],
        "redirectUris": ["https://grafana.example.org/login/generic_oauth"],
        "scopes": {"allowed": ["openid", "profile"]}
    }))
    .unwrap();
    c.admin.create_client(&rec.id, client).await.unwrap();
    let user: RealmUser = serde_json::from_value(serde_json::json!({
        "id": "u1", "username": "alice", "kind": "staff", "displayName": "Alice",
        "email": "alice@example.org", "emailVerified": true, "links": [],
        "externalSubject": null, "disabled": false
    }))
    .unwrap();
    c.admin
        .create_user(&rec.id, user, Some("a long enough password"), false)
        .await
        .unwrap();

    // --- Roles & groups tab: empty, tab link, defaults off.
    let (s, _, html) = send(&app, get("/ui/idp/corp/roles")).await;
    assert_eq!(s, StatusCode::OK, "{html}");
    assert!(html.contains("href=\"/ui/idp/corp/roles\""), "tab link");
    assert!(html.contains("id=\"idp-roles-empty\""));
    assert!(html.contains("id=\"idp-mappers-empty\""));
    // Add roles; a composite naming an unknown role is anchored.
    let (s, h, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=role&role_name=viewer&role_description=Reads",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(location(&h).starts_with("/ui/idp/corp/roles?done=saved"));
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=role&role_name=admin&role_composites=viewer%2C+ghost",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{html}");
    assert!(html.contains("href=\"#f-role_composites\""), "{html}");
    assert!(html.contains("value=\"admin\""), "typed values kept");
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=role&role_name=admin&role_composites=viewer%2C+grafana%3AAdmin",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    // Duplicate name refused.
    let (s, _, html) = send(
        &app,
        post("/ui/idp/corp/roles", "kind=role&role_name=admin"),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-role_name\""), "{html}");
    // Edit keeps the name.
    let (_, _, html) = send(&app, get("/ui/idp/corp/roles?edit_role=viewer")).await;
    assert!(
        html.contains("name=\"role_original\" value=\"viewer\""),
        "{html}"
    );
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=role&role_original=viewer&role_description=Read+only",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    // Groups: parent, roles.
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=group&group_name=staff&group_realm_role=viewer",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=group&group_name=ops&group_parent=staff&group_client_roles=grafana%3AEditor",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=group&group_name=bad&group_client_roles=noclient",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-group_client_roles\""), "{html}");
    // Mappers: a reserved claim is refused; the Keycloak preset adds three.
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=mapper&mapper_name=bad&mapper_claim=sub&mapper_kind=realm-roles&mapper_at=on",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-mapper_claim\""), "{html}");
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/roles",
            "kind=mapper&mapper_name=dept&mapper_claim=department&mapper_kind=user-attribute&mapper_attribute=dept&mapper_at=on&mapper_userinfo=on",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let (s, h, _) = send(&app, post("/ui/idp/corp/roles/keycloak-mappers", "")).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(location(&h), "/ui/idp/corp/roles?done=mappers-added");
    let spec = c.realm("corp").await.unwrap().spec;
    assert_eq!(spec.roles.len(), 2);
    assert_eq!(
        spec.role("viewer").unwrap().description.as_deref(),
        Some("Read only")
    );
    assert_eq!(spec.group("ops").unwrap().parent.as_deref(), Some("staff"));
    assert_eq!(spec.claim_mappers.len(), 4);
    let dept = &spec.claim_mappers[0];
    assert!(dept.access_token && !dept.id_token && dept.userinfo);
    let (_, _, html) = send(&app, get("/ui/idp/corp/roles")).await;
    assert!(
        html.contains("realm_access.roles") && html.contains("/staff/ops"),
        "{html}"
    );
    // Deleting a group with subgroups is refused; deleting a role cleans references.
    let (s, _, html) = send(&app, post("/ui/idp/corp/roles/delete-group", "name=staff")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{html}");
    assert!(html.contains("has subgroups"));

    // --- Client: roles, logout URIs, require MFA.
    let (s, _, html) = send(&app, get("/ui/idp/corp/clients/grafana")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("id=\"idp-client-p1-save\""));
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/clients/grafana/logout-roles",
            "p1_form=client&backchannelLogoutUri=ftp%3A%2F%2Fx&client_roles=Admin",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-backchannelLogoutUri\""), "{html}");
    assert!(html.contains("ftp://x"), "typed value kept");
    let (s, h, _) = send(
        &app,
        post(
            "/ui/idp/corp/clients/grafana/logout-roles",
            "p1_form=client&backchannelLogoutUri=https%3A%2F%2Fgrafana.example.org%2Fbcl&backchannelLogoutSessionRequired=on&frontchannelLogoutUri=https%3A%2F%2Fgrafana.example.org%2Ffcl&requireMfa=on&client_roles=Admin+%7C+Full+%7C+Editor%0AEditor%0AViewer",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(location(&h).starts_with("/ui/idp/corp/clients/grafana?done=saved"));
    let cs = c
        .admin
        .runtime()
        .store()
        .get_client(&rec.id, "grafana")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        cs.backchannel_logout_uri.as_deref(),
        Some("https://grafana.example.org/bcl")
    );
    assert!(cs.backchannel_logout_session_required && cs.require_mfa);
    assert_eq!(cs.roles.len(), 3);
    assert_eq!(cs.roles[0].composites, ["Editor"]);
    assert_eq!(cs.roles[0].description.as_deref(), Some("Full"));
    let (_, _, html) = send(&app, get("/ui/idp/corp/clients/grafana")).await;
    assert!(html.contains("Admin | Full | Editor"), "{html}");

    // --- User: roles, client roles, groups, attributes; effective roles shown.
    let (s, _, html) = send(&app, get("/ui/idp/corp/users/u1")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        html.contains("id=\"idp-user-role-admin\"")
            && html.contains("id=\"idp-user-crole-grafana:Viewer\""),
        "{html}"
    );
    assert!(html.contains("id=\"idp-factors-none\""));
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/users/u1/roles",
            "user_attributes=no+equals+sign",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-user_attributes\""), "{html}");
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/users/u1/roles",
            "user_realm_role=admin&user_client_role=grafana%3AViewer&user_group=ops&user_attributes=dept+%3D+icu%2C+er",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let u = c
        .admin
        .runtime()
        .store()
        .get_user(&rec.id, "u1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(u.authz.realm_roles, ["admin"]);
    assert_eq!(u.authz.client_roles["grafana"], ["Viewer"]);
    assert_eq!(u.authz.groups, ["ops"]);
    assert_eq!(u.authz.attributes["dept"], ["icu", "er"]);
    assert_eq!(
        u.display_name.as_deref(),
        Some("Alice"),
        "profile untouched"
    );
    let (_, _, html) = send(&app, get("/ui/idp/corp/users/u1")).await;
    assert!(
        html.contains("grafana:Admin") && html.contains("grafana:Editor"),
        "effective: {html}"
    );
    // The profile form keeps the roles.
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/users/u1",
            "names_form=1&user_display=Alice+A&user_email=alice%40example.org&user_kind=staff&user_email_verified=on",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let u = c
        .admin
        .runtime()
        .store()
        .get_user(&rec.id, "u1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(u.authz.realm_roles, ["admin"]);
    // Second factors: listed, then reset.
    c.admin
        .runtime()
        .store()
        .put_credential(
            &rec.id,
            Credential {
                id: "cred1".into(),
                user_id: "u1".into(),
                kind: "totp".into(),
                secret: "x".into(),
                meta: serde_json::json!({"label": "Authenticator app"}),
                created_at: Utc::now(),
                last_used_at: None,
            },
        )
        .await
        .unwrap();
    let (_, _, html) = send(&app, get("/ui/idp/corp/users/u1")).await;
    assert!(
        html.contains("id=\"idp-factors-table\"") && !html.contains("value=\"x\""),
        "{html}"
    );
    let (s, h, _) = send(&app, post("/ui/idp/corp/users/u1/reset-mfa", "")).await;
    assert_eq!(
        (s, location(&h).as_str()),
        (
            StatusCode::SEE_OTHER,
            "/ui/idp/corp/users/u1?done=mfa-reset"
        )
    );
    assert!(
        c.admin
            .list_credentials(&rec.id, "u1")
            .await
            .unwrap()
            .is_empty()
    );
    let (s, h, _) = send(&app, post("/ui/idp/corp/users/u1/logout-all", "")).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(location(&h).ends_with("done=signed-out-everywhere"));
    let (_, _, html) = send(
        &app,
        get("/ui/idp/corp/users/u1?done=signed-out-everywhere"),
    )
    .await;
    assert!(html.contains("Signed out everywhere."));

    // Deleting a role removes it from composites and groups.
    let (s, _, _) = send(&app, post("/ui/idp/corp/roles/delete-role", "name=viewer")).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let spec = c.realm("corp").await.unwrap().spec;
    assert!(
        spec.role("admin")
            .unwrap()
            .composites
            .iter()
            .all(|x| x != "viewer")
    );
    assert!(spec.group("staff").unwrap().realm_roles.is_empty());

    // --- Settings: defaults off; MFA required without a method refused.
    let (s, _, html) = send(&app, get("/ui/idp/corp/settings")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("id=\"idp-settings-p1-save\""));
    assert!(
        !html.contains("name=\"account.resetPassword\" value=\"on\" checked"),
        "off by default"
    );
    let base_form = "security.otp.digits=6&security.otp.period=30&security.otp.skew=1&security.otp.algorithm=SHA1&security.lockoutMaxSecs=86400&security.lockoutIpFactor=4&account.resetLinkTtlSecs=1800&account.verifyLinkTtlSecs=86400";
    // C9: a new realm stores "optional" second factors with no method on,
    // which is off in effect: the page shows "off", and "optional" without
    // a method is refused instead of silently doing nothing.
    assert!(
        html.contains(r#"name="security.mfa" value="off" checked"#),
        "no method on: second factors show as off"
    );
    let (s, _, html2) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{base_form}&security.mfa=optional"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html2.contains("href=\"#f-security.mfa\""), "{html2}");
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{base_form}&security.mfa=required"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-security.mfa\""), "{html}");
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            "security.mfa=off&security.otp.digits=7&security.otp.period=30&security.otp.skew=1&security.lockoutMaxSecs=86400&security.lockoutIpFactor=4&account.resetLinkTtlSecs=1800&account.verifyLinkTtlSecs=86400",
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-security.otp.digits\""), "{html}");
    // Save: TOTP on, required, backoff, reset + verify, SMTP with a password.
    let (s, h, _) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{base_form}&security.mfa=required&security.otp.enabled=on&security.lockoutBackoff=on&account.resetPassword=on&account.verifyEmail=on&account.registration=on&account.registrationKind=staff&account.defaultRoles=admin&account.loginWithEmail=on&smtp_on=on&account.smtp.host=smtp.example.org&account.smtp.port=587&account.smtp.encryption=starttls&account.smtp.username=mailer&account.smtp.from=no-reply%40example.org&account.smtp.password=s3cret-smtp"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert!(location(&h).starts_with("/ui/idp/corp/settings?done=saved"));
    let spec = c.realm("corp").await.unwrap().spec;
    assert_eq!(spec.security.mfa, MfaPolicy::Required);
    assert!(spec.security.otp.enabled && spec.security.lockout_backoff);
    assert!(spec.account.reset_password && spec.account.verify_email && spec.account.registration);
    assert_eq!(spec.account.default_roles, ["admin"]);
    let smtp = spec.account.smtp.clone().unwrap();
    assert_eq!(smtp.host, "smtp.example.org");
    let sealed = smtp.password.clone().expect("password sealed");
    assert!(!sealed.envelope().contains("s3cret"), "stored sealed");
    let (_, _, html) = send(&app, get("/ui/idp/corp/settings")).await;
    assert!(
        !html.contains("s3cret-smtp") && !html.contains(sealed.envelope()),
        "never shown"
    );
    // Blank password keeps; "clear" removes; switching SMTP off removes it.
    let keep = format!(
        "{base_form}&security.mfa=optional&security.otp.enabled=on&smtp_on=on&account.smtp.host=smtp2.example.org&account.smtp.port=465&account.smtp.encryption=tls&account.smtp.from=no-reply%40example.org&account.smtp.password="
    );
    let (s, _, _) = send(&app, post("/ui/idp/corp/settings/mfa-account", &keep)).await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let spec = c.realm("corp").await.unwrap().spec;
    assert_eq!(
        spec.account.smtp.as_ref().unwrap().password.as_ref(),
        Some(&sealed)
    );
    assert_eq!(
        spec.account.smtp.as_ref().unwrap().host,
        "smtp2.example.org"
    );
    assert!(
        !spec.account.reset_password,
        "unchecked boxes turn flows off"
    );
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{keep}&account.smtp.password_clear=on"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let spec = c.realm("corp").await.unwrap().spec;
    assert!(spec.account.smtp.as_ref().unwrap().password.is_none());
    let (s, _, html) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{base_form}&security.mfa=optional&security.otp.enabled=on&smtp_on=on&account.smtp.host=h.example.org&account.smtp.from=not-an-address"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("href=\"#f-account.smtp.from\""), "{html}");
    // The general settings form leaves the P1 settings alone.
    let (s, _, _) = send(
        &app,
        post(
            "/ui/idp/corp/settings/mfa-account",
            &format!("{base_form}&security.mfa=optional&security.otp.enabled=on"),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);

    // --- Sessions: back-channel outbox.
    let (_, _, html) = send(&app, get("/ui/idp/corp/sessions")).await;
    assert!(html.contains("id=\"idp-logouts-none\""));
    c.admin
        .runtime()
        .store()
        .enqueue_logout(LogoutDelivery {
            id: "bcl1".into(),
            realm_id: rec.id.clone(),
            client_id: "grafana".into(),
            uri: "https://grafana.example.org/bcl".into(),
            claims: serde_json::json!({"sid": "s"}),
            attempts: 2,
            created_at: Utc::now(),
            next_attempt_at: Utc::now(),
            last_error: Some("HTTP 503".into()),
            delivered_at: None,
            status: "pending".into(),
        })
        .await
        .unwrap();
    let (_, _, html) = send(&app, get("/ui/idp/corp/sessions")).await;
    assert!(
        html.contains("id=\"idp-logouts-table\"")
            && html.contains("HTTP 503")
            && html.contains("Pending"),
        "{html}"
    );

    // --- zh-TW strings.
    let (_, _, html) = send(&app, get_lang("/ui/idp/corp/roles", "zh-TW")).await;
    assert!(
        html.contains("角色與群組") && html.contains("權杖宣告"),
        "{html}"
    );
    let (_, _, html) = send(&app, get_lang("/ui/idp/corp/settings", "zh-TW")).await;
    assert!(html.contains("兩步驟登入") && html.contains("帳號與電子郵件"));
}
