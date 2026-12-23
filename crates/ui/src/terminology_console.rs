//! The Terminology section of the one console (unified-server design §7.1,
//! §9): the terminology console (`helios-hts-ui`) embedded at
//! `/ui/terminology`.
//!
//! * **One sign-in.** The section is a route of this router, so the console
//!   session gate (`login::require_session`) applies unchanged: the same
//!   `hfs_console` cookie, `/ui/login?next=…`, CSRF. The stand-alone HTS
//!   administrator sign-in is not involved.
//! * **One role table.** Every request is classified with
//!   [`helios_terminology::access::classify_console`] and compared with the
//!   requester's terminology role (max of the global role and a
//!   `terminology` binding); a refusal is the console's 403 panel inside
//!   the shell.
//! * **One shell.** Pages are rendered inside this crate's document shell
//!   ([`helios_ui_chrome::shell::HostFrame`]), so moving between FHIR and
//!   terminology pages keeps the sidebar.
//! * **Legacy URLs.** `/ui/hts/**` answers a permanent redirect
//!   ([`helios_terminology::routes::legacy_console_redirect`]).
//!
//! Where the pages get their data:
//!
//! * **Embedded terminology** (`HFS_TERMINOLOGY=embedded`): in-process, over
//!   the server's own `TerminologyService` and the admin router mounted at
//!   `/admin/terminology` ([`InProcessUpstream`]); the browser admin API
//!   (`/ui/terminology/api/admin/**`) is that same router, called with the
//!   signed-in console user (no proxy, no token).
//! * **Remote terminology** (`HFS_TERMINOLOGY_SERVER`): over HTTP, with
//!   `HFS_TERMINOLOGY_SERVER_TOKEN` as the administrator credential of the
//!   management pages; the browser admin API is proxied to that server's
//!   `/admin`.

use std::sync::{Arc, OnceLock};

use askama::Template;
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use helios_hts_ui::paths::{self, TerminologyPaths};
use helios_terminology::access::{TerminologyAction, classify_console, required_role};

pub use helios_hts_ui::in_process::InProcessUpstream;

use crate::{I18n, RequestLocale, RequestTenant, RequestVersion, Status, WebState, current_status};

/// What the server tells the console about its terminology service.
#[derive(Debug, Clone)]
pub struct TerminologyConsoleConfig {
    /// Base URL of the terminology server (`HFS_TERMINOLOGY_SERVER`).
    pub upstream_url: String,
    /// Administrator credential sent to its `/admin` API and imports
    /// (`HFS_TERMINOLOGY_SERVER_TOKEN`); without it the management pages
    /// are hidden.
    pub admin_token: Option<String>,
    /// FHIR release label shown on the terminology pages (`R4`, …).
    pub fhir_version: &'static str,
    /// Server version.
    pub version: &'static str,
    /// The server's embedded terminology service and admin router; when
    /// set, `upstream_url` and `admin_token` are not used.
    pub in_process: Option<InProcessUpstream>,
}

/// Terminology-scope role bindings (hm-0012, the U1 table
/// `hfs_console_scope_bindings(subject, scope, role)`): a role on the
/// Terminology section only. The effective terminology role is
/// max(global role, this binding). The server installs the store; without
/// one the section uses the global role.
#[async_trait::async_trait]
pub trait ScopeBindings: Send + Sync {
    /// The `terminology` binding of `subject` (`local:{user}`, `oidc:…`).
    async fn role(&self, subject: &str) -> Option<helios_endpoints::ConsoleRole>;
    /// Every `terminology` binding.
    async fn list(&self) -> Result<Vec<(String, helios_endpoints::ConsoleRole)>, String>;
    /// Creates or replaces the binding of `subject`.
    async fn set(
        &self,
        subject: &str,
        role: helios_endpoints::ConsoleRole,
        actor: &str,
    ) -> Result<(), String>;
    /// Removes every scope binding of `subject` (also when the user is deleted).
    async fn remove(&self, subject: &str) -> Result<(), String>;
}

static SCOPE_BINDINGS: OnceLock<Arc<dyn ScopeBindings>> = OnceLock::new();

/// Installs the terminology-scope binding store (once, at startup).
pub fn set_scope_bindings(store: Arc<dyn ScopeBindings>) -> bool {
    SCOPE_BINDINGS.set(store).is_ok()
}

