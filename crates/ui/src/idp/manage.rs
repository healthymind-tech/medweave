//! Management pages of a realm: list, overview, clients, users, keys
//! (rotation, emergency rotation), sessions & grants (revoke), settings
//! (capabilities, lifetimes, security, endpoint binding, enable/disable,
//! delete) and the diagnostic ("Test").

use std::collections::HashMap;

use askama::Template;
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use helios_endpoints::ConsolePrincipal;
use helios_idp::client::{ClientAuth, ClientSpec};
use helios_idp::keys::KeyStatus;
use helios_idp::metadata::RealmUrls;
use helios_idp::realm::UserSource;
use helios_idp::store::{GrantFilter, RealmRecord};
use helios_idp::user::RealmUser;
use helios_idp_admin::binding::BindMode;
use helios_idp_admin::diagnostic::AppProbe;
use helios_idp_admin::service::{
    DIAGNOSTIC_PREFIX, DiagnoseOptions, IdpConsole, RealmSummary, WizardState,
};
use serde::Deserialize;

use super::verify::{self, VerifyView};
use super::wizard::{self, NumField, Opt, ToggleGroup};
use super::{Errors, actor, console, flash_key, labels, see_other, values};
use crate::i18n::{I18n, RequestLocale};
use crate::manager::forms::Form;
use crate::{RequestTenant, RequestVersion, WebState, current_status, render};

#[derive(Deserialize, Default)]
pub(crate) struct Done {
    done: Option<String>,
}

/// Header + tabs shared by every realm page.
pub(crate) struct RealmHead {
    pub name: String,
    pub display_name: String,
    pub issuer: String,
    pub enabled: bool,
    pub draft_step: Option<u8>,
    /// Active tab id.
    pub tab: &'static str,
}

pub(crate) const TABS: [(&str, &str, &str); 9] = [
    ("overview", "idpc-tab-overview", ""),
    ("clients", "idpc-tab-clients", "/clients"),
    ("apis", "idpc-tab-apis", "/apis"),
    ("users", "idpc-tab-users", "/users"),
    ("roles", "idpc-tab-roles", "/roles"),
    ("keys", "idpc-tab-keys", "/keys"),
    ("sessions", "idpc-tab-sessions", "/sessions"),
    ("settings", "idpc-tab-settings", "/settings"),
    ("test", "idpc-tab-test", "/test"),
];

impl RealmHead {
    /// `/ui/idp/{realm}{suffix}`.
    pub fn href(&self, suffix: impl AsRef<str>) -> String {
        format!("/ui/idp/{}{}", self.name, suffix.as_ref())
    }

    /// Breadcrumbs of a detail page under one of the realm's lists
    /// (Authorization servers / realm / list): the entity is the h1.
    pub fn crumbs(
        &self,
        i18n: &I18n,
        list_key: &str,
        list_suffix: &str,
    ) -> Vec<helios_ui_chrome::ds::Crumb> {
        use helios_ui_chrome::ds::Crumb;
        vec![
            Crumb::link("/ui/idp", i18n.t("idpc-title")),
            Crumb::link(self.href(""), self.display_name.clone()),
            Crumb::link(self.href(list_suffix), i18n.t(list_key)),
        ]
    }

    /// The realm's tab strip (`ds::route_tabs`).
    pub fn tabs(&self, i18n: &I18n) -> Vec<helios_ui_chrome::ds::Tab> {
        TABS.iter()
            .map(|(id, key, suffix)| helios_ui_chrome::ds::Tab {
                href: self.href(*suffix),
                label: i18n.t(key),
                current: self.tab == *id,
                count: None,
            })
            .collect()
    }
}

pub(crate) fn head(c: &IdpConsole, rec: &RealmRecord, tab: &'static str) -> RealmHead {
    RealmHead {
        name: rec.spec.name.as_str().to_string(),
        display_name: rec.spec.display_name.clone(),
        issuer: c.issuer(&rec.spec),
        enabled: rec.spec.enabled,
        draft_step: WizardState::of(&rec.spec).map(|w| w.step),
        tab,
    }
}

macro_rules! ctx {
    ($c:ident, $realm:expr) => {{
        let $c = match console() {
            Ok(c) => c,
            Err(r) => return r,
        };
        match $c.realm(&$realm).await {
            Ok(rec) => ($c, rec),
            Err(e) => return (super::op_status(&e), e.message).into_response(),
        }
    }};
}

// ---------------------------------------------------------------- list

#[derive(Template)]
#[template(path = "pages/idp/list.html")]
pub(crate) struct ListPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub rows: Vec<RealmSummary>,
    pub keys_available: bool,
    pub flash: Option<String>,
    pub error: Option<String>,
}

impl ListPage {
    /// The realm's overview, or the wizard step a draft stopped at.
    pub fn href(&self, r: &RealmSummary) -> String {
        match &r.draft {
            Some(d) => format!("/ui/idp/new/{}/{}", r.name, d.step),
            None => format!("/ui/idp/{}", r.name),
        }
    }

    pub fn settings_href(&self, r: &RealmSummary) -> String {
        format!("/ui/idp/{}/settings", r.name)
    }

    pub fn status_look(&self, r: &RealmSummary) -> (&'static str, &'static str, String) {
        if let Some(d) = &r.draft {
            return (
                "accent",
                "pencil",
                self.i18n.t_arg("idpc-status-draft", "step", d.step as i64),
            );
        }
        if !r.enabled {
            return ("muted", "power", self.i18n.t("idpc-status-disabled"));
        }
        match r.last_status {
            Some(s) => {
                let (tone, icon, key) = verify::look(s);
                (tone, icon, self.i18n.t(&format!("{key}-short")))
            }
            None => ("info", "info", self.i18n.t("idpc-status-not-tested")),
        }
    }
}

pub(crate) async fn list_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Query(q): Query<Done>,
) -> Response {
    let c = match console() {
        Ok(c) => c,
        Err(r) => return r,
    };
    let (rows, error) = match c.summaries().await {
        Ok(r) => (r, None),
        Err(e) => (vec![], Some(e.message)),
    };
    render(ListPage {
        status: current_status(&st, rv.0, &rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        rows,
        keys_available: c.keys_available(),
        flash: flash_key(q.done.as_deref()),
        error,
    })
}

// ---------------------------------------------------------------- overview

pub(crate) struct LinkRow {
    pub label_key: &'static str,
    pub url: String,
}

#[derive(Template)]
#[template(path = "pages/idp/overview.html")]
pub(crate) struct OverviewPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub links: Vec<LinkRow>,
    pub endpoints: Vec<(String, String)>,
    pub clients: usize,
    pub users: usize,
    pub active_keys: usize,
    pub sessions: usize,
    pub capabilities: Vec<String>,
    pub verify: Option<VerifyView>,
    pub flash: Option<String>,
}

