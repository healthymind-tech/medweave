//! Settings → Users (`/ui/settings/users`; a system-admin changes it, an
//! auditor reads it; package P3, user and permission phases 1–2): built-in
//! accounts, the OIDC user directory (people who signed in through the
//! identity provider, and pending entries pre-provisioned by e-mail before
//! their first sign-in), each user's system role (`user`, `auditor`,
//! `system-admin`), the servers each user is assigned to with a server role
//! (`viewer`, `editor`, `admin`: role bindings), and live console sessions.
//! Every action goes through [`ConsoleAuth`] — the same rules as the admin
//! REST API (`/admin/console/users`, `/oidc-users`, `/bindings`,
//! `/sessions`) — and is audited there.

use std::collections::HashMap;
use std::sync::Arc;

use askama::Template;
use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use helios_admin_auth::console::{
    ConsoleAuth, ConsoleError, NewPendingOidcUser, NewUser, OidcUserPatch, Resolved, UserPatch,
    local_subject,
};
use helios_endpoints::console::{ConsoleAuthMode, ConsoleRole, OidcUser, RoleBinding, SystemRole};

use crate::account::{error_text, via_label};
use crate::csrf::CsrfField;
use crate::{I18n, RequestLocale, RequestTenant, RequestVersion, Status, WebState};

pub(crate) struct UserRow {
    pub(crate) id: String,
    /// `local` (built-in account) or `oidc` (OIDC directory entry).
    pub(crate) kind: &'static str,
    /// Local: the user name; OIDC: the display name, else the e-mail,
    /// else the subject.
    pub(crate) username: String,
    pub(crate) display: String,
    pub(crate) email: String,
    /// The binding subject (`local:…`, `oidc:{iss}|{sub}`, `pending:{id}`).
    pub(crate) subject: String,
    /// Stored system role; empty for an OIDC entry with none stored (the
    /// identity provider's role mapping decides).
    pub(crate) role: String,
    pub(crate) disabled: bool,
    /// `active`, `disabled`, `pending` or `expired`.
    pub(crate) status: &'static str,
    /// Pending entries: when they stop being linkable.
    pub(crate) expires: String,
    pub(crate) revision: u64,
    pub(crate) last_login: String,
    /// The servers the account is assigned to (`endpoint (role)`).
    pub(crate) access: Vec<(String, String)>,
}

pub(crate) struct SessionRow {
    pub(crate) key: String,
    pub(crate) subject: String,
    pub(crate) display: String,
    pub(crate) role: &'static str,
    pub(crate) via: &'static str,
    pub(crate) client: String,
    pub(crate) last_seen: String,
    pub(crate) current: bool,
}

#[derive(Template)]
#[template(path = "pages/settings-users.html")]
struct UsersPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    csrf_html: String,
    users: Vec<UserRow>,
    bindings: Vec<RoleBinding>,
    bindings_error: Option<String>,
    /// What a binding can name: the endpoints, then the terminology scope.
    binding_targets: Vec<helios_ui_chrome::ds::Opt>,
    /// The built-in accounts, as binding subjects (`local:{username}`).
    binding_subjects: Vec<helios_ui_chrome::ds::Opt>,
    sessions: Vec<SessionRow>,
    local_mode: bool,
    oidc_mode: bool,
    /// A system-admin: the forms are shown (an auditor reads the page).
    can_edit: bool,
    /// Default validity of a pending OIDC user, days.
    pending_days: u64,
    min_password_length: u8,
    notice: Option<String>,
    one_time_password: Option<String>,
    error: Option<String>,
    /// List filters and pages (X2: lists over 25 rows page or filter).
    filter: ListFilter,
    users_total: usize,
    sessions_total: usize,
    users_prev: String,
    users_next: String,
    sessions_prev: String,
    sessions_next: String,
}

/// `?uq=&up=&sq=&sp=`: account / session search and page (1-based).
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub(crate) struct ListFilter {
    #[serde(default)]
    pub(crate) uq: String,
    #[serde(default)]
    pub(crate) up: Option<usize>,
    #[serde(default)]
    pub(crate) sq: String,
    #[serde(default)]
    pub(crate) sp: Option<usize>,
}

/// Rows a list page shows.
const PAGE: usize = 25;

impl ListFilter {
    fn href(&self, up: usize, sp: usize) -> String {
        let enc = |v: &str| form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>();
        format!(
            "/ui/settings/users?uq={}&up={up}&sq={}&sp={sp}",
            enc(&self.uq),
            enc(&self.sq)
        )
    }
}