/// The installed scope-binding store.
pub(crate) fn scope_bindings() -> Option<&'static Arc<dyn ScopeBindings>> {
    SCOPE_BINDINGS.get()
}

/// The binding scope name (also what the Users page's binding form takes
/// in its "endpoint" field for a terminology binding).
pub const TERMINOLOGY_SCOPE: &str = "terminology";

struct Installed {
    router: Router,
    admin: bool,
    /// The terminology service client the section's pages use; the global
    /// search reads code systems and value sets through it.
    upstream: helios_hts_ui::UpstreamClient,
}

static INSTALLED: OnceLock<Installed> = OnceLock::new();

/// Installs the Terminology section. Call once at startup, inside the
/// runtime (the home page's request-rate sampler is spawned here), before
/// the UI is mounted. Returns `false` when it was already installed.
pub fn install(config: TerminologyConsoleConfig) -> bool {
    if INSTALLED.get().is_some() {
        return false;
    }
    paths::configure(TerminologyPaths::EMBEDDED);
    if let Some(local) = config.in_process {
        let upstream = match helios_hts_ui::UpstreamClient::in_process(local.clone()) {
            Ok(client) => client,
            Err(err) => {
                tracing::error!(
                    ?err,
                    "terminology console: in-process client failed to build"
                );
                return false;
            }
        };
        let admin = local.has_admin();
        let state = Arc::new(helios_hts_ui::HtsUiState {
            fhir_version: config.fhir_version,
            version: config.version,
            upstream,
            bundled_data_bytes: None,
            metrics_ring: Default::default(),
        });
        helios_hts_ui::spawn_metrics_sampler(&state);
        let upstream = state.upstream.clone();
        let router = helios_hts_ui::embedded_router(state, local.admin_router());
        helios_hts_ui::register_nav(admin);
        return INSTALLED
            .set(Installed {
                router,
                admin,
                upstream,
            })
            .is_ok();
    }
    let upstream_url = config.upstream_url.trim_end_matches('/').to_string();
    let token = config
        .admin_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let upstream = match helios_hts_ui::UpstreamClient::new(upstream_url.clone()) {
        Ok(client) => match token
            .as_deref()
            .and_then(|t| HeaderValue::from_str(&format!("Bearer {t}")).ok())
        {
            Some(value) => client.with_admin_authorization(value),
            None => client,
        },
        Err(err) => {
            tracing::error!(?err, "terminology console: upstream client failed to build");
            return false;
        }
    };
    let state = Arc::new(helios_hts_ui::HtsUiState {
        fhir_version: config.fhir_version,
        version: config.version,
        upstream,
        bundled_data_bytes: None,
        metrics_ring: Default::default(),
    });
    helios_hts_ui::spawn_metrics_sampler(&state);
    let admin = token.is_some();
    let proxy = token.map(|token| {
        let target = Arc::new(AdminProxy {
            base: format!("{upstream_url}/admin"),
            token,
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(600))
                .build()
                .unwrap_or_default(),
        });
        Router::new().fallback(any(admin_proxy)).with_state(target)
    });
    let upstream = state.upstream.clone();
    let router = helios_hts_ui::embedded_router(state, proxy);
    helios_hts_ui::register_nav(admin);
    INSTALLED
        .set(Installed {
            router,
            admin,
            upstream,
        })
        .is_ok()
}

/// The terminology service client, when the section is installed.
pub(crate) fn upstream() -> Option<&'static helios_hts_ui::UpstreamClient> {
    INSTALLED.get().map(|i| &i.upstream)
}

/// Whether the section is installed.
pub(crate) fn installed() -> bool {
    INSTALLED.get().is_some()
}

/// The nav key component for the section (its entries depend on it).
pub(crate) fn nav_key_extra() -> &'static str {
    match INSTALLED.get() {
        Some(i) if i.admin => "tx+",
        Some(_) => "tx",
        None => "",
    }
}

/// The section's routes on the UI router, and the legacy redirects.
pub(crate) fn routes() -> Router<WebState> {
    let mut router = Router::new()
        .route("/ui/hts", any(legacy_redirect))
        .route("/ui/hts/", any(legacy_redirect))
        .route("/ui/hts/{*rest}", any(legacy_redirect));
    if installed() {
        router = router
            .route("/ui/terminology", any(section))
            .route("/ui/terminology/", any(section))
            .route("/ui/terminology/{*rest}", any(section));
    }
    router
}