pub(crate) async fn overview_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    if let Some(w) = WizardState::of(&rec.spec) {
        return see_other(&format!("/ui/idp/new/{realm}/{}", w.step.max(2)));
    }
    let i18n = I18n::new(locale);
    let issuer = c.issuer(&rec.spec);
    let urls = RealmUrls::new(&issuer);
    let origin = reqwest::Url::parse(&issuer)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default();
    let views = c.endpoint_views().await;
    let endpoints = rec
        .spec
        .endpoints
        .iter()
        .map(|e| {
            (
                e.clone(),
                views
                    .iter()
                    .find(|v| &v.name == e)
                    .map(|v| v.base_url.clone())
                    .unwrap_or_default(),
            )
        })
        .collect();
    let keys = c.admin.list_keys(&rec.id).await.unwrap_or_default();
    let clients = c
        .admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| !r.spec.client_id.starts_with(DIAGNOSTIC_PREFIX))
        .count();
    let users = c
        .admin
        .list_users(&rec.id)
        .await
        .unwrap_or_default()
        .iter()
        .filter(|u| !u.username.starts_with(DIAGNOSTIC_PREFIX))
        .count();
    let now = Utc::now();
    let sessions = c
        .admin
        .list_sessions(&rec.id, None)
        .await
        .unwrap_or_default()
        .iter()
        .filter(|s| s.alive(rec.spec.lifetimes.sso_session_idle, now))
        .count();
    let verify = c
        .last_report(&realm)
        .map(|r| verify::view(&i18n, &r, false));
    render(OverviewPage {
        status: current_status(&st, rv.0, &rt),
        i18n,
        active_page: "idp-realms",
        head: head(&c, &rec, "overview"),
        links: vec![
            LinkRow {
                label_key: "idpc-link-issuer",
                url: issuer.clone(),
            },
            LinkRow {
                label_key: "idpc-link-oidc",
                url: format!("{issuer}/.well-known/openid-configuration"),
            },
            LinkRow {
                label_key: "idpc-link-rfc8414",
                url: format!(
                    "{origin}/.well-known/oauth-authorization-server{}",
                    reqwest::Url::parse(&issuer)
                        .map(|u| u.path().to_string())
                        .unwrap_or_default()
                ),
            },
            LinkRow {
                label_key: "idpc-link-jwks",
                url: urls.jwks.clone(),
            },
            LinkRow {
                label_key: "idpc-link-authorize",
                url: urls.authorization.clone(),
            },
            LinkRow {
                label_key: "idpc-link-token",
                url: urls.token.clone(),
            },
        ],
        endpoints,
        clients,
        users,
        active_keys: keys
            .iter()
            .filter(|k| k.status == KeyStatus::Active)
            .count(),
        sessions,
        capabilities: helios_idp::metadata::smart_capabilities(&rec.spec)
            .into_iter()
            .map(String::from)
            .collect(),
        verify,
        flash: flash_key(q.done.as_deref()),
    })
}

// ---------------------------------------------------------------- clients

#[derive(Template)]
#[template(path = "pages/idp/clients.html")]
pub(crate) struct ClientsPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub rows: Vec<wizard::ClientRow>,
    pub client_kinds: Vec<Opt>,
    pub sb: super::scopes::ScopeBuilder,
    pub errors: Errors,
    pub form: HashMap<String, String>,
    pub new_secret: Option<(String, String)>,
    pub flash: Option<String>,
    /// The add form is open (after an error).
    pub open_form: bool,
}

impl ClientsPage {
    pub fn client_href(&self, c: &wizard::ClientRow) -> String {
        self.head.href(format!("/clients/{}", c.client_id))
    }
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

async fn client_rows(c: &IdpConsole, realm_id: &str) -> Vec<wizard::ClientRow> {
    c.admin
        .list_clients(realm_id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.spec)
        .filter(|s| !s.client_id.starts_with(DIAGNOSTIC_PREFIX))
        .map(|s| wizard::ClientRow {
            kind_key: labels::client_kind(&s),
            redirects: s.redirect_uris.join("\n"),
            disabled: s.disabled,
            client_id: s.client_id,
            name: s.name,
        })
        .collect()
}

pub(crate) async fn clients_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let i18n = I18n::new(locale);
    let sb = super::scopes::builder(
        &c,
        &rec,
        &i18n,
        &super::scopes::default_scopes(&rec.spec.features),
        false,
        "",
        &super::scopes::shape_for("public", &["standalone".into()], false),
        String::new(),
    )
    .await;
    render(ClientsPage {
        status: current_status(&st, rv.0, &rt),
        i18n,
        active_page: "idp-realms",
        head: head(&c, &rec, "clients"),
        rows: client_rows(&c, &rec.id).await,
        client_kinds: kinds("public"),
        sb,
        errors: Errors::default(),
        form: HashMap::new(),
        new_secret: None,
        flash: flash_key(q.done.as_deref()),
        open_form: false,
    })
}

fn kinds(sel: &str) -> Vec<Opt> {
    ["public", "secret", "key", "backend"]
        .iter()
        .map(|k| Opt {
            value: k.to_string(),
            label_key: format!("idpc-client-kind-{k}"),
            hint_key: format!("idpc-client-kind-{k}-hint"),
            checked: *k == sel,
        })
        .collect()
}

