//! Settings → Users (`/ui/settings/users`, system-admin; package P3):
//! built-in accounts and their system role (`user`, `auditor`,
//! `system-admin`), the servers each user is assigned to with a server role
//! (`viewer`, `editor`, `admin`: role bindings), and live console sessions.
//! Every action goes through [`ConsoleAuth`] — the same rules as the admin
//! REST API (`/admin/console/users`, `/bindings`, `/sessions`) — and is
//! audited there.

use std::collections::HashMap;
use std::sync::Arc;

use askama::Template;
use axum::Extension;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use helios_admin_auth::console::{
    ConsoleAuth, ConsoleError, NewUser, Resolved, UserPatch, local_subject,
};
use helios_endpoints::console::{ConsoleAuthMode, ConsoleRole, RoleBinding, SystemRole};

use crate::account::{error_text, via_label};
use crate::csrf::CsrfField;
use crate::{I18n, RequestLocale, RequestTenant, RequestVersion, Status, WebState};

pub(crate) struct UserRow {
    pub(crate) id: String,
    pub(crate) username: String,
    pub(crate) display: String,
    pub(crate) role: String,
    pub(crate) disabled: bool,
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
    let (users, mut error) = match c.list_users().await {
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
    let binding_subjects: Vec<helios_ui_chrome::ds::Opt> = users
        .iter()
        .map(|u| {
            // The stored form of a local subject is lowercase.
            let subject = local_subject(&u.username);
            helios_ui_chrome::ds::Opt::new(subject.clone(), subject)
        })
        .collect();
    let access_of = |username: &str| -> Vec<(String, String)> {
        let subject = local_subject(username);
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
    let users: Vec<_> = users
        .into_iter()
        .filter(|u| {
            uq.is_empty()
                || u.username.to_lowercase().contains(&uq)
                || u.display_name
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&uq)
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
        users: users
            .into_iter()
            .map(|u| UserRow {
                access: access_of(&u.username),
                display: u.display_name.clone().unwrap_or_default(),
                role: u.role.as_str().into(),
                disabled: u.disabled,
                revision: u.revision,
                last_login: u
                    .last_login_at
                    .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
                    .unwrap_or_default(),
                id: u.id,
                username: u.username,
            })
            .collect(),
        bindings,
        bindings_error,
        binding_targets,
        binding_subjects,
        sessions,
        local_mode: c.mode() == ConsoleAuthMode::Local,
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