/// `/ui/hts/**` → `/ui/terminology/**`: 301 for GET/HEAD, 308 otherwise.
async fn legacy_redirect(request: Request) -> Response {
    let pq = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_default();
    let Some(target) = helios_terminology::routes::legacy_console_redirect(&pq) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let status = if matches!(*request.method(), Method::GET | Method::HEAD) {
        StatusCode::MOVED_PERMANENTLY
    } else {
        StatusCode::PERMANENT_REDIRECT
    };
    let mut response = status.into_response();
    if let Ok(v) = HeaderValue::from_str(&target) {
        response.headers_mut().insert(header::LOCATION, v);
    }
    // A stale stand-alone session cookie is useless here; drop it.
    response.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_static("hts_admin=; Path=/ui/hts; Max-Age=0; HttpOnly; SameSite=Lax"),
    );
    response
}

/// The host shell around a terminology page: this crate's layout rendered
/// with the five slot markers.
#[derive(Template)]
#[template(path = "pages/shell-frame.html")]
pub(crate) struct ShellFrame {
    pub(crate) status: Status,
    pub(crate) i18n: I18n,
    pub(crate) active_page: &'static str,
    /// Whether the section's route tabs show: on its top-level pages only,
    /// not on a detail page (a code system, a job), which has a back link.
    pub(crate) show_tabs: bool,
}

impl ShellFrame {
    fn slot_title(&self) -> &'static str {
        helios_ui_chrome::shell::SLOT_TITLE
    }
    fn slot_body(&self) -> &'static str {
        helios_ui_chrome::shell::SLOT_BODY_CLASS
    }
    fn slot_main(&self) -> &'static str {
        helios_ui_chrome::shell::SLOT_CONTENT_CLASS
    }
    fn slot_content(&self) -> &'static str {
        helios_ui_chrome::shell::SLOT_CONTENT
    }
    fn slot_page_head(&self) -> &'static str {
        helios_ui_chrome::shell::SLOT_PAGE_HEAD
    }
}

/// The 403 panel inside the shell (§9.4 item 10).
#[derive(Template)]
#[template(path = "pages/terminology-denied.html")]
struct DeniedPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    need: &'static str,
    have: &'static str,
}

/// The canonical address of the inventory alias
/// `/ui/terminology/terminology[/…]`: `/ui/terminology/manage[/…]`, query kept.
fn inventory_alias(path: &str, query: Option<&str>) -> Option<String> {
    let tail = path.strip_prefix("/ui/terminology/terminology")?;
    if !(tail.is_empty() || tail.starts_with('/')) {
        return None;
    }
    Some(match query {
        Some(q) => format!("/ui/terminology/manage{tail}?{q}"),
        None => format!("/ui/terminology/manage{tail}"),
    })
}

/// The sidebar entry a terminology path belongs to.
pub(crate) fn active_page(path: &str) -> &'static str {
    let rest = path
        .strip_prefix(TerminologyPaths::EMBEDDED.ui)
        .unwrap_or("")
        .trim_start_matches('/');
    match rest.split('/').next().unwrap_or("") {
        "" => "tx-home",
        "code-systems" | "concepts" | "explore" => "tx-code-systems",
        "value-sets" => "tx-value-sets",
        "concept-maps" => "tx-concept-maps",
        "manage" => "tx-manage",
        "import" => "tx-import",
        "jobs" => "tx-jobs",
        "capability-statement" => "tx-capability",
        _ => "",
    }
}

/// A terminology section's top-level page (`/ui/terminology/code-systems`),
/// as opposed to a detail page under it (`…/code-systems/{id}`, `explore`).
pub(crate) fn is_section_page(path: &str) -> bool {
    let rest = path
        .strip_prefix(TerminologyPaths::EMBEDDED.ui)
        .unwrap_or("")
        .trim_matches('/');
    !rest.contains('/') && !matches!(rest, "explore" | "concepts")
}

fn role_str(role: helios_endpoints::ConsoleRole) -> &'static str {
    role.as_str()
}