pub(crate) async fn client_create(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let mut errs = Errors::default();
    let mut secret = None;
    if let Some(spec) = wizard::client_from_form(&body, &f, &mut errs) {
        match c.admin.create_client(&rec.id, spec).await {
            Ok(created) => {
                secret = created
                    .client_secret
                    .map(|s| (created.record.spec.client_id.clone(), s));
                if secret.is_none() {
                    return see_other(&format!("/ui/idp/{realm}/clients?done=client-created"));
                }
            }
            Err(e) => {
                let mut e = helios_idp_admin::service::OpError::from(e);
                e.field = e.field.map(|x| wizard::client_field(&x));
                errs.fields.extend(Errors::from_op(&e).fields);
                if errs.fields.is_empty() {
                    errs.form = Some(e.message);
                }
            }
        }
    }
    let failed = !errs.is_empty();
    let mut form = HashMap::new();
    if failed {
        for (k, v) in form_urlencoded::parse(&body) {
            form.insert(k.into_owned(), v.into_owned());
        }
    }
    let i18n = I18n::new(locale);
    let (scopes, accept_v1, kind, launch) = if failed {
        (
            super::scopes::scopes_from_form(&body),
            f.checked("accept_v1"),
            f.get("client_kind").to_string(),
            values(&body, "launch"),
        )
    } else {
        (
            super::scopes::default_scopes(&rec.spec.features),
            false,
            "public".to_string(),
            vec!["standalone".to_string()],
        )
    };
    let sb = super::scopes::builder(
        &c,
        &rec,
        &i18n,
        &scopes,
        accept_v1,
        "",
        &super::scopes::shape_for(&kind, &launch, accept_v1),
        errs.get("scopes_text"),
    )
    .await;
    let mut r = render(ClientsPage {
        status: current_status(&st, rv.0, &rt),
        i18n,
        active_page: "idp-realms",
        head: head(&c, &rec, "clients"),
        rows: client_rows(&c, &rec.id).await,
        client_kinds: kinds(if failed {
            f.get("client_kind")
        } else {
            "public"
        }),
        sb,
        errors: errs,
        form,
        new_secret: secret,
        flash: None,
        open_form: failed,
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

#[derive(Template)]
#[template(path = "pages/idp/client.html")]
pub(crate) struct ClientPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub client_id: String,
    pub kind_key: &'static str,
    pub confidential_secret: bool,
    pub uses_key: bool,
    pub form: HashMap<String, String>,
    pub launch_ehr: bool,
    pub launch_standalone: bool,
    pub sb: super::scopes::ScopeBuilder,
    pub chips: Vec<super::scopes::ChipGroup>,
    pub revision: i64,
    pub errors: Errors,
    pub new_secret: Option<String>,
    pub flash: Option<String>,
    /// Confidential (secret or key): may be marked `pkce: if-present`.
    pub confidential: bool,
    /// The realm's registered resources, with this client's choices.
    pub resources: Vec<ResourceChoice>,
    /// Roles, logout URIs, required second factor (P1).
    pub p1: super::p1::ClientExtras,
}

/// A registered resource as a client form choice.
pub(crate) struct ResourceChoice {
    pub identifier: String,
    pub name: String,
    pub scopes: String,
    pub allowed: bool,
    pub included: bool,
}

impl ClientPage {
    /// `/clients/{id}` (append to `head.href`).
    pub fn client_path(&self) -> String {
        format!("/clients/{}", self.client_id)
    }
    /// The compatibility fold opens when it holds a value or an error.
    pub fn compat_open(&self) -> bool {
        ["redirectUriPatterns", "postLogoutRedirectUriPatterns"]
            .iter()
            .any(|k| !self.v(k).trim().is_empty() || !self.err(k).is_empty())
    }
    /// The h1: the app's name, or its client id when it has none.
    pub fn title(&self) -> String {
        let n = self.v("name").trim();
        if n.is_empty() {
            self.client_id.clone()
        } else {
            n.to_string()
        }
    }
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

fn client_form(spec: &ClientSpec) -> HashMap<String, String> {
    let mut m = HashMap::new();
    m.insert("name".into(), spec.name.clone());
    m.insert("redirectUris".into(), spec.redirect_uris.join("\n"));
    if let ClientAuth::PrivateKeyJwt { jwks_uri, jwks, .. } = &spec.auth {
        m.insert("jwks_uri".into(), jwks_uri.clone().unwrap_or_default());
        m.insert(
            "jwks".into(),
            jwks.as_ref()
                .map(|j| serde_json::to_string_pretty(j).unwrap_or_default())
                .unwrap_or_default(),
        );
    }
    if spec.disabled {
        m.insert("disabled".into(), "on".into());
    }
    if spec.trusted {
        m.insert("trusted".into(), "on".into());
    }
    m.insert("defaultScopes".into(), spec.scopes.defaults.join(" "));
    m.insert(
        "redirectUriPatterns".into(),
        spec.redirect_uri_patterns.join("\n"),
    );
    m.insert(
        "postLogoutRedirectUris".into(),
        spec.post_logout_redirect_uris.join("\n"),
    );
    m.insert(
        "postLogoutRedirectUriPatterns".into(),
        spec.post_logout_redirect_uri_patterns.join("\n"),
    );
    if spec.pkce == helios_idp::client::PkcePolicy::IfPresent {
        m.insert("pkce_optional".into(), "on".into());
    }
    m
}

/// The client form's resource checkboxes: from the posted form after a
/// failed save, else from the stored client.
fn resource_choices(
    rec: &RealmRecord,
    spec: &ClientSpec,
    posted: Option<&[u8]>,
) -> Vec<ResourceChoice> {
    let (allowed, included) = match posted {
        Some(b) if Form::parse(b).get("generic_form") == "1" => {
            (values(b, "resource"), values(b, "included_audience"))
        }
        _ => (spec.resources.clone(), spec.included_audiences.clone()),
    };
    let has =
        |list: &[String], id: &str| list.iter().any(|x| helios_idp::realm::same_audience(x, id));
    rec.spec
        .resources
        .iter()
        .map(|r| ResourceChoice {
            identifier: r.identifier.clone(),
            name: r.name.clone(),
            scopes: r.scopes.join(" "),
            allowed: has(&allowed, &r.identifier),
            included: has(&included, &r.identifier),
        })
        .collect()
}

/// Client error fields of the service mapped onto the form's inputs.
fn client_error_field(f: &str) -> String {
    match f {
        "scopes" => "scopes_text".into(),
        "scopes.defaults" => "defaultScopes".into(),
        "includedAudiences" => "resources".into(),
        "pkce" => "pkce_optional".into(),
        other => other.to_string(),
    }
}

async fn render_client(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    client: &str,
    errors: Errors,
    form_override: Option<HashMap<String, String>>,
    posted: &[u8],
    secret: Option<String>,
    flash: Option<String>,
) -> Response {
    let Some(cr) = c
        .admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.spec.client_id == client)
    else {
        return (StatusCode::NOT_FOUND, "no such client").into_response();
    };
    let s = &cr.spec;
    let failed = !errors.is_empty();
    let i18n = I18n::new(locale);
    // After a failed save: what was posted; else the saved app.
    let (scopes, accept_v1, launch) = match &form_override {
        Some(_) if super::scopes::form_has(posted, "scopes_text") => (
            super::scopes::scopes_from_form(posted),
            Form::parse(posted).checked("accept_v1"),
            values(posted, "launch"),
        ),
        _ => (
            s.scopes.allowed.clone(),
            s.scopes.accept_v1,
            s.launch_types
                .iter()
                .filter_map(|l| match l {
                    helios_idp::client::LaunchType::Ehr => Some("ehr".to_string()),
                    helios_idp::client::LaunchType::Standalone => Some("standalone".to_string()),
                    helios_idp::client::LaunchType::Backend => None,
                })
                .collect(),
        ),
    };
    let kind = super::scopes::client_kind(s);
    let mut shape = helios_idp::scope_catalog::ClientShape::of(s);
    shape.accept_v1 = accept_v1;
    shape.standalone = launch.iter().any(|l| l == "standalone");
    shape.ehr = launch.iter().any(|l| l == "ehr");
    let sb = super::scopes::builder(
        c,
        rec,
        &i18n,
        &scopes,
        accept_v1,
        kind,
        &shape,
        errors.get("scopes_text"),
    )
    .await;
    let chips = super::scopes::effective_chips(&i18n, s, &rec.spec.features);
    let resources = resource_choices(rec, s, form_override.as_ref().map(|_| posted));
    let mut r = render(ClientPage {
        status: current_status(st, rv.0, rt),
        i18n,
        active_page: "idp-realms",
        head: head(c, rec, "clients"),
        client_id: s.client_id.clone(),
        kind_key: labels::client_kind(s),
        confidential_secret: matches!(s.auth, ClientAuth::ClientSecret { .. }),
        uses_key: matches!(s.auth, ClientAuth::PrivateKeyJwt { .. }),
        form: form_override.unwrap_or_else(|| client_form(s)),
        launch_ehr: s
            .launch_types
            .contains(&helios_idp::client::LaunchType::Ehr),
        launch_standalone: s
            .launch_types
            .contains(&helios_idp::client::LaunchType::Standalone),
        sb,
        chips,
        revision: cr.revision,
        errors,
        new_secret: secret,
        flash,
        confidential: s.auth.is_confidential(),
        resources,
        p1: super::p1::client_extras(s, posted),
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

/// The client page with errors of the P1 section (`posted` keeps its values).
pub(crate) async fn render_client_with(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    client: &str,
    errors: Errors,
    posted: &[u8],
) -> Response {
    render_client(
        st, locale, rv, rt, c, rec, client, errors, None, posted, None, None,
    )
    .await
}

pub(crate) async fn client_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, client)): Path<(String, String)>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    render_client(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        &client,
        Errors::default(),
        None,
        &[],
        None,
        flash_key(q.done.as_deref()),
    )
    .await
}

pub(crate) async fn client_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, client)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let Some(cur) = c
        .admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.spec.client_id == client)
    else {
        return (StatusCode::NOT_FOUND, "no such client").into_response();
    };
    let mut spec = cur.spec.clone();
    spec.name = f.get("name").to_string();
    spec.redirect_uris = f.list("redirectUris");
    let launch = values(&body, "launch");
    if !spec
        .launch_types
        .contains(&helios_idp::client::LaunchType::Backend)
    {
        spec.launch_types = launch
            .iter()
            .filter_map(|l| match l.as_str() {
                "ehr" => Some(helios_idp::client::LaunchType::Ehr),
                "standalone" => Some(helios_idp::client::LaunchType::Standalone),
                _ => None,
            })
            .collect();
    }
    spec.scopes.allowed = super::scopes::scopes_from_form(&body);
    if super::scopes::form_has(&body, "scopes_text") {
        // The builder carries the v1 switch; older forms leave it alone.
        spec.scopes.accept_v1 = f.checked("accept_v1");
    }
    spec.trusted = f.checked("trusted");
    spec.disabled = f.checked("disabled");
    if f.get("generic_form") == "1" {
        // Generic OpenID Connect / API settings (gap analysis P0).
        spec.scopes.defaults = helios_idp::scope::split_scopes(
            &f.get("defaultScopes").replace(['\n', '\r', ','], " "),
        );
        spec.redirect_uri_patterns = f.list("redirectUriPatterns");
        spec.post_logout_redirect_uris = f.list("postLogoutRedirectUris");
        spec.post_logout_redirect_uri_patterns = f.list("postLogoutRedirectUriPatterns");
        spec.pkce = if spec.auth.is_confidential() && f.checked("pkce_optional") {
            helios_idp::client::PkcePolicy::IfPresent
        } else {
            helios_idp::client::PkcePolicy::Required
        };
        spec.resources = values(&body, "resource");
        // An included audience must also be an allowed resource.
        spec.included_audiences = values(&body, "included_audience")
            .into_iter()
            .filter(|a| spec.resources.contains(a))
            .collect();
    }
    let mut errs = Errors::default();
    if let ClientAuth::PrivateKeyJwt { jwks_uri, jwks, .. } = &mut spec.auth {
        *jwks_uri = f.opt("jwks_uri");
        *jwks = match f.opt("jwks").map(|j| serde_json::from_str(&j)) {
            Some(Ok(v)) => Some(v),
            Some(Err(_)) => {
                errs.fields.insert("jwks".into(), "not valid JSON".into());
                None
            }
            None => None,
        };
    }
    let rev = f.get("revision").parse().unwrap_or(cur.revision);
    if errs.is_empty() {
        match c.admin.update_client(&rec.id, spec, rev).await {
            Ok(_) => return see_other(&format!("/ui/idp/{realm}/clients/{client}?done=saved")),
            Err(e) => {
                let mut e = helios_idp_admin::service::OpError::from(e);
                e.field = e.field.map(|x| client_error_field(&x));
                errs = Errors::from_op(&e);
            }
        }
    }
    let mut form = HashMap::new();
    for (k, v) in form_urlencoded::parse(&body) {
        form.insert(k.into_owned(), v.into_owned());
    }
    render_client(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        &client,
        errs,
        Some(form),
        &body,
        None,
        None,
    )
    .await
}

