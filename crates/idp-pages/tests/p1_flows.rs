//! P1 flows through the real protocol server and the hosted pages: TOTP
//! (enrolment, challenge, replay, recovery codes, lockout), required MFA,
//! `acr_values` step-up, roles/groups claims, the account console, the
//! e-mail flows (reset, verification, registration) with an in-memory
//! mailer, back-channel and front-channel logout, Keycloak hash import with
//! rehash, and the admin MFA reset / sign-out-everywhere.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::http::{HeaderValue, StatusCode, header};
use axum_test::{TestResponse, TestServer};
use helios_endpoints::SecretKeyRing;
use helios_idp::admin::IdpAdmin;
use helios_idp::client::ClientSpec;
use helios_idp::events::{IdpEvent, MemoryEventSink};
use helios_idp::mail::{MemoryMailer, ServerSmtp};
use helios_idp::memory::MemoryStore;
use helios_idp::mfa;
use helios_idp::realm::{MfaPolicy, OtpAlgorithm, RealmName, RealmSpec};
use helios_idp::runtime::{ConventionalEndpointUrls, IdpRuntime};
use helios_idp::store::IdpStore;
use helios_idp::user::RealmUser;
use helios_idp_pages::csrf::CsrfKey;
use helios_idp_pages::directory::MemoryPatientDirectory;
use helios_idp_pages::lockout::Lockout;
use helios_idp_pages::{Pages, PagesConfig};
use helios_idp_server::{IdpServer, IdpServerOptions};
use serde_json::{Value, json};

const ORIGIN: &str = "http://localhost";
const CB: &str = "https://rp.example/cb";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk-long-enough-verifier";

struct Env {
    server: TestServer,
    rt: Arc<IdpRuntime>,
    realm_id: String,
    events: Arc<MemoryEventSink>,
    mailer: Arc<MemoryMailer>,
}

fn smtp() -> ServerSmtp {
    ServerSmtp::from_lookup(|k| {
        match k {
            "HFS_IDP_SMTP_HOST" => Some("mail.test"),
            "HFS_IDP_SMTP_FROM" => Some("no-reply@clinic.test"),
            "HFS_IDP_SMTP_ENCRYPTION" => Some("none"),
            _ => None,
        }
        .map(String::from)
    })
    .unwrap()
    .unwrap()
}

async fn env_with(edit: impl FnOnce(&mut RealmSpec)) -> Env {
    let store: Arc<dyn IdpStore> = Arc::new(MemoryStore::new());
    let ring = Arc::new(SecretKeyRing::parse(&SecretKeyRing::generate_spec("k1")).unwrap());
    let rt = IdpRuntime::new(
        store,
        Some(ring),
        url::Url::parse(ORIGIN).unwrap(),
        Arc::new(ConventionalEndpointUrls {
            public_base: ORIGIN.into(),
        }),
    );
    let events = Arc::new(MemoryEventSink::default());
    rt.set_event_sink(events.clone());
    let admin = IdpAdmin::new(rt.clone());
    let mut spec = RealmSpec::new(RealmName::parse("clinic").unwrap(), "Riverside Clinic");
    spec.security.lockout_threshold = 3;
    edit(&mut spec);
    let realm = admin.create_realm(spec).await.unwrap();
    let client: ClientSpec = serde_json::from_value(json!({
        "clientId": "rp", "name": "Generic RP",
        "auth": {"method": "none"},
        "grantTypes": ["authorization_code", "refresh_token"],
        "redirectUris": [CB],
        "postLogoutRedirectUris": ["https://rp.example/bye"],
        "scopes": {"allowed": ["openid", "profile", "email", "offline_access"]},
        "trusted": true,
        "backchannelLogoutUri": "https://rp.example/bcl",
        "frontchannelLogoutUri": "https://rp.example/fcl",
        "roles": [{"name": "editor"}, {"name": "viewer"}]
    }))
    .unwrap();
    admin.create_client(&realm.id, client).await.unwrap();
    let strict: ClientSpec = serde_json::from_value(json!({
        "clientId": "strict", "name": "Strict RP",
        "auth": {"method": "none"},
        "grantTypes": ["authorization_code"],
        "redirectUris": [CB],
        "scopes": {"allowed": ["openid", "profile"]},
        "trusted": true,
        "requireMfa": true
    }))
    .unwrap();
    admin.create_client(&realm.id, strict).await.unwrap();
    let user =
        |id: &str, name: &str, email: Option<&str>, verified: bool, extra: Value| -> RealmUser {
            let mut v = json!({
                "id": id, "username": name, "kind": "staff", "displayName": name,
                "email": email, "emailVerified": verified, "links": [],
                "externalSubject": null, "disabled": false
            });
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            serde_json::from_value(v).unwrap()
        };
    for (u, pw) in [
        (
            user(
                "u-alice",
                "alice",
                Some("alice@clinic.test"),
                true,
                json!({"realmRoles": ["admin"], "clientRoles": {"rp": ["editor"]},
                       "groups": ["ward-a"], "attributes": {"dept": ["icu"]}}),
            ),
            "alice-password-1",
        ),
        (
            user("u-bob", "bob", Some("bob@clinic.test"), false, json!({})),
            "bob-password-123",
        ),
    ] {
        admin
            .create_user(&realm.id, u, Some(pw), false)
            .await
            .unwrap();
    }
    rt.reload().await.unwrap();
    let server = IdpServer::new(rt.clone(), IdpServerOptions::default());
    let mailer = Arc::new(MemoryMailer::default());
    let pages = Pages::new(
        rt.clone(),
        server.completer(),
        Arc::new(MemoryPatientDirectory {
            patients: HashMap::new(),
        }),
        Lockout::new(Arc::new(
            helios_admin_auth::store::testing::MemoryStore::default(),
        )),
        CsrfKey::random(),
        PagesConfig {
            public_origin: ORIGIN.into(),
            secure_cookies: false,
            trust_forwarded: false,
        },
    )
    .with_mail(mailer.clone(), Some(smtp()));
    let app = server.router().merge(helios_idp_pages::router(pages));
    Env {
        server: TestServer::new(app).unwrap(),
        rt,
        realm_id: realm.id,
        events,
        mailer,
    }
}