/// Every `/ui/terminology/**` request.
async fn section(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    request: Request,
) -> Response {
    let Some(installed) = INSTALLED.get() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = request.uri().path().to_string();
    // `/ui/terminology/terminology[/…]` (the router's own name for the
    // inventory) is reachable but not canonical: it named no sidebar entry.
    // Send it to `/ui/terminology/manage[/…]` for good, query kept.
    if request.method() == Method::GET
        && let Some(target) = inventory_alias(&path, request.uri().query())
    {
        return (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, target)]).into_response();
    }
    let i18n = I18n::new(locale);
    let active = active_page(&path);
    // No terminology role at all (a `user` without a terminology binding):
    // nothing in the section, whatever the page.
    let Some(have) = rt.nav.roles.terminology else {
        let page = DeniedPage {
            status: current_status(&state, rv.0, &rt),
            i18n,
            active_page: active,
            need: role_str(helios_endpoints::ConsoleRole::Viewer),
            have: "-",
        };
        let mut response = crate::render(page);
        *response.status_mut() = StatusCode::FORBIDDEN;
        return response;
    };
    // The browser admin API (uploads, job progress) is an import tool.
    let classified = if path.starts_with("/ui/terminology/api/") {
        Some(TerminologyAction::Import)
    } else {
        classify_console(request.method(), &path)
    };
    if let Some(action) = classified {
        let need = required_role(action);
        let admin_page = matches!(
            action,
            TerminologyAction::Import
                | TerminologyAction::Maintain
                | TerminologyAction::ViewOperations
        );
        if have < need || (admin_page && !installed.admin) {
            let page = DeniedPage {
                status: current_status(&state, rv.0, &rt),
                i18n,
                active_page: active,
                need: role_str(need),
                have: role_str(have),
            };
            let mut response = crate::render(page);
            *response.status_mut() = if admin_page && !installed.admin && have >= need {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::FORBIDDEN
            };
            return response;
        }
    }
    // The host shell, rendered once for this request.
    let frame = ShellFrame {
        status: current_status(&state, rv.0, &rt),
        i18n,
        active_page: active,
        show_tabs: is_section_page(&path),
    };
    let frame = match frame.render() {
        Ok(html) => helios_ui_chrome::shell::HostFrame::from_rendered(&html)
            .map(|frame| frame.with_back_href(rt.return_to.clone())),
        Err(err) => {
            tracing::error!(?err, "terminology console: shell frame failed to render");
            None
        }
    };
    let Some(frame) = frame else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "shell frame").into_response();
    };
    let principal_subject = request
        .extensions()
        .get::<helios_endpoints::ConsolePrincipal>()
        .map(|p| p.subject.clone());
    let (mut parts, body) = request.into_parts();
    let Some(internal) = paths::internal_path(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let pq = match parts.uri.query() {
        Some(q) => format!("{internal}?{q}"),
        None => internal,
    };
    parts.uri = match pq.parse() {
        Ok(uri) => uri,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    // A fresh request: the host's extensions (its matched path parameters
    // above all) must not reach the embedded router, whose own routes
    // extract theirs. It needs only the method, URI, headers and body.
    let mut forwarded = Request::new(body);
    *forwarded.method_mut() = parts.method;
    *forwarded.uri_mut() = parts.uri;
    *forwarded.version_mut() = parts.version;
    *forwarded.headers_mut() = parts.headers;
    let request = forwarded;
    let router = installed.router.clone();
    // Who acts, for in-process terminology calls (write guard, audit).
    let user = principal_subject
        .or_else(|| rt.admin_user.as_ref().map(|_| "admin".to_string()))
        .or_else(|| rt.signed_in.as_ref().map(|p| format!("oidc:{}", p.subject)))
        .unwrap_or_else(|| "anonymous".to_string());
    helios_ui_chrome::shell::scope_host_frame(
        Arc::new(frame),
        helios_hts_ui::in_process::scope_caller(user, have, async move {
            match tower::ServiceExt::oneshot(router, request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }),
    )
    .await
}

struct AdminProxy {
    base: String,
    token: String,
    client: reqwest::Client,
}

/// `/ui/terminology/api/admin/**` → `{terminology server}/admin/**`, with
/// the administrator credential. The console guard and the role check of
/// [`section`] (Import / ViewOperations: admin) already ran.
async fn admin_proxy(State(proxy): State<Arc<AdminProxy>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let tail = parts.uri.path();
    let url = match parts.uri.query() {
        Some(q) => format!("{}{tail}?{q}", proxy.base),
        None => format!("{}{tail}", proxy.base),
    };
    let bytes = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(b) => b,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let method = reqwest::Method::from_bytes(parts.method.as_str().as_bytes())
        .unwrap_or(reqwest::Method::GET);
    let mut outbound = proxy
        .client
        .request(method, &url)
        .bearer_auth(&proxy.token)
        .body(bytes);
    for name in [header::CONTENT_TYPE, header::ACCEPT, header::CONTENT_RANGE] {
        if let Some(v) = parts.headers.get(&name)
            && let Ok(v) = v.to_str()
        {
            outbound = outbound.header(name.as_str(), v);
        }
    }
    for name in [
        "upload-offset",
        "upload-length",
        "x-upload-name",
        "x-forwarded-for",
    ] {
        if let Some(v) = parts.headers.get(name)
            && let Ok(v) = v.to_str()
        {
            outbound = outbound.header(name, v);
        }
    }
    match outbound.send().await {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let body = resp.bytes().await.unwrap_or_default();
            let mut response = Response::new(Body::from(body));
            *response.status_mut() = status;
            if let Some(ct) = content_type.and_then(|c| HeaderValue::from_str(&c).ok()) {
                response.headers_mut().insert(header::CONTENT_TYPE, ct);
            }
            response
        }
        Err(err) => {
            tracing::warn!(error = %err, "terminology admin proxy failed");
            (StatusCode::BAD_GATEWAY, "terminology server unreachable").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn redirect(method: Method, uri: &str) -> (StatusCode, String) {
        let app: Router = Router::new()
            .route("/ui/hts/{*rest}", any(legacy_redirect))
            .route("/ui/hts", any(legacy_redirect));
        let response = tower::ServiceExt::oneshot(
            app,
            Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        let location = response
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        (response.status(), location)
    }

    #[test]
    fn the_inventory_alias_redirects_to_manage() {
        assert_eq!(
            inventory_alias("/ui/terminology/terminology", Some("q=a")).as_deref(),
            Some("/ui/terminology/manage?q=a")
        );
        assert_eq!(
            inventory_alias("/ui/terminology/terminology/delete", None).as_deref(),
            Some("/ui/terminology/manage/delete")
        );
        assert_eq!(inventory_alias("/ui/terminology/terminologyx", None), None);
        assert_eq!(inventory_alias("/ui/terminology/manage", None), None);
    }

    #[tokio::test]
    async fn legacy_console_urls_redirect_permanently_with_their_query() {
        assert_eq!(
            redirect(Method::GET, "/ui/hts").await,
            (StatusCode::MOVED_PERMANENTLY, "/ui/terminology".into())
        );
        assert_eq!(
            redirect(Method::GET, "/ui/hts/code-systems?sort=name").await,
            (
                StatusCode::MOVED_PERMANENTLY,
                "/ui/terminology/code-systems?sort=name".into()
            )
        );
        assert_eq!(
            redirect(Method::GET, "/ui/hts/terminology?populated=true").await,
            (
                StatusCode::MOVED_PERMANENTLY,
                "/ui/terminology/manage?populated=true".into()
            )
        );
        assert_eq!(
            redirect(Method::POST, "/ui/hts/import").await,
            (
                StatusCode::PERMANENT_REDIRECT,
                "/ui/terminology/import".into()
            )
        );
    }

    #[test]
    fn active_page_follows_the_path() {
        assert_eq!(active_page("/ui/terminology"), "tx-home");
        assert_eq!(active_page("/ui/terminology/value-sets/x"), "tx-value-sets");
        assert_eq!(active_page("/ui/terminology/concepts"), "tx-code-systems");
        assert!(is_section_page("/ui/terminology/code-systems"));
        assert!(is_section_page("/ui/terminology"));
        assert!(!is_section_page("/ui/terminology/code-systems/cvx/lookup"));
        assert!(!is_section_page("/ui/terminology/explore"));
        assert_eq!(active_page("/ui/terminology/explore"), "tx-code-systems");
        assert_eq!(active_page("/ui/terminology/manage/delete"), "tx-manage");
    }
}