pub(crate) async fn client_action(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, client, action)): Path<(String, String, String)>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    match action.as_str() {
        "delete" => match c.admin.delete_client(&rec.id, &client).await {
            Ok(_) => see_other(&format!("/ui/idp/{realm}/clients?done=client-deleted")),
            Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        },
        "reset-secret" => match c.admin.reset_client_secret(&rec.id, &client).await {
            Ok(created) => {
                render_client(
                    &st,
                    locale,
                    &rv,
                    &rt,
                    &c,
                    &rec,
                    &client,
                    Errors::default(),
                    None,
                    &[],
                    created.client_secret,
                    None,
                )
                .await
            }
            Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        },
        _ => (StatusCode::NOT_FOUND, "unknown action").into_response(),
    }
}

// ---------------------------------------------------------------- users

pub(crate) struct UserRowFull {
    pub id: String,
    pub username: String,
    pub display: String,
    pub kind_key: &'static str,
    pub fhir_user: String,
    /// Granted references besides the identity (Resource access).
    pub more: usize,
    pub disabled: bool,
}

#[derive(Template)]
#[template(path = "pages/idp/users.html")]
pub(crate) struct UsersPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub source_key: &'static str,
    pub local: bool,
    pub rows: Vec<UserRowFull>,
    pub endpoint_names: Vec<String>,
    pub errors: Errors,
    pub form: HashMap<String, String>,
    pub flash: Option<String>,
    pub open_form: bool,
    pub password_min: u32,
}

impl UsersPage {
    pub fn user_href(&self, u: &UserRowFull) -> String {
        self.head.href(format!("/users/{}", u.id))
    }
    /// "Identity source: Local accounts" (+ the console-accounts note).
    pub fn source_line(&self) -> String {
        let mut s = format!(
            "{}: {}",
            self.i18n.t("idpc-source"),
            self.i18n.t(self.source_key)
        );
        if !self.local {
            s.push_str(" — ");
            s.push_str(&self.i18n.t("idpc-users-console-note"));
        }
        s
    }
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

fn source_key(s: &UserSource) -> &'static str {
    match s {
        UserSource::Local => "idpc-source-local",
        UserSource::Console => "idpc-source-console",
        UserSource::UpstreamOidc { .. } => "idpc-source-upstream",
    }
}

fn user_row(u: RealmUser) -> UserRowFull {
    let more = helios_idp::access::flatten(&u.links)
        .iter()
        .filter(|e| e.kind != helios_idp::access::AccessKind::FhirUser)
        .count();
    UserRowFull {
        more,
        fhir_user: u
            .links
            .iter()
            .find(|l| l.is_fhir_user)
            .map(|l| format!("{}\u{a0}·\u{a0}{}", l.endpoint, l.reference))
            .unwrap_or_default(),
        display: u.display_name.clone().unwrap_or_default(),
        kind_key: labels::user_kind(u.kind),
        disabled: u.disabled,
        id: u.id,
        username: u.username,
    }
}