/// One page of `rows` (1-based `page`): the rows, and the prev / next page
/// numbers when they exist.
fn page_of<T>(rows: Vec<T>, page: Option<usize>) -> (Vec<T>, Option<usize>, Option<usize>) {
    let pages = rows.len().div_ceil(PAGE).max(1);
    let page = page.unwrap_or(1).clamp(1, pages);
    let prev = (page > 1).then(|| page - 1);
    let next = (page < pages).then(|| page + 1);
    let rows = rows
        .into_iter()
        .skip((page - 1) * PAGE)
        .take(PAGE)
        .collect();
    (rows, prev, next)
}

impl UsersPage {
    /// "1–25 of 40".
    fn summary(&self, shown: usize, page: Option<usize>, total: usize) -> String {
        let start = (page.unwrap_or(1).max(1) - 1) * PAGE;
        if total == 0 {
            "0".into()
        } else {
            format!("{}–{} / {}", start + 1, start + shown, total)
        }
    }

    fn users_summary(&self) -> String {
        self.summary(self.users.len(), self.filter.up, self.users_total)
    }

    fn sessions_summary(&self) -> String {
        self.summary(self.sessions.len(), self.filter.sp, self.sessions_total)
    }

    fn role_label(&self, role: &str) -> String {
        let key = format!("mgr-role-{role}");
        let label = self.i18n.t(&key);
        if label == key {
            role.to_string()
        } else {
            label
        }
    }

    /// Server roles (a binding on one endpoint).
    fn role_options(&self, selected: &str) -> Vec<helios_ui_chrome::ds::Opt> {
        [ConsoleRole::Viewer, ConsoleRole::Editor, ConsoleRole::Admin]
            .iter()
            .map(|r| {
                helios_ui_chrome::ds::Opt::new(r.as_str(), self.role_label(r.as_str()))
                    .selected(r.as_str() == selected)
            })
            .collect()
    }

    /// System roles (an account).
    fn system_role_options(&self, selected: &str) -> Vec<helios_ui_chrome::ds::Opt> {
        SystemRole::ALL
            .iter()
            .map(|r| {
                helios_ui_chrome::ds::Opt::new(r.as_str(), self.role_label(r.as_str()))
                    .selected(r.as_str() == selected)
            })
            .collect()
    }

    /// System roles of an OIDC entry: none stored (the identity provider
    /// decides), then the system roles.
    fn oidc_role_options(&self, selected: &str) -> Vec<helios_ui_chrome::ds::Opt> {
        let mut v = vec![
            helios_ui_chrome::ds::Opt::new("", self.i18n.t("console-oidc-role-idp"))
                .selected(selected.is_empty()),
        ];
        v.extend(self.system_role_options(selected));
        v
    }

    /// The stored role's label (an OIDC entry with none: "from the identity
    /// provider").
    fn stored_role_label(&self, role: &str) -> String {
        if role.is_empty() {
            self.i18n.t("console-oidc-role-idp")
        } else {
            self.role_label(role)
        }
    }

    /// The subject datalist's id-safe options.
    fn subject_options(&self) -> &[helios_ui_chrome::ds::Opt] {
        &self.binding_subjects
    }
}

fn unix_text(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default()
}

/// What a page render needs besides the runtime.
pub(crate) struct Ctx {
    state: WebState,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Arc<ConsoleAuth>,
    resolved: Option<Resolved>,
    csrf: CsrfField,
    filter: ListFilter,
}