fn otp_on(s: &mut RealmSpec) {
    s.security.otp.enabled = true;
}

#[derive(Default, Clone)]
struct Browser {
    jar: BTreeMap<String, String>,
}

impl Browser {
    fn cookie_header(&self) -> Option<HeaderValue> {
        if self.jar.is_empty() {
            return None;
        }
        let s: Vec<String> = self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect();
        HeaderValue::from_str(&s.join("; ")).ok()
    }
    fn absorb(&mut self, r: &TestResponse) {
        for v in r.headers().get_all(header::SET_COOKIE) {
            let s = v.to_str().unwrap();
            let first = s.split(';').next().unwrap();
            let (k, val) = first.split_once('=').unwrap();
            if val.is_empty() || s.contains("Max-Age=0") {
                self.jar.remove(k);
            } else {
                self.jar.insert(k.to_string(), val.to_string());
            }
        }
    }
    async fn get(&mut self, s: &TestServer, path: &str) -> TestResponse {
        let mut req = s.get(path);
        if let Some(c) = self.cookie_header() {
            req = req.add_header(header::COOKIE, c);
        }
        let r = req.await;
        self.absorb(&r);
        r
    }
    async fn post(&mut self, s: &TestServer, path: &str, body: &[(&str, &str)]) -> TestResponse {
        let encoded: String = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(body.iter())
            .finish();
        let mut req = s
            .post(path)
            .text(encoded)
            .content_type("application/x-www-form-urlencoded")
            .add_header(header::ORIGIN, HeaderValue::from_static(ORIGIN));
        if let Some(c) = self.cookie_header() {
            req = req.add_header(header::COOKIE, c);
        }
        let r = req.await;
        self.absorb(&r);
        r
    }
}