async fn users_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    errors: Errors,
    form: HashMap<String, String>,
    flash: Option<String>,
) -> Response {
    let failed = !errors.is_empty();
    let rows = c
        .admin
        .list_users(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.username.starts_with(DIAGNOSTIC_PREFIX))
        .map(user_row)
        .collect();
    let mut r = render(UsersPage {
        status: current_status(st, rv.0, rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(c, rec, "users"),
        source_key: source_key(&rec.spec.user_source),
        local: matches!(rec.spec.user_source, UserSource::Local),
        rows,
        endpoint_names: c
            .endpoint_views()
            .await
            .into_iter()
            .map(|e| e.name)
            .collect(),
        errors,
        form,
        flash,
        open_form: failed,
        password_min: rec.spec.security.password_min_length,
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

pub(crate) async fn users_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    users_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        Errors::default(),
        HashMap::new(),
        flash_key(q.done.as_deref()),
    )
    .await
}

pub(crate) async fn user_create(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    match c
        .admin
        .create_user(
            &rec.id,
            wizard::user_from_form(&f),
            f.opt("user_password").as_deref(),
            f.checked("user_must_change"),
        )
        .await
    {
        Ok(_) => see_other(&format!("/ui/idp/{realm}/users?done=user-created")),
        Err(e) => {
            let mut e = helios_idp_admin::service::OpError::from(e);
            e.field = e.field.map(|x| wizard::user_field(&x));
            let mut form = HashMap::new();
            for (k, v) in form_urlencoded::parse(&body) {
                if !k.contains("password") {
                    form.insert(k.into_owned(), v.into_owned());
                }
            }
            users_render(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                Errors::from_op(&e),
                form,
                None,
            )
            .await
        }
    }
}

pub(crate) struct SessionRow {
    pub id: String,
    pub user: String,
    pub started: String,
    pub last_seen: String,
    pub alive: bool,
}

pub(crate) struct GrantRow {
    pub id: String,
    pub client: String,
    pub user: String,
    pub scopes: String,
    pub created: String,
    pub expires: String,
    pub active: bool,
}

/// Query of the sessions / authorizations lists (G5-03): `sp` / `gp` page
/// numbers (1-based), `grants=all` also lists expired authorizations.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct ListsQuery {
    #[serde(default)]
    pub sp: Option<usize>,
    #[serde(default)]
    pub gp: Option<usize>,
    #[serde(default)]
    pub grants: Option<String>,
}

/// Rows per page of the sessions and authorizations lists.
pub(crate) const LIST_PAGE: usize = 25;

fn page_of<T>(v: Vec<T>, page: usize) -> Vec<T> {
    v.into_iter()
        .skip((page - 1) * LIST_PAGE)
        .take(LIST_PAGE)
        .collect()
}

/// Signed-in sessions and app authorizations, paged (Sessions tab and the
/// user page; partials/idp/session-tables.html).
pub(crate) struct SessionLists {
    /// Page URL the pager and filter links build on (no query).
    pub base: String,
    pub sessions: Vec<SessionRow>,
    pub sessions_total: usize,
    pub sessions_page: usize,
    /// Authorizations of the current page (after the expired filter).
    pub grants: Vec<GrantRow>,
    pub grants_total: usize,
    pub grants_page: usize,
    pub grants_expired: usize,
    pub grants_all: usize,
    pub show_expired: bool,
    /// The Sessions tab offers "Sign everyone out" in the card head.
    pub revoke_all: bool,
}

impl SessionLists {
    pub(crate) fn new(
        base: String,
        sessions: Vec<SessionRow>,
        grants: Vec<GrantRow>,
        q: &ListsQuery,
        revoke_all: bool,
    ) -> Self {
        let show_expired = q.grants.as_deref() == Some("all");
        let grants_all = grants.len();
        let grants_expired = grants.iter().filter(|g| !g.active).count();
        let grants: Vec<GrantRow> = grants
            .into_iter()
            .filter(|g| show_expired || g.active)
            .collect();
        let page = |p: Option<usize>, total: usize| {
            let last = total.div_ceil(LIST_PAGE).max(1);
            p.unwrap_or(1).clamp(1, last)
        };
        let sessions_total = sessions.len();
        let grants_total = grants.len();
        let sessions_page = page(q.sp, sessions_total);
        let grants_page = page(q.gp, grants_total);
        SessionLists {
            base,
            sessions: page_of(sessions, sessions_page),
            sessions_total,
            sessions_page,
            grants: page_of(grants, grants_page),
            grants_total,
            grants_page,
            grants_expired,
            grants_all,
            show_expired,
            revoke_all,
        }
    }

    fn href(&self, sp: usize, gp: usize, all: bool, anchor: &str) -> String {
        let mut q = vec![];
        if sp > 1 {
            q.push(format!("sp={sp}"));
        }
        if gp > 1 {
            q.push(format!("gp={gp}"));
        }
        if all {
            q.push("grants=all".to_string());
        }
        let q = if q.is_empty() {
            String::new()
        } else {
            format!("?{}", q.join("&"))
        };
        format!("{}{q}#{anchor}", self.base)
    }

    fn range(page: usize, shown: usize, total: usize, i18n: &I18n) -> String {
        let from = if total == 0 {
            0
        } else {
            (page - 1) * LIST_PAGE + 1
        };
        i18n.t_arg3(
            "idpc-list-range",
            "from",
            from.to_string(),
            "to",
            ((page - 1) * LIST_PAGE + shown).to_string(),
            "total",
            total.to_string(),
        )
    }

    pub fn sessions_paged(&self) -> bool {
        self.sessions_total > LIST_PAGE
    }
    pub fn sessions_range(&self, i18n: &I18n) -> String {
        Self::range(
            self.sessions_page,
            self.sessions.len(),
            self.sessions_total,
            i18n,
        )
    }
    pub fn sessions_prev(&self) -> String {
        if self.sessions_page > 1 {
            self.href(
                self.sessions_page - 1,
                self.grants_page,
                self.show_expired,
                "sessions",
            )
        } else {
            String::new()
        }
    }
    pub fn sessions_next(&self) -> String {
        if self.sessions_page * LIST_PAGE < self.sessions_total {
            self.href(
                self.sessions_page + 1,
                self.grants_page,
                self.show_expired,
                "sessions",
            )
        } else {
            String::new()
        }
    }
    pub fn grants_paged(&self) -> bool {
        self.grants_total > LIST_PAGE
    }
    pub fn grants_range(&self, i18n: &I18n) -> String {
        Self::range(self.grants_page, self.grants.len(), self.grants_total, i18n)
    }
    pub fn grants_prev(&self) -> String {
        if self.grants_page > 1 {
            self.href(
                self.sessions_page,
                self.grants_page - 1,
                self.show_expired,
                "grants",
            )
        } else {
            String::new()
        }
    }
    pub fn grants_next(&self) -> String {
        if self.grants_page * LIST_PAGE < self.grants_total {
            self.href(
                self.sessions_page,
                self.grants_page + 1,
                self.show_expired,
                "grants",
            )
        } else {
            String::new()
        }
    }
    /// The Active / All filter of the authorizations list.
    pub fn grant_filter(&self, i18n: &I18n) -> Vec<helios_ui_chrome::ds::Tab> {
        use helios_ui_chrome::ds::Tab;
        vec![
            Tab::new(
                self.href(self.sessions_page, 1, false, "grants"),
                i18n.t("idpc-grants-active"),
            )
            .current(!self.show_expired)
            .count((self.grants_all - self.grants_expired).to_string()),
            Tab::new(
                self.href(self.sessions_page, 1, true, "grants"),
                i18n.t("idpc-grants-all"),
            )
            .current(self.show_expired)
            .count(self.grants_all.to_string()),
        ]
    }
}

#[derive(Template)]
#[template(path = "pages/idp/user.html")]
pub(crate) struct UserPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub user: UserRowFull,
    pub form: HashMap<String, String>,
    pub lists: SessionLists,
    pub errors: Errors,
    pub flash: Option<String>,
    pub password_min: u32,
    pub access: super::access::AccessCard,
    /// Roles, groups, attributes, second factors (P1).
    pub p1: super::p1::UserExtras,
}

impl UserPage {
    pub fn back(&self) -> String {
        format!("/ui/idp/{}/users/{}", self.head.name, self.user.id)
    }
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

async fn sessions_of(
    c: &IdpConsole,
    rec: &RealmRecord,
    user: Option<&str>,
) -> (Vec<SessionRow>, Vec<GrantRow>) {
    let now = Utc::now();
    let users: HashMap<String, String> = c
        .admin
        .list_users(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|u| (u.id, u.username))
        .collect();
    let name = |id: &str| users.get(id).cloned().unwrap_or_else(|| id.to_string());
    let sessions = c
        .admin
        .list_sessions(&rec.id, user)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.revoked_at.is_none() && s.expires_at > now)
        .filter(|s| !name(&s.user_id).starts_with(DIAGNOSTIC_PREFIX))
        .map(|s| SessionRow {
            alive: s.alive(rec.spec.lifetimes.sso_session_idle, now),
            id: s.id_hash.clone(),
            user: name(&s.user_id),
            started: s.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
            last_seen: s.last_seen_at.format("%Y-%m-%d %H:%M UTC").to_string(),
        })
        .collect();
    let f = GrantFilter {
        sso_session_id: None,
        subject: user.map(String::from),
        client_id: None,
        include_revoked: false,
        limit: Some(500),
    };
    let grants = c
        .admin
        .list_grants(&rec.id, &f)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|g| !g.client_id.starts_with(DIAGNOSTIC_PREFIX))
        .map(|g| GrantRow {
            active: g.active(now),
            id: g.id.clone(),
            client: g.client_id.clone(),
            user: name(&g.subject),
            scopes: g.scopes.join(" "),
            created: g.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
            expires: g.expires_at.format("%Y-%m-%d %H:%M UTC").to_string(),
        })
        .collect();
    (sessions, grants)
}