async fn render(
    ctx: &Ctx,
    notice: Option<String>,
    one_time_password: Option<String>,
    error: Option<String>,
    status: StatusCode,
) -> Response {
    let c = &ctx.console;
    let i18n = I18n::new(ctx.locale);
    let (users, error) = match c.list_users().await {
        Ok(u) => (u, error),
        Err(e) => (Vec::new(), error.or_else(|| Some(error_text(&i18n, &e)))),
    };
    let (oidc_users, mut error) = match c.list_oidc_users().await {
        Ok(u) => (u, error),
        Err(e) => (Vec::new(), error.or_else(|| Some(error_text(&i18n, &e)))),
    };
    let (mut bindings, bindings_error) = match c.store().list_role_bindings().await {
        Ok(b) => (b, None),
        Err(e) => (Vec::new(), Some(e.to_string())),
    };
    // Terminology-scope bindings (hm-0012) are listed with the others, under
    // the scope name.
    if let Some(store) = crate::terminology_console::scope_bindings()
        && let Ok(scoped) = store.list().await
    {
        bindings.extend(scoped.into_iter().map(|(subject, role)| RoleBinding {
            subject,
            endpoint: crate::terminology_console::TERMINOLOGY_SCOPE.to_string(),
            role,
        }));
    }
    // Binding targets: the endpoints that exist (names are what bindings
    // store), then the terminology scope when the section is installed.
    let mut binding_targets: Vec<helios_ui_chrome::ds::Opt> = ctx
        .state
        .manager
        .as_ref()
        .map(|m| {
            m.registry
                .snapshot()
                .endpoints()
                .iter()
                .map(|e| {
                    helios_ui_chrome::ds::Opt::new(
                        e.name(),
                        format!("{} ({})", e.spec.display_name, e.name()),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if crate::terminology_console::scope_bindings().is_some() {
        binding_targets.push(helios_ui_chrome::ds::Opt::new(
            crate::terminology_console::TERMINOLOGY_SCOPE,
            i18n.t("console-bindings-terminology"),
        ));
    }
    let mut binding_subjects: Vec<helios_ui_chrome::ds::Opt> = users
        .iter()
        .map(|u| {
            // The stored form of a local subject is lowercase.
            let subject = local_subject(&u.username);
            helios_ui_chrome::ds::Opt::new(subject.clone(), subject)
        })
        .collect();
    binding_subjects.extend(oidc_users.iter().map(|u| {
        let label = oidc_label(u);
        helios_ui_chrome::ds::Opt::new(u.subject(), label)
    }));
    let access_of = |subject: &str| -> Vec<(String, String)> {
        bindings
            .iter()
            .filter(|b| b.subject == subject)
            .map(|b| (b.endpoint.clone(), b.role.as_str().to_string()))
            .collect()
    };
    let current = ctx.resolved.as_ref().map(|r| r.key.clone());
    let sessions = match c.list_sessions().await {
        Ok(list) => list
            .into_iter()
            .map(|(key, s)| SessionRow {
                current: current.as_deref() == Some(key.as_str()),
                key,
                subject: s.subject,
                display: s.display_name,
                role: s.role.as_str(),
                via: via_label(s.via),
                client: s.client.unwrap_or_default(),
                last_seen: unix_text(s.last_seen_unix),
            })
            .collect(),
        Err(e) => {
            error = error.or_else(|| Some(error_text(&i18n, &e)));
            Vec::new()
        }
    };
    let f = ctx.filter.clone();
    let uq = f.uq.trim().to_lowercase();
    let fmt = |t: chrono::DateTime<chrono::Utc>| t.format("%Y-%m-%d %H:%M UTC").to_string();
    let now = chrono::Utc::now();
    let mut rows: Vec<UserRow> = users
        .into_iter()
        .map(|u| {
            let subject = local_subject(&u.username);
            UserRow {
                access: access_of(&subject),
                kind: "local",
                display: u.display_name.clone().unwrap_or_default(),
                email: u.email.clone().unwrap_or_default(),
                subject,
                role: u.role.as_str().into(),
                disabled: u.disabled,
                status: if u.disabled { "disabled" } else { "active" },
                expires: String::new(),
                revision: u.revision,
                last_login: u.last_login_at.map(fmt).unwrap_or_default(),
                id: u.id,
                username: u.username,
            }
        })
        .collect();
    rows.extend(oidc_users.into_iter().map(|u| {
        let subject = u.subject();
        UserRow {
            access: access_of(&subject),
            kind: "oidc",
            username: oidc_label(&u),
            display: u
                .issuer
                .as_deref()
                .map(|i| format!("{i} · {}", u.sub.as_deref().unwrap_or_default()))
                .unwrap_or_default(),
            email: u.email.clone().unwrap_or_default(),
            subject,
            role: u.role.map(|r| r.as_str().to_string()).unwrap_or_default(),
            disabled: u.disabled,
            status: if u.disabled {
                "disabled"
            } else if u.is_expired(now) {
                "expired"
            } else if u.is_pending() {
                "pending"
            } else {
                "active"
            },
            expires: u.pending_expires_at.map(fmt).unwrap_or_default(),
            revision: u.revision,
            last_login: u.last_login_at.map(fmt).unwrap_or_default(),
            id: u.id,
        }
    }));
    let users: Vec<UserRow> = rows
        .into_iter()
        .filter(|u| {
            uq.is_empty()
                || u.username.to_lowercase().contains(&uq)
                || u.display.to_lowercase().contains(&uq)
                || u.email.to_lowercase().contains(&uq)
                || u.subject.to_lowercase().contains(&uq)
        })
        .collect();
    let sq = f.sq.trim().to_lowercase();
    let sessions: Vec<SessionRow> = sessions
        .into_iter()
        .filter(|s| {
            sq.is_empty()
                || s.subject.to_lowercase().contains(&sq)
                || s.client.to_lowercase().contains(&sq)
        })
        .collect();
    let users_total = users.len();
    let sessions_total = sessions.len();
    let (users, uprev, unext) = page_of(users, f.up);
    let (sessions, sprev, snext) = page_of(sessions, f.sp);
    let up = f.up.unwrap_or(1);
    let sp = f.sp.unwrap_or(1);
    let users_prev = uprev.map(|p| f.href(p, sp)).unwrap_or_default();
    let users_next = unext.map(|p| f.href(p, sp)).unwrap_or_default();
    let sessions_prev = sprev.map(|p| f.href(up, p)).unwrap_or_default();
    let sessions_next = snext.map(|p| f.href(up, p)).unwrap_or_default();
    let page = UsersPage {
        filter: f,
        users_total,
        sessions_total,
        users_prev,
        users_next,
        sessions_prev,
        sessions_next,
        status: crate::current_status(&ctx.state, ctx.rv.0, &ctx.rt),
        i18n,
        active_page: "settings-users",
        csrf_html: ctx.csrf.html(),
        users,
        bindings,
        bindings_error,
        binding_targets,
        binding_subjects,
        sessions,
        local_mode: c.mode() == ConsoleAuthMode::Local,
        oidc_mode: c.mode() == ConsoleAuthMode::Oidc,
        can_edit: ctx
            .resolved
            .as_ref()
            .is_some_and(|r| r.principal.is_system_admin()),
        pending_days: c.options().oidc_pending_ttl.as_secs() / 86_400,
        min_password_length: c.settings().local.min_password_length,
        notice,
        one_time_password,
        error,
    };
    let mut response = crate::render(page);
    if response.status() == StatusCode::OK {
        *response.status_mut() = status;
    }
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

/// How an OIDC entry is named in lists: its display name, else its e-mail,
/// else its subject.
fn oidc_label(u: &OidcUser) -> String {
    u.display_name
        .clone()
        .filter(|d| !d.trim().is_empty())
        .or_else(|| u.email.clone())
        .unwrap_or_else(|| u.subject())
}

fn actor(ctx: &Ctx) -> String {
    ctx.resolved
        .as_ref()
        .map(|r| r.principal.subject.clone())
        .unwrap_or_else(|| "console".into())
}

macro_rules! ctx {
    ($state:ident, $locale:ident, $rv:ident, $rt:ident, $console:ident, $resolved:ident, $csrf:ident) => {{
        let Some(Extension(console)) = $console else {
            return crate::login::console_not_installed();
        };
        Ctx {
            state: $state,
            locale: $locale,
            rv: $rv,
            rt: $rt,
            console,
            resolved: $resolved.map(|r| r.0),
            csrf: $csrf,
            filter: ListFilter::default(),
        }
    }};
}

/// A role value the form should never send (a forged or stale form).
fn unknown_role() -> ConsoleError {
    ConsoleError::Invalid(vec![helios_admin_auth::console::settings::SettingsError {
        field: "role",
        message: "unknown role (system roles: user, auditor, system-admin)".into(),
    }])
}

fn form(body: &[u8]) -> HashMap<String, String> {
    form_urlencoded::parse(body).into_owned().collect()
}

async fn outcome(ctx: &Ctx, result: Result<String, ConsoleError>, otp: Option<String>) -> Response {
    let i18n = I18n::new(ctx.locale);
    match result {
        Ok(notice) => render(ctx, Some(i18n.t(&notice)), otp, None, StatusCode::OK).await,
        Err(e) => {
            let status = match e {
                ConsoleError::NotFound => StatusCode::NOT_FOUND,
                ConsoleError::Invalid(_) | ConsoleError::Policy(_) => {
                    StatusCode::UNPROCESSABLE_ENTITY
                }
                ConsoleError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::CONFLICT,
            };
            render(ctx, None, None, Some(error_text(&i18n, &e)), status).await
        }
    }
}

type Console = Option<Extension<Arc<ConsoleAuth>>>;
type MaybeResolved = Option<Extension<Resolved>>;

/// `GET /ui/settings/users`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    axum::extract::Query(filter): axum::extract::Query<ListFilter>,
) -> Response {
    let mut ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    ctx.filter = filter;
    render(&ctx, None, None, None, StatusCode::OK).await
}

/// `POST /ui/settings/users` — create an account.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let new = NewUser {
        username: f.get("username").cloned().unwrap_or_default(),
        display_name: f.get("displayName").cloned(),
        email: f.get("email").cloned(),
        role: match f.get("role") {
            // An unknown value is refused, not silently replaced.
            Some(r) => match SystemRole::parse(r) {
                Some(role) => Some(role),
                None => {
                    return outcome(&ctx, Err(unknown_role()), None).await;
                }
            },
            None => None,
        },
        password: f.get("password").cloned().filter(|p| !p.is_empty()),
    };
    match ctx.console.create_user(&actor(&ctx), new).await {
        Ok((_, otp)) => outcome(&ctx, Ok("console-users-created".into()), otp).await,
        Err(e) => outcome(&ctx, Err(e), None).await,
    }
}

/// `POST /ui/settings/users/{id}` — role and disabled flag.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let revision = f.get("revision").and_then(|r| r.parse().ok()).unwrap_or(0);
    let role = match f.get("role") {
        Some(r) => match SystemRole::parse(r) {
            Some(role) => Some(role),
            None => {
                return outcome(&ctx, Err(unknown_role()), None).await;
            }
        },
        None => None,
    };
    let patch = UserPatch {
        role,
        disabled: Some(f.get("disabled").is_some_and(|v| v == "true")),
        ..Default::default()
    };
    let result = ctx
        .console
        .update_user(&actor(&ctx), &id, patch, revision)
        .await
        .map(|_| "console-users-updated".to_string());
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/users/{id}/reset-password`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn reset_password(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(id): Path<String>,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    match ctx.console.reset_password(&actor(&ctx), &id).await {
        Ok(p) => outcome(&ctx, Ok("console-users-reset-done".into()), Some(p)).await,
        Err(e) => outcome(&ctx, Err(e), None).await,
    }
}

/// `POST /ui/settings/users/{id}/delete`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn delete(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(id): Path<String>,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    // The user's terminology-scope binding goes with the account.
    let username = ctx
        .console
        .list_users()
        .await
        .ok()
        .and_then(|users| users.into_iter().find(|u| u.id == id).map(|u| u.username));
    let result = ctx
        .console
        .delete_user(&actor(&ctx), &id)
        .await
        .map(|_| "console-users-deleted".to_string());
    if result.is_ok()
        && let (Some(store), Some(name)) = (crate::terminology_console::scope_bindings(), username)
        && let Err(e) = store.remove(&local_subject(&name)).await
    {
        tracing::warn!(error = %e, "removing the terminology binding of a deleted user failed");
    }
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/oidc-users` — pre-provision an OIDC user by e-mail
/// (form: `email`, `displayName`, `role`, `days`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_oidc(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let role = match f.get("role").filter(|r| !r.is_empty()) {
        Some(r) => match SystemRole::parse(r) {
            Some(role) => Some(role),
            None => return outcome(&ctx, Err(unknown_role()), None).await,
        },
        None => None,
    };
    let expires_in = match f.get("days").map(|d| d.trim()).filter(|d| !d.is_empty()) {
        None => None,
        Some(d) => match d.parse::<u64>().ok().filter(|d| (1..=3650).contains(d)) {
            Some(d) => Some(std::time::Duration::from_secs(d * 86_400)),
            None => {
                return outcome(
                    &ctx,
                    Err(ConsoleError::Invalid(vec![
                        helios_admin_auth::console::settings::SettingsError {
                            field: "days",
                            message: "1–3650 days".into(),
                        },
                    ])),
                    None,
                )
                .await;
            }
        },
    };
    let new = NewPendingOidcUser {
        email: f.get("email").cloned().unwrap_or_default(),
        display_name: f.get("displayName").cloned(),
        role,
        expires_in,
    };
    let result = ctx
        .console
        .create_pending_oidc_user(&actor(&ctx), new)
        .await
        .map(|_| "console-oidc-created".to_string());
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/oidc-users/{id}` — stored role and disabled flag.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn update_oidc(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let revision = f.get("revision").and_then(|r| r.parse().ok()).unwrap_or(0);
    let role = match f.get("role") {
        // Empty: none stored (the identity provider's mapping decides).
        Some(r) if r.is_empty() => Some(None),
        Some(r) => match SystemRole::parse(r) {
            Some(role) => Some(Some(role)),
            None => return outcome(&ctx, Err(unknown_role()), None).await,
        },
        None => None,
    };
    let patch = OidcUserPatch {
        role,
        disabled: Some(f.get("disabled").is_some_and(|v| v == "true")),
        ..Default::default()
    };
    let result = ctx
        .console
        .update_oidc_user(&actor(&ctx), &id, patch, revision)
        .await
        .map(|_| "console-users-updated".to_string());
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/oidc-users/{id}/delete` — the entry, its bindings
/// and its sessions.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn delete_oidc(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(id): Path<String>,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let result = ctx
        .console
        .delete_oidc_user(&actor(&ctx), &id)
        .await
        .map(|_| "console-users-deleted".to_string());
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/sessions/{key}/revoke`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn revoke_session(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    Path(key): Path<String>,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let result = ctx
        .console
        .revoke_session(&actor(&ctx), &key)
        .await
        .map(|_| "console-sessions-revoked".to_string());
    outcome(&ctx, result, None).await
}

/// `POST /ui/settings/bindings` (form: `subject`, `endpoint`, `role`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn bind(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let subject = normalized_subject(f.get("subject").map(String::as_str).unwrap_or_default());
    let endpoint = f
        .get("endpoint")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let Some(role) = f.get("role").and_then(|r| ConsoleRole::parse(r)) else {
        return outcome(&ctx, Err(ConsoleError::NotFound), None).await;
    };
    if endpoint == crate::terminology_console::TERMINOLOGY_SCOPE
        && let Some(store) = crate::terminology_console::scope_bindings()
    {
        if let Err(e) = ctx.console.check_binding_subject(&subject).await {
            return outcome(&ctx, Err(e.into()), None).await;
        }
        let result = match store.set(&subject, role, &actor(&ctx)).await {
            Ok(()) => {
                ctx.console
                    .scope_binding_changed(&actor(&ctx), &subject, &endpoint, Some(role))
                    .await;
                Ok("console-bindings-saved".to_string())
            }
            Err(e) => Err(ConsoleError::Unavailable(e)),
        };
        return outcome(&ctx, result, None).await;
    }
    let result = ctx
        .console
        .set_binding(&actor(&ctx), &subject, &endpoint, role)
        .await
        .map_err(ConsoleError::from)
        .map(|_| "console-bindings-saved".to_string());
    outcome(&ctx, result, None).await
}

/// A binding subject as stored: trimmed, and a local account's username
/// lowercased ([`local_subject`]), so `local:Alice` and `local:alice` are one
/// subject (sessions resolve bindings by the lowercase form).
fn normalized_subject(raw: &str) -> String {
    let raw = raw.trim();
    match raw.strip_prefix("local:") {
        Some(username) => local_subject(username),
        None => raw.to_string(),
    }
}

/// `POST /ui/settings/bindings/delete` (form: `subject`, `endpoint`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn unbind(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Console,
    resolved: MaybeResolved,
    csrf: CsrfField,
    body: axum::body::Bytes,
) -> Response {
    let ctx = ctx!(state, locale, rv, rt, console, resolved, csrf);
    let f = form(&body);
    let subject = normalized_subject(f.get("subject").map(String::as_str).unwrap_or_default());
    let endpoint = f
        .get("endpoint")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if endpoint == crate::terminology_console::TERMINOLOGY_SCOPE
        && let Some(store) = crate::terminology_console::scope_bindings()
    {
        let result = match store.remove(&subject).await {
            Ok(()) => {
                ctx.console
                    .scope_binding_changed(&actor(&ctx), &subject, &endpoint, None)
                    .await;
                Ok("console-bindings-saved".to_string())
            }
            Err(e) => Err(ConsoleError::Unavailable(e)),
        };
        return outcome(&ctx, result, None).await;
    }
    let result = ctx
        .console
        .remove_binding(&actor(&ctx), &subject, &endpoint)
        .await
        .map_err(ConsoleError::from)
        .map(|_| "console-bindings-saved".to_string());
    outcome(&ctx, result, None).await
}

#[cfg(test)]
mod tests {
    use super::normalized_subject;

    /// Bindings are stored under the lowercase local subject sessions
    /// resolve them by; other subjects are kept as given (trimmed).
    #[test]
    fn binding_subjects_are_normalized() {
        assert_eq!(normalized_subject(" local:Alice "), "local:alice");
        assert_eq!(normalized_subject("local:bob"), "local:bob");
        assert_eq!(
            normalized_subject("oidc:https://idp.example|Sub-1"),
            "oidc:https://idp.example|Sub-1"
        );
    }
}