fn location(r: &TestResponse) -> String {
    r.maybe_header(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

fn local(url: &str) -> String {
    url.strip_prefix(ORIGIN).unwrap_or(url).to_string()
}

fn field(html: &str, name: &str) -> String {
    let pat = format!("name=\"{name}\" value=\"");
    let start = html
        .find(&pat)
        .unwrap_or_else(|| panic!("no {name} in {html}"))
        + pat.len();
    html[start..start + html[start..].find('"').unwrap()]
        .replace("&#x2b;", "+")
        .replace("&#43;", "+")
}

fn query_of(url: &str) -> HashMap<String, String> {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn authorize_url(client: &str, scope: &str, extra: &[(&str, &str)]) -> String {
    let challenge = helios_idp::pkce::s256_challenge(VERIFIER);
    let mut q = form_urlencoded::Serializer::new(String::new());
    q.extend_pairs([
        ("response_type", "code"),
        ("client_id", client),
        ("redirect_uri", CB),
        ("scope", scope),
        ("state", "st-1"),
        ("nonce", "n-1"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
    ]);
    q.extend_pairs(extra.iter());
    format!("/idp/clinic/authorize?{}", q.finish())
}

async fn start(e: &Env, b: &mut Browser, client: &str, extra: &[(&str, &str)]) -> String {
    let r = b
        .get(
            &e.server,
            &authorize_url(client, "openid profile email offline_access", extra),
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::SEE_OTHER, "{}", r.text());
    local(&location(&r))
}

async fn login(e: &Env, b: &mut Browser, login_path: &str, user: &str, pw: &str) -> TestResponse {
    let page = b.get(&e.server, login_path).await;
    assert_eq!(page.status_code(), StatusCode::OK, "{}", page.text());
    let html = page.text();
    b.post(
        &e.server,
        "/idp/clinic/login",
        &[
            ("ix", &field(&html, "ix")),
            ("csrf", &field(&html, "csrf")),
            ("username", user),
            ("password", pw),
        ],
    )
    .await
}

async fn token(e: &Env, client: &str, code: &str) -> Value {
    let r = e
        .server
        .post("/idp/clinic/token")
        .text(
            form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", CB),
                    ("client_id", client),
                    ("code_verifier", VERIFIER),
                ])
                .finish(),
        )
        .content_type("application/x-www-form-urlencoded")
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    r.json()
}

fn claims(jwt: &str) -> Value {
    use base64::Engine;
    let p = jwt.split('.').nth(1).unwrap();
    serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(p)
            .unwrap(),
    )
    .unwrap()
}

fn code_of(r: &TestResponse) -> String {
    let cb = location(r);
    assert!(
        cb.starts_with(CB),
        "expected the app callback, got {cb:?}: {}",
        r.text()
    );
    query_of(&cb)["code"].clone()
}

/// The TOTP seed shown on an enrolment page.
fn seed_of(html: &str) -> Vec<u8> {
    let i = html.find("id=\"idp-mfa-secret\"").expect("secret shown");
    let rest = &html[i..];
    let s = &rest[rest.find('>').unwrap() + 1..rest.find("</code>").unwrap()];
    mfa::base32_decode(s).unwrap()
}

fn totp(seed: &[u8], offset: i64) -> String {
    totp_at(seed, now_step() + offset)
}

/// The current 30 s TOTP step.
fn now_step() -> i64 {
    mfa::time_step(chrono::Utc::now().timestamp(), 30)
}

/// The code of one absolute TOTP step: a replay test must re-send exactly
/// the step it used, not "the current step", which may have moved on.
fn totp_at(seed: &[u8], step: i64) -> String {
    mfa::hotp(seed, step as u64, 6, OtpAlgorithm::Sha1)
}

/// Signs in to the account console.
async fn account_login(e: &Env, b: &mut Browser, user: &str, pw: &str) -> TestResponse {
    let page = b.get(&e.server, "/idp/clinic/account").await;
    let html = page.text();
    assert!(html.contains("/idp/clinic/account/login"), "{html}");
    b.post(
        &e.server,
        "/idp/clinic/account/login",
        &[
            ("ix", "account"),
            ("csrf", &field(&html, "csrf")),
            ("username", user),
            ("password", pw),
        ],
    )
    .await
}

/// Enrols TOTP through the account console; returns (seed, recovery codes,
/// the TOTP step the enrolment code belonged to).
async fn enrol_in_account(e: &Env, b: &mut Browser) -> (Vec<u8>, Vec<String>, i64) {
    let page = b.get(&e.server, "/idp/clinic/account/totp").await;
    assert_eq!(page.status_code(), StatusCode::OK, "{}", page.text());
    let html = page.text();
    assert!(html.contains("<svg"), "QR code rendered");
    let seed = seed_of(&html);
    let step = now_step();
    let r = b
        .post(
            &e.server,
            "/idp/clinic/account/totp",
            &[
                ("csrf", &field(&html, "csrf")),
                ("code", &totp_at(&seed, step)),
            ],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    (seed, recovery_codes(&r.text()), step)
}

fn recovery_codes(html: &str) -> Vec<String> {
    let mut out = vec![];
    let list = &html[html.find("id=\"idp-recovery-codes\"").expect("codes shown")..];
    for part in list.split("<code>").skip(1) {
        let c = &part[..part.find("</code>").unwrap()];
        if c.len() == 19 {
            out.push(c.to_string());
        }
    }
    out
}

/// From a `/mfa?ix=` redirect: submit `code`.
async fn mfa_submit(e: &Env, b: &mut Browser, mfa_path: &str, code: &str) -> TestResponse {
    let page = b.get(&e.server, mfa_path).await;
    assert_eq!(page.status_code(), StatusCode::OK, "{}", page.text());
    let html = page.text();
    b.post(
        &e.server,
        "/idp/clinic/mfa",
        &[
            ("ix", &field(&html, "ix")),
            ("csrf", &field(&html, "csrf")),
            ("code", code),
        ],
    )
    .await
}

// ------------------------------------------------------------------ tests

#[tokio::test]
async fn defaults_keep_password_only_sign_in_with_acr_1() {
    let e = env_with(|_| {}).await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[("acr_values", "2")]).await;
    let r = login(&e, &mut b, &lp, "alice", "alice-password-1").await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let id = claims(t["id_token"].as_str().unwrap());
    // MFA is not enabled in the realm: acr_values=2 cannot be satisfied
    // (voluntary claim), the sign-in is a password one.
    assert_eq!(id["acr"], "1");
    assert_eq!(id["amr"], json!(["pwd"]));
    let at = claims(t["access_token"].as_str().unwrap());
    assert_eq!(at["acr"], "1");
    // No claim mappers: no role claims.
    assert!(at.get("realm_access").is_none());
    assert!(id.get("groups").is_none());
    // The login page shows no reset / registration links.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let html = b2.get(&e.server, &lp).await.text();
    assert!(!html.contains("idp-forgot-link") && !html.contains("idp-register-link"));
    // The P1 pages are closed.
    assert_eq!(
        b2.get(&e.server, "/idp/clinic/signup").await.status_code(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn totp_enrolment_challenge_replay_recovery_and_lockout() {
    let e = env_with(otp_on).await;
    let mut b = Browser::default();
    let r = account_login(&e, &mut b, "alice", "alice-password-1").await;
    assert_eq!(location(&r), "/idp/clinic/account", "{}", r.text());
    let acc = b.get(&e.server, "/idp/clinic/account").await.text();
    assert!(acc.contains("id=\"idp-acc-mfa-setup\""), "{acc}");
    let (seed, codes, step) = enrol_in_account(&e, &mut b).await;
    assert_eq!(codes.len(), 10);
    let acc = b.get(&e.server, "/idp/clinic/account").await.text();
    assert!(acc.contains("10 unused recovery codes"), "{acc}");

    // Next sign-in (another browser): password, then the second factor.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "alice", "alice-password-1").await;
    let mfa_path = location(&r);
    assert!(
        mfa_path.starts_with("/idp/clinic/mfa?ix=hmix_"),
        "{mfa_path}"
    );
    // The code used at enrolment is spent (replay inside the window): the
    // same step's code, even if the clock has moved to the next step since.
    let r = mfa_submit(&e, &mut b2, &mfa_path, &totp_at(&seed, step)).await;
    assert_eq!(r.status_code(), StatusCode::UNAUTHORIZED);
    assert!(r.text().contains("That code is not valid"));
    // The next time step (skew 1) is fresh.
    let r = mfa_submit(&e, &mut b2, &mfa_path, &totp_at(&seed, step + 1)).await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let id = claims(t["id_token"].as_str().unwrap());
    assert_eq!(id["acr"], "2");
    assert_eq!(id["amr"], json!(["pwd", "otp", "mfa"]));
    let at = claims(t["access_token"].as_str().unwrap());
    assert_eq!(at["amr"], json!(["pwd", "otp", "mfa"]));
    // Refresh keeps acr/amr/sid.
    let rr = e
        .server
        .post("/idp/clinic/token")
        .text(format!(
            "grant_type=refresh_token&client_id=rp&refresh_token={}",
            t["refresh_token"].as_str().unwrap()
        ))
        .content_type("application/x-www-form-urlencoded")
        .await;
    assert_eq!(rr.status_code(), StatusCode::OK, "{}", rr.text());
    let rid = claims(rr.json::<Value>()["id_token"].as_str().unwrap());
    assert_eq!(rid["acr"], "2");
    assert_eq!(rid["sid"], id["sid"]);

    // A recovery code works once.
    let mut b3 = Browser::default();
    let lp = start(&e, &mut b3, "rp", &[]).await;
    let r = login(&e, &mut b3, &lp, "alice", "alice-password-1").await;
    let mfa_path = location(&r);
    let r = mfa_submit(&e, &mut b3, &mfa_path, &codes[0].to_lowercase()).await;
    code_of(&r);
    let mut b4 = Browser::default();
    let lp = start(&e, &mut b4, "rp", &[]).await;
    let r = login(&e, &mut b4, &lp, "alice", "alice-password-1").await;
    let mfa_path = location(&r);
    let r = mfa_submit(&e, &mut b4, &mfa_path, &codes[0]).await;
    assert_eq!(
        r.status_code(),
        StatusCode::UNAUTHORIZED,
        "recovery code reused"
    );
    // Wrong codes count toward the lockout (threshold 3: one failure above).
    mfa_submit(&e, &mut b4, &mfa_path, "000000").await;
    let r = mfa_submit(&e, &mut b4, &mfa_path, "111111").await;
    assert!(
        r.text().contains("Too many failed attempts"),
        "{}",
        r.text()
    );
    let r = mfa_submit(&e, &mut b4, &mfa_path, &totp(&seed, 1)).await;
    assert!(
        r.text().contains("Too many failed attempts"),
        "locked even with a valid code"
    );

    let ev = e.events.take();
    let has = |a: &str| {
        ev.iter()
            .any(|x| matches!(x, IdpEvent::Account { action, .. } if action == a))
    };
    for a in [
        "mfa-enrolled",
        "mfa-verified",
        "mfa-failed",
        "recovery-code-used",
    ] {
        assert!(has(a), "{a} event");
    }
    assert!(ev.iter().any(|x| matches!(x, IdpEvent::LockedOut { .. })));

    // The admin resets the factors: the next sign-in is password-only again.
    let admin = IdpAdmin::new(e.rt.clone());
    assert!(admin.reset_mfa(&e.realm_id, "u-alice", None).await.unwrap() >= 9);
    assert!(
        admin
            .list_credentials(&e.realm_id, "u-alice")
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn required_mfa_enrols_during_sign_in() {
    let e = env_with(|s| {
        otp_on(s);
        s.security.mfa = MfaPolicy::Required;
    })
    .await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "bob", "bob-password-123").await;
    let setup = location(&r);
    assert!(setup.starts_with("/idp/clinic/mfa/setup?ix="), "{setup}");
    let page = b.get(&e.server, &setup).await;
    let html = page.text();
    let seed = seed_of(&html);
    let r = b
        .post(
            &e.server,
            "/idp/clinic/mfa/setup",
            &[
                ("ix", &field(&html, "ix")),
                ("csrf", &field(&html, "csrf")),
                ("code", "123"),
            ],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::BAD_REQUEST, "bad code refused");
    let page = b.get(&e.server, &setup).await;
    let html = page.text();
    let seed2 = seed_of(&html);
    assert_ne!(seed, seed2, "a reload starts a fresh pending secret");
    let r = b
        .post(
            &e.server,
            "/idp/clinic/mfa/setup",
            &[
                ("ix", &field(&html, "ix")),
                ("csrf", &field(&html, "csrf")),
                ("code", &totp(&seed2, 0)),
            ],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let html = r.text();
    assert_eq!(recovery_codes(&html).len(), 10);
    let next = field_href(&html, "idp-codes-continue");
    let r = b.get(&e.server, &next).await;
    let t = token(&e, "rp", &code_of(&r)).await;
    assert_eq!(claims(t["id_token"].as_str().unwrap())["acr"], "2");
    // A realm with required MFA cannot be saved without a method.
    let mut spec = RealmSpec::new(RealmName::parse("x").unwrap(), "X");
    spec.security.mfa = MfaPolicy::Required;
    assert!(spec.validate().is_err());
}

fn field_href(html: &str, id: &str) -> String {
    let i = html.find(&format!("id=\"{id}\"")).expect(id);
    let before = &html[..i];
    let h = before.rfind("href=\"").unwrap() + 6;
    before[h..h + before[h..].find('"').unwrap()].replace("&amp;", "&")
}

#[tokio::test]
async fn acr_values_and_client_policy_step_up_an_existing_session() {
    let e = env_with(otp_on).await;
    let mut b = Browser::default();
    // Enrol first in the account console (session acr 1 from that sign-in).
    account_login(&e, &mut b, "alice", "alice-password-1").await;
    // Session from before enrolment: acr 1.
    let (seed, _, step) = enrol_in_account(&e, &mut b).await;
    // prompt=none + a client that requires MFA: interaction_required.
    let r = b
        .get(
            &e.server,
            &authorize_url("strict", "openid profile", &[("prompt", "none")]),
        )
        .await;
    let lp = local(&location(&r));
    let r = b.get(&e.server, &lp).await;
    let cb = location(&r);
    assert_eq!(query_of(&cb)["error"], "interaction_required", "{cb}");
    // acr_values=2 on the SSO session: step-up to /mfa (no password again).
    let lp = start(&e, &mut b, "rp", &[("acr_values", "2")]).await;
    let r = b.get(&e.server, &lp).await;
    let mfa_path = location(&r);
    assert!(
        mfa_path.starts_with("/idp/clinic/mfa?ix="),
        "{mfa_path}: {}",
        r.text()
    );
    // The step after the enrolment's: fresh, and inside the server's skew.
    let r = mfa_submit(&e, &mut b, &mfa_path, &totp_at(&seed, step + 1)).await;
    let t = token(&e, "rp", &code_of(&r)).await;
    assert_eq!(claims(t["id_token"].as_str().unwrap())["acr"], "2");
    // The session is now strong: the strict client signs in silently.
    let r = b
        .get(
            &e.server,
            &authorize_url("strict", "openid profile", &[("prompt", "none")]),
        )
        .await;
    let r = b.get(&e.server, &local(&location(&r))).await;
    let t = token(&e, "strict", &code_of(&r)).await;
    assert_eq!(claims(t["id_token"].as_str().unwrap())["acr"], "2");
}

#[tokio::test]
async fn roles_groups_and_attributes_in_tokens_and_userinfo() {
    let e = env_with(|s| {
        s.roles = serde_json::from_value(json!([
            {"name": "admin", "composites": ["auditor", "rp:viewer"]},
            {"name": "auditor"},
            {"name": "nurse"}
        ]))
        .unwrap();
        s.groups = serde_json::from_value(json!([
            {"name": "staff", "realmRoles": ["nurse"]},
            {"name": "ward-a", "parent": "staff"}
        ]))
        .unwrap();
        s.claim_mappers = helios_idp::authz::keycloak_mappers();
        s.claim_mappers.push(
            serde_json::from_value(json!({"name": "dept", "claim": "department",
                "kind": "user-attribute", "attribute": "dept", "idToken": false}))
            .unwrap(),
        );
    })
    .await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "alice", "alice-password-1").await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let at = claims(t["access_token"].as_str().unwrap());
    assert_eq!(
        at["realm_access"]["roles"],
        json!(["admin", "auditor", "nurse"])
    );
    assert_eq!(
        at["resource_access"]["rp"]["roles"],
        json!(["editor", "viewer"])
    );
    assert_eq!(at["groups"], json!(["staff", "ward-a"]));
    assert_eq!(at["department"], "icu");
    let id = claims(t["id_token"].as_str().unwrap());
    assert_eq!(
        id["realm_access"]["roles"],
        json!(["admin", "auditor", "nurse"])
    );
    assert!(id.get("department").is_none(), "idToken: false");
    let ui = e
        .server
        .get("/idp/clinic/userinfo")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", t["access_token"].as_str().unwrap()))
                .unwrap(),
        )
        .await;
    let ui: Value = ui.json();
    assert_eq!(ui["groups"], json!(["staff", "ward-a"]));
    assert_eq!(ui["department"], "icu");
    // A user with no roles gets empty role arrays only where defined.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "bob", "bob-password-123").await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let at = claims(t["access_token"].as_str().unwrap());
    assert_eq!(at["realm_access"]["roles"], json!([]));
    assert!(at.get("resource_access").is_none());
}

async fn reset_post(
    e: &Env,
    b: &mut Browser,
    token: &str,
    ix: &str,
    csrf: &str,
    pw: &str,
) -> TestResponse {
    b.post(
        &e.server,
        "/idp/clinic/reset",
        &[
            ("token", token),
            ("ix", ix),
            ("csrf", csrf),
            ("new_password", pw),
            ("confirm", pw),
        ],
    )
    .await
}

fn link_in(mail: &helios_idp::mail::Email, page: &str) -> String {
    let i = mail
        .text
        .find(&format!("/idp/clinic/{page}?"))
        .expect("link in the mail");
    let end = mail.text[i..].find('\n').unwrap();
    mail.text[i..i + end].to_string()
}

#[tokio::test]
async fn password_reset_by_mail_is_single_use_and_does_not_enumerate() {
    let e = env_with(|s| s.account.reset_password = true).await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let html = b.get(&e.server, &lp).await.text();
    assert!(html.contains("idp-forgot-link"));
    let ix = field(&html, "ix");
    let page = b
        .get(&e.server, &format!("/idp/clinic/forgot?ix={ix}"))
        .await;
    let html = page.text();
    let csrf = field(&html, "csrf");
    let unknown = b
        .post(
            &e.server,
            "/idp/clinic/forgot",
            &[("ix", &ix), ("csrf", &csrf), ("who", "nobody@clinic.test")],
        )
        .await
        .text();
    let known = b
        .post(
            &e.server,
            "/idp/clinic/forgot",
            &[("ix", &ix), ("csrf", &csrf), ("who", "alice@clinic.test")],
        )
        .await
        .text();
    let msg = |h: &str| {
        h[h.find("id=\"idp-message\"").unwrap()..]
            .split("</p>")
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        msg(&unknown),
        msg(&known),
        "same answer for unknown accounts"
    );
    // A second request within a minute sends nothing.
    b.post(
        &e.server,
        "/idp/clinic/forgot",
        &[("ix", &ix), ("csrf", &csrf), ("who", "alice")],
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let mails = e.mailer.take();
    assert_eq!(mails.len(), 1, "{mails:?}");
    assert_eq!(mails[0].to, "alice@clinic.test");
    assert!(mails[0].subject.contains("Riverside Clinic"));
    let link = link_in(&mails[0], "reset");
    // Following the link changes nothing by itself.
    let mut other = Browser::default();
    let page = other.get(&e.server, &link).await;
    assert_eq!(page.status_code(), StatusCode::OK);
    let html = page.text();
    let token_v = field(&html, "token");
    let (csrf2, ix2) = (field(&html, "csrf"), field(&html, "ix"));
    // A password that breaks the rules keeps the link usable.
    let r = reset_post(&e, &mut other, &token_v, &ix2, &csrf2, "short").await;
    assert_eq!(r.status_code(), StatusCode::BAD_REQUEST);
    let r = reset_post(
        &e,
        &mut other,
        &token_v,
        &ix2,
        &csrf2,
        "alice-new-password-9",
    )
    .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    assert!(r.text().contains("Your password was changed"));
    let again = reset_post(
        &e,
        &mut other,
        &token_v,
        &ix2,
        &csrf2,
        "alice-other-password-9",
    )
    .await;
    assert_eq!(again.status_code(), StatusCode::BAD_REQUEST, "single use");
    assert!(again.text().contains("expired or was already used"));
    // Old password refused, new one works.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "alice", "alice-password-1").await;
    assert_eq!(r.status_code(), StatusCode::UNAUTHORIZED);
    let r = login(&e, &mut b2, &lp, "alice", "alice-new-password-9").await;
    code_of(&r);
    assert!(e.events.take().iter().any(|x| matches!(x,
        IdpEvent::Account { action, .. } if action == "password-reset")));
}

#[tokio::test]
async fn unverified_email_blocks_sign_in_until_the_link_is_confirmed() {
    let e = env_with(|s| s.account.verify_email = true).await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "bob", "bob-password-123").await;
    assert_eq!(r.status_code(), StatusCode::OK);
    assert!(r.text().contains("b***@clinic.test"), "{}", r.text());
    assert!(
        !b.jar.keys().any(|k| k.starts_with("hmidp-clinic")),
        "no session"
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let mails = e.mailer.take();
    assert_eq!(mails.len(), 1);
    let link = link_in(&mails[0], "verify-email");
    let page = b.get(&e.server, &link).await;
    let html = page.text();
    let r = b
        .post(
            &e.server,
            "/idp/clinic/verify-email",
            &[
                ("token", &field(&html, "token")),
                ("ix", &field(&html, "ix")),
                ("csrf", &field(&html, "csrf")),
            ],
        )
        .await;
    assert!(r.text().contains("is verified"), "{}", r.text());
    let u =
        e.rt.store()
            .get_user(&e.realm_id, "u-bob")
            .await
            .unwrap()
            .unwrap();
    assert!(u.email_verified);
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "bob", "bob-password-123").await;
    code_of(&r);
}

#[tokio::test]
async fn self_registration_creates_a_user_with_default_roles() {
    let e = env_with(|s| {
        s.account.registration = true;
        s.roles = serde_json::from_value(json!([{"name": "member"}])).unwrap();
        s.account.default_roles = vec!["member".into()];
    })
    .await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let html = b.get(&e.server, &lp).await.text();
    let ix = field(&html, "ix");
    let page = b
        .get(&e.server, &format!("/idp/clinic/signup?ix={ix}"))
        .await;
    let html = page.text();
    let form = |user: &'static str, email: &'static str| {
        let csrf = field(&html, "csrf");
        let ix = field(&html, "ix");
        (csrf, ix, user, email)
    };
    let (csrf, ix2, _, _) = form("x", "y");
    let taken = b
        .post(
            &e.server,
            "/idp/clinic/signup",
            &[
                ("ix", &ix2),
                ("csrf", &csrf),
                ("username", "carol"),
                ("email", "alice@clinic.test"),
                ("password", "carol-password-1"),
                ("confirm", "carol-password-1"),
            ],
        )
        .await;
    assert_eq!(taken.status_code(), StatusCode::BAD_REQUEST);
    let r = b
        .post(
            &e.server,
            "/idp/clinic/signup",
            &[
                ("ix", &ix2),
                ("csrf", &csrf),
                ("username", "carol"),
                ("email", "carol@clinic.test"),
                ("given_name", "Carol"),
                ("family_name", "Lee"),
                ("password", "carol-password-1"),
                ("confirm", "carol-password-1"),
            ],
        )
        .await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let id = claims(t["id_token"].as_str().unwrap());
    assert_eq!(id["given_name"], "Carol");
    assert_eq!(id["email_verified"], false);
    let u =
        e.rt.store()
            .find_user_by_username(&e.realm_id, "carol")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(u.authz.realm_roles, ["member"]);
}

#[tokio::test]
async fn logout_queues_back_channel_and_renders_front_channel() {
    let e = env_with(|_| {}).await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "alice", "alice-password-1").await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let id_token = t["id_token"].as_str().unwrap().to_string();
    let sid = claims(&id_token)["sid"].as_str().unwrap().to_string();
    let r = b
        .get(
            &e.server,
            &format!(
                "/idp/clinic/logout?id_token_hint={id_token}&post_logout_redirect_uri=https%3A%2F%2Frp.example%2Fbye&state=s9"
            ),
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let html = r.text();
    assert!(
        html.contains("https://rp.example/fcl?iss=http%3A%2F%2Flocalhost%2Fidp%2Fclinic&#38;sid="),
        "{html}"
    );
    assert!(html.contains("https://rp.example/bye?state=s9"));
    let csp = r.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .to_string();
    assert!(csp.contains("frame-src https://rp.example"), "{csp}");
    let q =
        e.rt.store()
            .due_logouts(chrono::Utc::now(), 10)
            .await
            .unwrap();
    assert_eq!(q.len(), 1);
    assert_eq!(q[0].client_id, "rp");
    assert_eq!(q[0].uri, "https://rp.example/bcl");
    assert_eq!(q[0].claims["sid"], sid);
    assert_eq!(q[0].claims["sub"], "u-alice");
    assert!(q[0].claims["events"][helios_idp::logout::BACKCHANNEL_EVENT].is_object());
}

#[tokio::test]
async fn back_channel_dispatcher_delivers_a_signed_logout_token() {
    use axum::routing::post;
    let e = env_with(|_| {}).await;
    // A relying party on loopback (allowed by the outbound policy here).
    let got: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let g2 = got.clone();
    let rp = axum::Router::new().route(
        "/bcl",
        post(move |body: String| {
            let g = g2.clone();
            async move {
                g.lock().unwrap().push(body);
                StatusCode::OK
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, rp).await.unwrap() });
    // Point the client at it.
    let admin = IdpAdmin::new(e.rt.clone());
    let mut c =
        e.rt.store()
            .get_client_record(&e.realm_id, "rp")
            .await
            .unwrap()
            .unwrap();
    c.spec.backchannel_logout_uri = Some(format!("http://127.0.0.1:{port}/bcl"));
    admin
        .update_client(&e.realm_id, c.spec.clone(), c.revision)
        .await
        .unwrap();
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "alice", "alice-password-1").await;
    code_of(&r);
    // The admin signs the user out everywhere.
    assert_eq!(admin.logout_user(&e.realm_id, "u-alice").await.unwrap(), 1);
    let d = helios_idp_pages::backchannel::LogoutDispatcher::new(
        e.rt.clone(),
        Arc::new(helios_endpoints::OutboundPolicy::parse("127.0.0.1")),
    );
    assert_eq!(d.run_once().await, 1);
    let bodies = got.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1);
    let tok = bodies[0].strip_prefix("logout_token=").expect("form body");
    let realm = e.rt.realm("clinic").unwrap();
    let v = realm
        .verify_own(tok, Some("logout+jwt"))
        .expect("signed by the realm");
    assert_eq!(v.claims["aud"], "rp");
    assert_eq!(v.claims["sub"], "u-alice");
    assert!(v.claims.get("nonce").is_none());
    assert!(v.claims["sid"].is_string());
    // Delivered: nothing more to send; a strict policy refuses loopback.
    assert_eq!(d.run_once().await, 0);
    let all = e.rt.store().list_logouts(&e.realm_id, 10).await.unwrap();
    assert_eq!(all[0].status, "delivered");
    // A refused target is retried, not lost.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "alice", "alice-password-1").await;
    code_of(&r);
    admin.logout_user(&e.realm_id, "u-alice").await.unwrap();
    let strict = helios_idp_pages::backchannel::LogoutDispatcher::new(
        e.rt.clone(),
        Arc::new(helios_endpoints::OutboundPolicy::strict()),
    );
    assert_eq!(strict.run_once().await, 0);
    let all = e.rt.store().list_logouts(&e.realm_id, 10).await.unwrap();
    let pending = all
        .iter()
        .find(|x| x.status == "pending")
        .expect("retried later");
    assert_eq!(pending.attempts, 1);
    assert!(pending.last_error.is_some());
}

#[tokio::test]
async fn account_console_password_sessions_and_profile() {
    let e = env_with(|s| s.account.edit_profile = true).await;
    let mut a = Browser::default();
    let mut other = Browser::default();
    account_login(&e, &mut other, "alice", "alice-password-1").await;
    account_login(&e, &mut a, "alice", "alice-password-1").await;
    let html = a.get(&e.server, "/idp/clinic/account").await.text();
    assert_eq!(html.matches("idp-acc-session\"").count(), 2, "{html}");
    let csrf = field(&html, "csrf");
    // Profile: new e-mail is unverified.
    let r = a
        .post(
            &e.server,
            "/idp/clinic/account/profile",
            &[
                ("csrf", &csrf),
                ("given_name", "Alice"),
                ("family_name", "Shaw"),
                ("email", "alice.shaw@clinic.test"),
            ],
        )
        .await;
    assert_eq!(location(&r), "/idp/clinic/account?done=profile");
    let u =
        e.rt.store()
            .get_user(&e.realm_id, "u-alice")
            .await
            .unwrap()
            .unwrap();
    assert_eq!(u.given_name.as_deref(), Some("Alice"));
    assert!(!u.email_verified);
    // Password change with a wrong current password: refused.
    let r = a
        .post(
            &e.server,
            "/idp/clinic/account/password",
            &[
                ("csrf", &csrf),
                ("current", "nope"),
                ("new_password", "alice-password-2"),
                ("confirm", "alice-password-2"),
            ],
        )
        .await;
    assert_eq!(location(&r), "/idp/clinic/account?error=bad-password");
    let r = a
        .post(
            &e.server,
            "/idp/clinic/account/password",
            &[
                ("csrf", &csrf),
                ("current", "alice-password-1"),
                ("new_password", "alice-password-2"),
                ("confirm", "alice-password-2"),
            ],
        )
        .await;
    assert_eq!(location(&r), "/idp/clinic/account?done=password");
    // The other session was signed out; this one stays.
    let o = other.get(&e.server, "/idp/clinic/account").await.text();
    assert!(
        o.contains("/idp/clinic/account/login"),
        "other browser signed out"
    );
    let html = a.get(&e.server, "/idp/clinic/account").await.text();
    assert_eq!(html.matches("idp-acc-session\"").count(), 1);
    // CSRF is required.
    let r = a
        .post(
            &e.server,
            "/idp/clinic/account/sessions",
            &[("csrf", "forged"), ("sid", "others")],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::FORBIDDEN);
    // Signing out this session from the list ends it.
    let sid = field(&html, "sid");
    let r = a
        .post(
            &e.server,
            "/idp/clinic/account/sessions",
            &[("csrf", &field(&html, "csrf")), ("sid", &sid)],
        )
        .await;
    assert_eq!(location(&r), "/idp/clinic/account");
    let html = a.get(&e.server, "/idp/clinic/account").await.text();
    assert!(html.contains("/idp/clinic/account/login"));
}

#[tokio::test]
async fn keycloak_hash_signs_in_and_is_rehashed() {
    use base64::Engine;
    let e = env_with(|_| {}).await;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut out = [0u8; 64];
    ring::pbkdf2::derive(
        ring::pbkdf2::PBKDF2_HMAC_SHA512,
        std::num::NonZeroU32::new(27_500).unwrap(),
        b"kc-salt-16-bytes",
        b"keycloak-pass-1",
        &mut out,
    );
    let phc = helios_idp::password::pbkdf2_phc(
        "pbkdf2-sha512",
        27_500,
        &b64.encode(b"kc-salt-16-bytes"),
        &b64.encode(out),
    )
    .unwrap();
    let admin = IdpAdmin::new(e.rt.clone());
    admin
        .import_password_hash(&e.realm_id, "u-bob", &phc, false)
        .await
        .unwrap();
    assert!(
        admin
            .import_password_hash(&e.realm_id, "u-bob", "$md5$x", false)
            .await
            .is_err()
    );
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "bob", "keycloak-pass-1").await;
    code_of(&r);
    let (h, _) =
        e.rt.store()
            .get_password_hash(&e.realm_id, "u-bob")
            .await
            .unwrap()
            .unwrap();
    assert!(h.starts_with("$argon2id$v=19$m=19456"), "rehashed: {h}");
    assert!(helios_idp::password::verify("keycloak-pass-1", &h));
    let ev = e.events.take();
    assert!(ev.iter().any(|x| matches!(x,
        IdpEvent::Account { action, .. } if action == "password-rehashed")));
    // Administrative changes are audit events too (console and API).
    assert!(ev.iter().any(|x| matches!(x,
        IdpEvent::Account { action, detail: Some(d), .. }
            if action == "admin-change" && d == "password-hash-imported: u-bob")));
}

#[tokio::test]
async fn login_with_email_when_enabled() {
    let e = env_with(|s| s.account.login_with_email = true).await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "ALICE@clinic.test", "alice-password-1").await;
    let t = token(&e, "rp", &code_of(&r)).await;
    assert_eq!(claims(t["id_token"].as_str().unwrap())["sub"], "u-alice");
    let e2 = env_with(|_| {}).await;
    let mut b = Browser::default();
    let lp = start(&e2, &mut b, "rp", &[]).await;
    let r = login(&e2, &mut b, &lp, "alice@clinic.test", "alice-password-1").await;
    assert_eq!(r.status_code(), StatusCode::UNAUTHORIZED, "off by default");
}

fn webauthn_options(html: &str) -> Value {
    let i = html
        .find("data-webauthn-options=\"")
        .expect("webauthn options")
        + 23;
    let raw = &html[i..i + html[i..].find('"').unwrap()];
    let json = raw
        .replace("&#34;", "\"")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#38;", "&")
        .replace("&amp;", "&");
    serde_json::from_str(&json).unwrap()
}

#[tokio::test]
async fn webauthn_security_key_enrolment_and_sign_in() {
    use helios_idp::webauthn::soft::SoftKey;
    let e = env_with(|s| s.security.webauthn.enabled = true).await;
    let mut b = Browser::default();
    account_login(&e, &mut b, "alice", "alice-password-1").await;
    let acc = b.get(&e.server, "/idp/clinic/account").await.text();
    assert!(acc.contains("id=\"idp-acc-webauthn-add\""), "{acc}");
    let page = b.get(&e.server, "/idp/clinic/account/webauthn").await;
    assert_eq!(page.status_code(), StatusCode::OK, "{}", page.text());
    let html = page.text();
    let opts = webauthn_options(&html);
    assert_eq!(opts["rp"]["id"], "localhost");
    assert_eq!(opts["pubKeyCredParams"][0]["alg"], -7);
    let mut key = SoftKey::new();
    let (cd, att) = key.register("localhost", ORIGIN, opts["challenge"].as_str().unwrap());
    // A forged challenge is refused.
    let (cd_bad, att_bad) = key.register("localhost", ORIGIN, "AAAA");
    let r = b
        .post(
            &e.server,
            "/idp/clinic/account/webauthn",
            &[
                ("csrf", &field(&html, "csrf")),
                ("client_data", &cd_bad),
                ("attestation", &att_bad),
                ("label", "x"),
            ],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::BAD_REQUEST);
    // The failed attempt re-rendered with a fresh challenge: register against it.
    let html = r.text();
    let opts = webauthn_options(&html);
    let (cd, att) = {
        let _ = (cd, att);
        key.register("localhost", ORIGIN, opts["challenge"].as_str().unwrap())
    };
    let r = b
        .post(
            &e.server,
            "/idp/clinic/account/webauthn",
            &[
                ("csrf", &field(&html, "csrf")),
                ("client_data", &cd),
                ("attestation", &att),
                ("label", "YubiKey 5"),
            ],
        )
        .await;
    assert_eq!(
        location(&r),
        "/idp/clinic/account?done=webauthn",
        "{}",
        r.text()
    );
    let acc = b.get(&e.server, "/idp/clinic/account").await.text();
    assert!(acc.contains("YubiKey 5"), "{acc}");

    // Sign-in: password, then the key.
    let mut b2 = Browser::default();
    let lp = start(&e, &mut b2, "rp", &[]).await;
    let r = login(&e, &mut b2, &lp, "alice", "alice-password-1").await;
    let mfa_path = location(&r);
    assert!(mfa_path.starts_with("/idp/clinic/mfa?ix="), "{mfa_path}");
    let page = b2.get(&e.server, &mfa_path).await;
    let html = page.text();
    assert!(html.contains("id=\"idp-wa-use\""));
    let opts = webauthn_options(&html);
    let ch = opts["challenge"].as_str().unwrap().to_string();
    let (id, cd, ad, _sig) = key.assert("localhost", ORIGIN, &ch);
    let form = |id: &str, cd: &str, ad: &str, sig: &str| {
        vec![
            ("ix".to_string(), field(&html, "ix")),
            ("csrf".to_string(), field(&html, "csrf")),
            ("credential_id".to_string(), id.to_string()),
            ("client_data".to_string(), cd.to_string()),
            ("authenticator_data".to_string(), ad.to_string()),
            ("signature".to_string(), sig.to_string()),
        ]
    };
    // A bad signature fails.
    let f = form(&id, &cd, &ad, "AAAA");
    let refs: Vec<(&str, &str)> = f.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let r = b2.post(&e.server, "/idp/clinic/mfa/webauthn", &refs).await;
    assert_eq!(r.status_code(), StatusCode::UNAUTHORIZED);
    let html2 = r.text();
    let ch2 = webauthn_options(&html2)["challenge"]
        .as_str()
        .unwrap()
        .to_string();
    let (id, cd, ad, sig) = key.assert("localhost", ORIGIN, &ch2);
    let f = form(&id, &cd, &ad, &sig);
    let refs: Vec<(&str, &str)> = f.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let r = b2.post(&e.server, "/idp/clinic/mfa/webauthn", &refs).await;
    let t = token(&e, "rp", &code_of(&r)).await;
    let id = claims(t["id_token"].as_str().unwrap());
    assert_eq!(id["acr"], "2");
    assert_eq!(id["amr"], json!(["pwd", "hwk", "mfa"]));
    let creds = IdpAdmin::new(e.rt.clone())
        .list_credentials(&e.realm_id, "u-alice")
        .await
        .unwrap();
    let k = creds.iter().find(|c| c.kind == "webauthn").unwrap();
    assert_eq!(k.meta["signCount"], 2, "counter stored");
    assert!(k.secret.is_empty(), "admin view has no key material");
}

#[tokio::test]
async fn required_mfa_with_only_webauthn_registers_a_key_during_sign_in() {
    use helios_idp::webauthn::soft::SoftKey;
    let e = env_with(|s| {
        s.security.webauthn.enabled = true;
        s.security.mfa = MfaPolicy::Required;
    })
    .await;
    let mut b = Browser::default();
    let lp = start(&e, &mut b, "rp", &[]).await;
    let r = login(&e, &mut b, &lp, "bob", "bob-password-123").await;
    let setup = location(&r);
    assert!(setup.starts_with("/idp/clinic/mfa/setup?ix="), "{setup}");
    let html = b.get(&e.server, &setup).await.text();
    let opts = webauthn_options(&html);
    let key = SoftKey::new();
    let (cd, att) = key.register("localhost", ORIGIN, opts["challenge"].as_str().unwrap());
    let r = b
        .post(
            &e.server,
            "/idp/clinic/mfa/webauthn-setup",
            &[
                ("ix", &field(&html, "ix")),
                ("csrf", &field(&html, "csrf")),
                ("client_data", &cd),
                ("attestation", &att),
                ("label", "phone"),
            ],
        )
        .await;
    assert_eq!(r.status_code(), StatusCode::OK, "{}", r.text());
    let html = r.text();
    assert_eq!(recovery_codes(&html).len(), 10);
    let r = b
        .get(&e.server, &field_href(&html, "idp-codes-continue"))
        .await;
    let t = token(&e, "rp", &code_of(&r)).await;
    assert_eq!(
        claims(t["id_token"].as_str().unwrap())["amr"],
        json!(["pwd", "hwk", "mfa"])
    );
}