async fn render_user(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    user_id: &str,
    errors: Errors,
    flash: Option<String>,
    headers: &HeaderMap,
    q: super::access::TableQuery,
    principal: Option<&ConsolePrincipal>,
) -> Response {
    let Ok(Some(u)) = c.admin.runtime().store().get_user(&rec.id, user_id).await else {
        return (StatusCode::NOT_FOUND, "no such user").into_response();
    };
    let mut form = HashMap::new();
    form.insert(
        "user_display".into(),
        u.display_name.clone().unwrap_or_default(),
    );
    form.insert("user_email".into(), u.email.clone().unwrap_or_default());
    form.insert(
        "user_given".into(),
        u.given_name.clone().unwrap_or_default(),
    );
    form.insert(
        "user_family".into(),
        u.family_name.clone().unwrap_or_default(),
    );
    if u.email_verified {
        form.insert("user_email_verified".into(), "on".into());
    }
    form.insert(
        "user_kind".into(),
        serde_json::to_value(u.kind)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default(),
    );
    let (sessions, grants) = sessions_of(c, rec, Some(user_id)).await;
    let p1 = super::p1::user_extras(c, rec, &u).await;
    let reader = super::access::Reader::new(st, headers, rt, principal);
    let lists = SessionLists::new(
        format!("/ui/idp/{}/users/{user_id}", rec.spec.name.as_str()),
        sessions,
        grants,
        &ListsQuery {
            sp: q.sp,
            gp: q.gp,
            grants: q.grants.clone(),
        },
        false,
    );
    let access = super::access::card(&reader, locale, rt, c, rec, user_id, u.kind, q).await;
    let failed = !errors.is_empty();
    let mut r = render(UserPage {
        status: current_status(st, rv.0, rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(c, rec, "users"),
        user: user_row(u),
        form,
        lists,
        errors,
        flash,
        password_min: rec.spec.security.password_min_length,
        access,
        p1,
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

/// The user page with errors (P1 section).
pub(crate) async fn render_user_with(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    user_id: &str,
    errors: Errors,
    headers: &HeaderMap,
    principal: Option<&ConsolePrincipal>,
) -> Response {
    render_user(
        st,
        locale,
        rv,
        rt,
        c,
        rec,
        user_id,
        errors,
        None,
        headers,
        Default::default(),
        principal,
    )
    .await
}

pub(crate) async fn user_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    headers: HeaderMap,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((realm, user)): Path<(String, String)>,
    Query(q): Query<super::access::TableQuery>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let flash = flash_key(q.done.as_deref());
    render_user(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        &user,
        Errors::default(),
        flash,
        &headers,
        q,
        principal.as_ref().map(|p| &p.0),
    )
    .await
}

pub(crate) async fn user_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    headers: HeaderMap,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((realm, user)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let Ok(Some(mut u)) = c.admin.runtime().store().get_user(&rec.id, &user).await else {
        return (StatusCode::NOT_FOUND, "no such user").into_response();
    };
    let edited = wizard::user_from_form(&f);
    u.display_name = edited.display_name;
    u.email = edited.email;
    u.kind = edited.kind;
    if f.get("names_form") == "1" {
        u.given_name = edited.given_name;
        u.family_name = edited.family_name;
        u.email_verified = f.checked("user_email_verified");
    }
    // Links are edited by the Resource access card (`super::access`).
    u.disabled = f.checked("disabled");
    match c.admin.update_user(&rec.id, u).await {
        Ok(_) => see_other(&format!("/ui/idp/{realm}/users/{user}?done=saved")),
        Err(e) => {
            let mut e = helios_idp_admin::service::OpError::from(e);
            e.field = e.field.map(|x| wizard::user_field(&x));
            render_user(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                &user,
                Errors::from_op(&e),
                None,
                &headers,
                Default::default(),
                principal.as_ref().map(|p| &p.0),
            )
            .await
        }
    }
}

pub(crate) async fn user_action(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    headers: HeaderMap,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((realm, user, action)): Path<(String, String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    match action.as_str() {
        "password" => match c
            .admin
            .set_password(
                &rec.id,
                &user,
                f.get("user_password"),
                f.checked("user_must_change"),
            )
            .await
        {
            Ok(()) => see_other(&format!("/ui/idp/{realm}/users/{user}?done=password-set")),
            Err(e) => {
                let mut e = helios_idp_admin::service::OpError::from(e);
                e.field = e.field.map(|x| wizard::user_field(&x));
                render_user(
                    &st,
                    locale,
                    &rv,
                    &rt,
                    &c,
                    &rec,
                    &user,
                    Errors::from_op(&e),
                    None,
                    &headers,
                    Default::default(),
                    principal.as_ref().map(|p| &p.0),
                )
                .await
            }
        },
        "delete" => match c.admin.delete_user(&rec.id, &user).await {
            Ok(_) => see_other(&format!("/ui/idp/{realm}/users?done=user-deleted")),
            Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        },
        _ => (StatusCode::NOT_FOUND, "unknown action").into_response(),
    }
}

// ---------------------------------------------------------------- keys

pub(crate) struct KeyRowFull {
    pub kid: String,
    pub alg: String,
    pub status_key: &'static str,
    pub tone: &'static str,
    pub created: String,
    pub activated: String,
    pub until: String,
    pub age_days: i64,
}

#[derive(Template)]
#[template(path = "pages/idp/keys.html")]
pub(crate) struct KeysPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub rows: Vec<KeyRowFull>,
    pub retired: usize,
    pub rotate_days: u32,
    pub prepublish_hours: u32,
    pub flash: Option<String>,
    pub error: Option<String>,
}

pub(crate) async fn keys_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    keys_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        flash_key(q.done.as_deref()),
        None,
    )
    .await
}

async fn keys_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    flash: Option<String>,
    error: Option<String>,
) -> Response {
    let keys = c.admin.list_keys(&rec.id).await.unwrap_or_default();
    let now = Utc::now();
    let fmt = |t: Option<chrono::DateTime<Utc>>| {
        t.map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_else(|| "—".into())
    };
    let mut rows: Vec<KeyRowFull> = keys
        .iter()
        .filter(|k| k.status.published())
        .map(|k| {
            let (status_key, tone) = labels::key_status(k.status);
            KeyRowFull {
                kid: k.kid.clone(),
                alg: k.alg.as_str().into(),
                status_key,
                tone,
                created: fmt(Some(k.created_at)),
                activated: fmt(k.activate_at),
                until: fmt(k.expire_at),
                age_days: (now - k.activate_at.unwrap_or(k.created_at)).num_days(),
            }
        })
        .collect();
    rows.sort_by(|a, b| a.alg.cmp(&b.alg).then(a.status_key.cmp(b.status_key)));
    render(KeysPage {
        status: current_status(st, rv.0, rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(c, rec, "keys"),
        rows,
        retired: keys
            .iter()
            .filter(|k| k.status == KeyStatus::Retired)
            .count(),
        rotate_days: rec.spec.rotation.rotate_after_days,
        prepublish_hours: rec.spec.rotation.prepublish_hours,
        flash,
        error,
    })
}

pub(crate) async fn keys_action(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, action)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let r = match action.as_str() {
        "rotate" => c.admin.rotate_keys(&rec.id).await.map(|_| "keys-rotated"),
        "promote" => c
            .admin
            .run_rotation(
                &rec.id,
                Utc::now() + chrono::Duration::hours(rec.spec.rotation.prepublish_hours as i64 + 1),
            )
            .await
            .map(|_| "keys-promoted"),
        "emergency" => {
            if f.get("confirm") != rec.spec.name.as_str() {
                return keys_render(
                    &st,
                    locale,
                    &rv,
                    &rt,
                    &c,
                    &rec,
                    None,
                    Some(I18n::new(locale).t("idpc-keys-emergency-confirm-mismatch")),
                )
                .await;
            }
            c.admin
                .emergency_rotate(&rec.id)
                .await
                .map(|_| "keys-emergency")
        }
        _ => return (StatusCode::NOT_FOUND, "unknown action").into_response(),
    };
    match r {
        Ok(k) => see_other(&format!("/ui/idp/{realm}/keys?done={k}")),
        Err(e) => keys_render(&st, locale, &rv, &rt, &c, &rec, None, Some(e.to_string())).await,
    }
}

// ---------------------------------------------------------------- sessions & grants

#[derive(Template)]
#[template(path = "pages/idp/sessions.html")]
pub(crate) struct SessionsPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub lists: SessionLists,
    pub flash: Option<String>,
    /// Back-channel logout outbox (P1).
    pub logouts: Vec<super::p1::LogoutRow>,
}

impl SessionsPage {
    pub fn back(&self) -> String {
        format!("/ui/idp/{}/sessions", self.head.name)
    }
}

pub(crate) async fn sessions_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
    Query(lq): Query<ListsQuery>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let (sessions, grants) = sessions_of(&c, &rec, None).await;
    let lists = SessionLists::new(
        format!("/ui/idp/{realm}/sessions"),
        sessions,
        grants,
        &lq,
        true,
    );
    let logouts = super::p1::logout_rows(&c, &rec).await;
    render(SessionsPage {
        logouts,
        status: current_status(&st, rv.0, &rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(&c, &rec, "sessions"),
        lists,
        flash: flash_key(q.done.as_deref()),
    })
}

pub(crate) async fn session_revoke(
    Path((realm, kind, id)): Path<(String, String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let back = Form::parse(&body)
        .opt("back")
        .filter(|b| b.starts_with("/ui/idp/"))
        .unwrap_or_else(|| format!("/ui/idp/{realm}/sessions"));
    let r = match kind.as_str() {
        "session" => c
            .admin
            .revoke_session(&rec.id, &id)
            .await
            .map(|_| "session-revoked"),
        "grant" => c
            .admin
            .revoke_grant(&rec.id, &id)
            .await
            .map(|_| "grant-revoked"),
        "all-sessions" => {
            let now = Utc::now();
            let mut n = Ok("sessions-revoked");
            for s in c
                .admin
                .list_sessions(&rec.id, None)
                .await
                .unwrap_or_default()
            {
                if s.revoked_at.is_none()
                    && s.expires_at > now
                    && let Err(e) = c.admin.revoke_session(&rec.id, &s.id_hash).await
                {
                    n = Err(e);
                }
            }
            n
        }
        _ => return (StatusCode::NOT_FOUND, "unknown").into_response(),
    };
    match r {
        Ok(k) => {
            let sep = if back.contains('?') { '&' } else { '?' };
            see_other(&format!("{back}{sep}done={k}"))
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

// ---------------------------------------------------------------- settings

pub(crate) struct BoundRow {
    pub name: String,
    pub base_url: String,
    pub state_key: &'static str,
    pub state_detail: String,
    pub bound_here: bool,
    pub listed: bool,
}

#[derive(Template)]
#[template(path = "pages/idp/settings.html")]
pub(crate) struct SettingsPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub revision: i64,
    pub display_name: String,
    pub groups: Vec<ToggleGroup>,
    pub lifetimes: Vec<NumField>,
    pub password_min: String,
    pub lockout: String,
    pub rotate_days: String,
    pub endpoints: Vec<BoundRow>,
    pub errors: Errors,
    pub flash: Option<String>,
    /// MFA, lockout backoff, account & e-mail (P1).
    pub p1: super::p1::RealmExtras,
}

impl SettingsPage {
    pub fn endpoint_href(&self, e: &BoundRow) -> String {
        format!("/ui/e/{}/security", e.name)
    }
    pub fn toggle_label(&self) -> String {
        self.i18n.t(if self.head.enabled {
            "idpc-disable"
        } else {
            "idpc-enable"
        })
    }
    pub fn toggle_path(&self) -> &'static str {
        if self.head.enabled {
            "/settings/disable"
        } else {
            "/settings/enable"
        }
    }
    /// An SMTP field has an error: its fold opens.
    pub fn smtp_error(&self) -> bool {
        self.errors
            .fields
            .keys()
            .any(|k| k.starts_with("account.smtp."))
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

async fn settings_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    errors: Errors,
    flash: Option<String>,
) -> Response {
    let s = &rec.spec;
    let mut eps = vec![];
    for v in c.endpoint_views().await {
        let d = c
            .bind_diff(s.name.as_str(), &v.name, BindMode::Keep)
            .await
            .ok();
        let before = d
            .as_ref()
            .map(|d| d.before.clone())
            .unwrap_or_else(|| "inherit".into());
        eps.push(BoundRow {
            bound_here: before == format!("internal:{}", s.name.as_str()),
            listed: s.endpoints.contains(&v.name),
            state_key: labels::endpoint_state(&before),
            state_detail: if before.starts_with("internal:") {
                before.trim_start_matches("internal:").to_string()
            } else {
                d.and_then(|d| d.before_issuer).unwrap_or_default()
            },
            name: v.name,
            base_url: v.base_url,
        });
    }
    let failed = !errors.is_empty();
    let mut r = render(SettingsPage {
        status: current_status(st, rv.0, rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(c, rec, "settings"),
        revision: rec.revision,
        display_name: s.display_name.clone(),
        groups: wizard::feature_groups(s),
        lifetimes: wizard::lifetime_fields(s),
        password_min: s.security.password_min_length.to_string(),
        lockout: s.security.lockout_threshold.to_string(),
        rotate_days: s.rotation.rotate_after_days.to_string(),
        endpoints: eps,
        errors,
        flash,
        p1: super::p1::realm_extras(c, s),
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

/// The settings page with errors (P1 section).
pub(crate) async fn settings_render_with(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    errors: Errors,
) -> Response {
    settings_render(st, locale, rv, rt, c, rec, errors, None).await
}

pub(crate) async fn settings_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<Done>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    settings_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        Errors::default(),
        flash_key(q.done.as_deref()),
    )
    .await
}

pub(crate) async fn settings_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let mut errs = Errors::default();
    let mut spec = rec.spec.clone();
    spec.display_name = f.get("display_name").to_string();
    if spec.display_name.is_empty() {
        errs.fields
            .insert("display_name".into(), "enter a display name".into());
    }
    wizard::apply_capabilities(&mut spec, &f, &mut errs);
    for (field, target) in [
        ("security.passwordMinLength", 0u8),
        ("security.lockoutThreshold", 1),
        ("rotation.rotateAfterDays", 2),
    ] {
        let v = f.get(field);
        if v.is_empty() {
            continue;
        }
        match v.parse::<u32>() {
            Ok(n) => match target {
                0 => spec.security.password_min_length = n,
                1 => spec.security.lockout_threshold = n,
                _ => spec.rotation.rotate_after_days = n,
            },
            Err(_) => {
                errs.fields
                    .insert(field.into(), "enter a whole number".into());
            }
        }
    }
    let rev: Option<i64> = f.get("revision").parse().ok();
    if errs.is_empty() {
        match c
            .update(&realm, rev, move |s| {
                *s = spec;
                Ok(())
            })
            .await
        {
            Ok(_) => return see_other(&format!("/ui/idp/{realm}/settings?done=saved")),
            Err(e) => errs = Errors::from_op(&e),
        }
    }
    let rec = c.realm(&realm).await.unwrap_or(rec);
    settings_render(&st, locale, &rv, &rt, &c, &rec, errs, None).await
}

pub(crate) async fn settings_action(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((realm, action)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let who = actor(&rt, principal.as_ref().map(|p| &p.0));
    let r: Result<&str, helios_idp_admin::service::OpError> = match action.as_str() {
        "bind" => c
            .bind(
                &realm,
                f.get("endpoint"),
                BindMode::parse(f.get("bind_mode")),
                &who,
            )
            .await
            .map(|_| "endpoint-bound"),
        "unbind" => c
            .unbind(&realm, f.get("endpoint"), &who)
            .await
            .map(|_| "endpoint-unbound"),
        "enable" | "disable" => {
            let on = action == "enable";
            c.update(&realm, None, |s| {
                s.enabled = on;
                Ok(())
            })
            .await
            .map(|_| if on { "enabled" } else { "disabled" })
        }
        "delete" => {
            if f.get("confirm") != realm {
                let e = Errors::default().field(
                    "confirm",
                    I18n::new(locale).t("idpc-delete-confirm-mismatch"),
                );
                return settings_render(&st, locale, &rv, &rt, &c, &rec, e, None).await;
            }
            return match c.delete_realm(&realm, &who).await {
                Ok(()) => see_other("/ui/idp?done=realm-deleted"),
                Err(e) => {
                    settings_render(&st, locale, &rv, &rt, &c, &rec, Errors::from_op(&e), None)
                        .await
                }
            };
        }
        _ => return (StatusCode::NOT_FOUND, "unknown action").into_response(),
    };
    match r {
        Ok(k) => see_other(&format!("/ui/idp/{realm}/settings?done={k}")),
        Err(e) => {
            let rec = c.realm(&realm).await.unwrap_or(rec);
            settings_render(&st, locale, &rv, &rt, &c, &rec, Errors::from_op(&e), None).await
        }
    }
}

// ---------------------------------------------------------------- test

pub(crate) struct HistoryRow {
    pub when: String,
    pub tone: &'static str,
    pub label: String,
    pub problems: usize,
}

#[derive(Template)]
#[template(path = "pages/idp/test.html")]
pub(crate) struct TestPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub verify: Option<VerifyView>,
    pub history: Vec<HistoryRow>,
    pub clients: Vec<(String, String)>,
    pub form: HashMap<String, String>,
}

impl TestPage {
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
}

#[derive(Template)]
#[template(path = "partials/idp/verify.html")]
pub(crate) struct VerifyFragment {
    pub i18n: I18n,
    pub verify: Option<VerifyView>,
}

async fn test_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    form: HashMap<String, String>,
) -> Response {
    let i18n = I18n::new(locale);
    let name = rec.spec.name.as_str();
    let history = c
        .history(name)
        .iter()
        .map(|r| {
            let (tone, _, key) = verify::look(r.status);
            HistoryRow {
                when: r.finished_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                tone,
                label: i18n.t(&format!("{key}-short")),
                problems: r.problems().len(),
            }
        })
        .collect();
    let clients = c
        .admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| {
            !r.spec.client_id.starts_with(DIAGNOSTIC_PREFIX) && !r.spec.redirect_uris.is_empty()
        })
        .map(|r| {
            (
                r.spec.client_id.clone(),
                r.spec.redirect_uris.first().cloned().unwrap_or_default(),
            )
        })
        .collect();
    render(TestPage {
        status: current_status(st, rv.0, rt),
        verify: c.last_report(name).map(|r| verify::view(&i18n, &r, false)),
        i18n,
        active_page: "idp-realms",
        head: head(c, rec, "test"),
        history,
        clients,
        form,
    })
}

pub(crate) async fn test_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    test_render(&st, locale, &rv, &rt, &c, &rec, HashMap::new()).await
}

/// Runs the diagnostic. htmx → the panel fragment; plain POST → the page.
pub(crate) async fn test_run(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    hx: axum_htmx::HxRequest,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let app = match (f.opt("app_client"), f.opt("app_redirect")) {
        (Some(client_id), Some(redirect_uri)) => Some(AppProbe {
            client_id,
            redirect_uri,
        }),
        _ => None,
    };
    let opts = DiagnoseOptions {
        app,
        patient: f.opt("patient"),
        ..Default::default()
    };
    let report = match c.diagnose(&realm, opts).await {
        Ok(r) => r,
        Err(e) => return (super::op_status(&e), e.message).into_response(),
    };
    if hx.0 {
        let i18n = I18n::new(locale);
        return render(VerifyFragment {
            verify: Some(verify::view(&i18n, &report, false)),
            i18n,
        });
    }
    let mut form = HashMap::new();
    for (k, v) in form_urlencoded::parse(&body) {
        form.insert(k.into_owned(), v.into_owned());
    }
    test_render(&st, locale, &rv, &rt, &c, &rec, form).await
}

pub(crate) async fn test_report_json(Path(realm): Path<String>) -> Response {
    let c = match console() {
        Ok(c) => c,
        Err(r) => return r,
    };
    match c.last_report(&realm) {
        Some(r) => super::json_download(&format!("idp-{realm}-diagnostic.json"), &r),
        None => (StatusCode::NOT_FOUND, "no diagnostic has run yet").into_response(),
    }
}

// ---------------------------------------------------------------- APIs (resources)

/// One registered resource (API) of the realm.
pub(crate) struct ApiRow {
    pub index: usize,
    pub name: String,
    pub identifier: String,
    pub scopes: String,
    pub ttl: String,
    pub clients: String,
}

#[derive(Template)]
#[template(path = "pages/idp/apis.html")]
pub(crate) struct ApisPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub revision: i64,
    pub rows: Vec<ApiRow>,
    /// Index being edited (`None`: the form adds a resource).
    pub editing: Option<usize>,
    pub form: HashMap<String, String>,
    pub errors: Errors,
    pub flash: Option<String>,
}

impl ApisPage {
    pub fn form_title(&self) -> String {
        self.i18n.t(if self.editing.is_some() {
            "idpc-api-edit-title"
        } else {
            "idpc-api-add-title"
        })
    }
    pub fn v(&self, k: &str) -> &str {
        self.form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct ApisQuery {
    done: Option<String>,
    edit: Option<usize>,
}

/// `resources[2].identifier` → `identifier` (the form's input names).
fn api_error_field(f: &str) -> String {
    match f.split_once("].") {
        Some((_, "accessTokenTtlSecs")) => "ttl".into(),
        Some((_, rest)) => rest.to_string(),
        None if f == "resources" => "identifier".into(),
        None => f.to_string(),
    }
}

async fn apis_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    editing: Option<usize>,
    form: Option<HashMap<String, String>>,
    errors: Errors,
    flash: Option<String>,
) -> Response {
    let clients = c.admin.list_clients(&rec.id).await.unwrap_or_default();
    let rows = rec
        .spec
        .resources
        .iter()
        .enumerate()
        .map(|(i, r)| ApiRow {
            index: i,
            name: r.name.clone(),
            identifier: r.identifier.clone(),
            scopes: r.scopes.join(" "),
            ttl: r
                .access_token_ttl_secs
                .map(|t| t.to_string())
                .unwrap_or_default(),
            clients: clients
                .iter()
                .filter(|cl| cl.spec.may_use_resource(&r.identifier))
                .map(|cl| cl.spec.client_id.clone())
                .collect::<Vec<_>>()
                .join(", "),
        })
        .collect::<Vec<_>>();
    let editing = editing.filter(|i| *i < rows.len());
    let form = form.unwrap_or_else(|| {
        let mut m = HashMap::new();
        if let Some(r) = editing.and_then(|i| rec.spec.resources.get(i)) {
            m.insert("name".into(), r.name.clone());
            m.insert("identifier".into(), r.identifier.clone());
            m.insert("scopes".into(), r.scopes.join(" "));
            if let Some(t) = r.access_token_ttl_secs {
                m.insert("ttl".into(), t.to_string());
            }
        }
        m
    });
    let failed = !errors.is_empty();
    let mut r = render(ApisPage {
        status: current_status(st, rv.0, rt),
        i18n: I18n::new(locale),
        active_page: "idp-realms",
        head: head(c, rec, "apis"),
        revision: rec.revision,
        rows,
        editing,
        form,
        errors,
        flash,
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

pub(crate) async fn apis_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<ApisQuery>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    apis_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        q.edit,
        None,
        Errors::default(),
        flash_key(q.done.as_deref()),
    )
    .await
}

/// Adds (no `index`) or replaces (`index`) a registered resource.
pub(crate) async fn apis_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let index: Option<usize> = f.get("index").parse().ok();
    let mut errs = Errors::default();
    let ttl = match f.get("ttl").trim() {
        "" => None,
        v => match v.parse::<u32>() {
            Ok(n) => Some(n),
            Err(_) => {
                errs.fields
                    .insert("ttl".into(), "enter a whole number".into());
                None
            }
        },
    };
    let res = helios_idp::realm::ResourceServer {
        name: f.get("name").trim().to_string(),
        identifier: f.get("identifier").trim().to_string(),
        scopes: helios_idp::scope::split_scopes(&f.get("scopes").replace(['\n', '\r', ','], " ")),
        access_token_ttl_secs: ttl,
    };
    let rev: Option<i64> = f.get("revision").parse().ok();
    if errs.is_empty() {
        let r = c
            .update(&realm, rev, move |s| {
                match index {
                    Some(i) if i < s.resources.len() => s.resources[i] = res,
                    Some(_) => {
                        return Err(helios_idp_admin::service::OpError::other(
                            409,
                            "the API list changed; reload and try again",
                        ));
                    }
                    None => s.resources.push(res),
                }
                Ok(())
            })
            .await;
        match r {
            Ok(_) => return see_other(&format!("/ui/idp/{realm}/apis?done=saved")),
            Err(mut e) => {
                e.field = e.field.map(|x| api_error_field(&x));
                errs = Errors::from_op(&e);
            }
        }
    }
    let mut form = HashMap::new();
    for (k, v) in form_urlencoded::parse(&body) {
        form.insert(k.into_owned(), v.into_owned());
    }
    let rec = c.realm(&realm).await.unwrap_or(rec);
    apis_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        index,
        Some(form),
        errs,
        None,
    )
    .await
}

pub(crate) async fn apis_delete(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, index)): Path<(String, usize)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let rev: Option<i64> = f.get("revision").parse().ok();
    let r = c
        .update(&realm, rev, move |s| {
            if index >= s.resources.len() {
                return Err(helios_idp_admin::service::OpError::other(
                    409,
                    "the API list changed; reload and try again",
                ));
            }
            s.resources.remove(index);
            Ok(())
        })
        .await;
    match r {
        Ok(_) => see_other(&format!("/ui/idp/{realm}/apis?done=api-deleted")),
        Err(e) => {
            let errs = Errors {
                fields: Default::default(),
                form: Some(e.message),
            };
            apis_render(&st, locale, &rv, &rt, &c, &rec, None, None, errs, None).await
        }
    }
}
