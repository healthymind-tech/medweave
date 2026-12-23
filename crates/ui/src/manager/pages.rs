//! Handlers of the manager pages. Thin: read through the backend, shape view
//! models ([`super::view`]), render a template.

use std::sync::Arc;

use askama::Template;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Router, routing::get, routing::post};
use chrono::Utc;
use helios_endpoints::{
    Actor, AuthMode, ConsolePrincipal, ConsoleRole, Endpoint, EndpointAuth, EndpointSpec,
    EndpointStatus, FhirRelease, ManagedBy,
};
use serde::Deserialize;

use super::backend::{BackendError, HealthState, ManagerBackend, ServerHealth, SyncJobView};
use super::forms::{self, FieldErrors, Form, NewEndpoint, Section, release_label};
use super::view::{
    self, Badge, DiffRow, EndpointCard, EnvDefaults, SyncRow, auth_mode_value,
    terminology_validation_value, validation_mode_value,
};
use super::{EndpointScope, ManagerRuntime};
use crate::i18n::{I18n, RequestLocale};
use crate::{RequestTenant, RequestVersion, Status, WebState, current_status, render};

/// The manager's routes (registered only with a runtime installed).
pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/ui", get(overview))
        .route("/ui/endpoints/new", get(new_page))
        .route("/ui/endpoints", post(create))
        .route("/ui/endpoints/check", get(check_name))
        .route("/ui/endpoints/preview", post(preview_new))
        .route("/ui/e/{ep}", get(home))
        // GET: a typed or bookmarked address lands on the endpoint home (the
        // status switch is a form there), not a bare 405.
        .route("/ui/e/{ep}/status", get(to_data).post(set_status))
        .route("/ui/e/{ep}/duplicate", get(duplicate_page).post(duplicate))
        .route("/ui/e/{ep}/sync", get(sync_page))
        .route("/ui/e/{ep}/audit", get(audit_page))
        .route("/ui/admin-log", get(admin_log_page))
        .route("/ui/e/{ep}/history", get(history_page))
        .route("/ui/e/{ep}/subscriptions", get(to_data))
        .route("/ui/e/{ep}/bulk", get(to_data))
        .route("/ui/e/{ep}/{section}/preview", post(preview_section))
        .route("/ui/e/{ep}/{section}", get(section_page).post(save_section))
        .route("/ui/about", get(about))
        .merge(super::lifecycle::routes())
}

// ---------------------------------------------------------------------------
// Shared context
// ---------------------------------------------------------------------------

fn runtime(state: &WebState) -> &Arc<ManagerRuntime> {
    state
        .manager
        .as_ref()
        .expect("manager routes are only registered with a runtime")
}

fn env_defaults() -> EnvDefaults {
    EnvDefaults::from_env()
}

/// Who is acting, for revisions and audit.
pub(super) fn actor(rt: &RequestTenant, principal: Option<&ConsolePrincipal>) -> Actor {
    if let Some(p) = principal {
        return Actor {
            subject: p.subject.clone(),
            display: Some(p.display_name.clone()),
            via: "console-session".into(),
        };
    }
    if let Some(user) = &rt.admin_user {
        return Actor {
            subject: "admin".into(),
            display: Some(user.clone()),
            via: "admin-password".into(),
        };
    }
    if let Some(s) = &rt.signed_in {
        return Actor {
            subject: format!("oidc:{}", s.subject),
            display: Some(s.display().to_string()),
            via: "console-session".into(),
        };
    }
    Actor {
        subject: "anonymous".into(),
        display: None,
        via: "console-session".into(),
    }
}

/// The header every endpoint page shows.
#[derive(Debug, Clone)]
pub(crate) struct EpHeader {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub base_url: String,
    pub fhir_version: &'static str,
    pub status: Badge,
    pub auth: Badge,
    pub validation: Badge,
    pub is_default: bool,
    pub env_managed: bool,
    pub enabled: bool,
    pub revision: u64,
    pub tenant: String,
    pub updated: String,
    pub updated_by: String,
    /// The immutable group code (identity-provider groups refer to it).
    pub code: String,
    /// The FHIR API checks no credential (auth `off`, or inherited while
    /// the server's auth is off): console roles do not protect it.
    pub auth_off: bool,
    /// The FHIR API reads anonymously (auth `write-protect`, set or
    /// inherited): console roles do not protect its data from being read.
    pub reads_open: bool,
    /// The requester administers the server: duplicate and delete are
    /// offered (a server admin manages the endpoint, never creates or
    /// deletes one).
    pub system_admin: bool,
}

impl EpHeader {
    pub(super) fn new(e: &Endpoint, server_base: &str, env: &EnvDefaults) -> Self {
        Self {
            code: e.code().to_string(),
            auth_off: e.spec.auth.as_ref().map_or(env.auth_mode, |a| a.mode) == AuthMode::Off,
            reads_open: e.spec.auth.as_ref().map_or(env.auth_mode, |a| a.mode)
                == AuthMode::WriteProtect,
            system_admin: false,
            name: e.name().to_string(),
            display_name: e.spec.display_name.clone(),
            description: e.spec.description.clone().unwrap_or_default(),
            base_url: e.public_base(server_base),
            fhir_version: release_label(e.spec.fhir_version),
            status: view::status_badge(e.spec.status),
            auth: view::auth_badge(e.spec.auth.as_ref(), env),
            validation: view::validation_badge(e.spec.validation.as_ref(), env),
            is_default: e.spec.is_default(),
            env_managed: e.spec.managed_by == ManagedBy::Env,
            enabled: e.spec.status == EndpointStatus::Enabled,
            revision: e.revision,
            tenant: e.tenant_id().to_string(),
            updated: e.updated_at.format("%Y-%m-%d %H:%M UTC").to_string(),
            updated_by: e.updated_by.clone().unwrap_or_default(),
        }
    }
}

/// Per-request bits every manager page needs.
pub(super) struct Ctx {
    pub(super) status: Status,
    pub(super) i18n: I18n,
    pub(super) role: ConsoleRole,
    /// The requester administers the server (system-admin, or the
    /// administrator without console sign-in).
    pub(super) system_admin: bool,
    /// The endpoints the requester may see (`None`: all).
    pub(super) visible: Option<std::collections::BTreeSet<String>>,
    pub(super) runtime: Arc<ManagerRuntime>,
    pub(super) env: EnvDefaults,
    pub(super) server_base: String,
}

pub(super) fn ctx(
    state: &WebState,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: &RequestTenant,
) -> Ctx {
    Ctx {
        status: current_status(state, rv.0, rt),
        i18n: I18n::new(locale),
        role: rt.role,
        system_admin: rt.nav.roles.system == helios_endpoints::SystemRole::SystemAdmin,
        visible: rt.nav.visible.clone(),
        runtime: runtime(state).clone(),
        env: env_defaults(),
        server_base: state.public_base_url.clone(),
    }
}

impl Ctx {
    /// Admin on the endpoint in scope (its settings, status, packages).
    pub(super) fn can_admin(&self) -> bool {
        self.role >= ConsoleRole::Admin && self.runtime.backend.writable()
    }

    /// Server administration: create, duplicate and delete endpoints,
    /// provisioning actions, leftover data.
    pub(super) fn can_admin_server(&self) -> bool {
        self.system_admin && self.runtime.backend.writable()
    }

    /// Whether the requester may know endpoint `name` exists.
    pub(super) fn sees(&self, name: &str) -> bool {
        self.visible.as_ref().is_none_or(|v| v.contains(name))
    }

    /// Whether the requester may know every endpoint.
    pub(super) fn sees_all(&self) -> bool {
        self.visible.is_none()
    }

    /// [`view::sync_rows`] with the endpoints this requester cannot see
    /// left unnamed (a sync job names both of its ends).
    pub(super) fn sync_rows(
        &self,
        name: &str,
        jobs: &[super::backend::SyncJobView],
    ) -> Vec<view::SyncRow> {
        let mut rows = view::sync_rows(name, jobs);
        if self.sees_all() {
            return rows;
        }
        let hidden = |peer: &helios_endpoints::sync::SyncPeer| matches!(peer, helios_endpoints::sync::SyncPeer::Endpoint { name } if !self.sees(name));
        for row in &mut rows {
            if let Some(j) = jobs.iter().find(|j| j.job.id == row.id) {
                if hidden(&j.job.spec.source) {
                    row.source = self.i18n.t("mgr-hidden-endpoint");
                }
                if hidden(&j.job.spec.target) {
                    row.target = self.i18n.t("mgr-hidden-endpoint");
                }
            }
        }
        rows
    }

    /// [`forms::notices`] without the names of endpoints this requester
    /// cannot see (the shared-audience warning then names none).
    pub(super) fn notices(&self, notices: Vec<forms::Notice>) -> Vec<forms::Notice> {
        notices
            .into_iter()
            .map(|mut n| {
                if !n.other.is_empty() && !self.sees(&n.other) {
                    n.other = String::new();
                    if n.key == "mgr-warn-shared-audience-named" {
                        n.key = "mgr-warn-shared-audience";
                    }
                }
                n
            })
            .collect()
    }

    /// The endpoint head, with what this requester may do.
    pub(super) fn head(&self, e: &Endpoint) -> EpHeader {
        EpHeader {
            system_admin: self.can_admin_server(),
            ..EpHeader::new(e, &self.server_base, &self.env)
        }
    }
}

/// The error page of the manager (404 endpoint, 403 role, 503 backend).
#[derive(Template)]
#[template(path = "pages/manager/error.html")]
struct ErrorPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    code: u16,
    title_key: &'static str,
    text_key: &'static str,
    detail: String,
    back_href: String,
    back_key: &'static str,
}

fn error_page(
    c: Ctx,
    code: StatusCode,
    title_key: &'static str,
    text_key: &'static str,
    detail: String,
) -> Response {
    let mut response = render(ErrorPage {
        status: c.status,
        i18n: c.i18n,
        active_page: "",
        code: code.as_u16(),
        title_key,
        text_key,
        detail,
        back_href: "/ui".into(),
        back_key: "mgr-back-overview",
    });
    *response.status_mut() = code;
    response
}

pub(super) fn forbidden(c: Ctx) -> Response {
    error_page(
        c,
        StatusCode::FORBIDDEN,
        "mgr-error-forbidden-title",
        "mgr-error-forbidden-text",
        String::new(),
    )
}

pub(super) fn unavailable(c: Ctx, e: &BackendError) -> Response {
    error_page(
        c,
        StatusCode::SERVICE_UNAVAILABLE,
        "mgr-error-unavailable-title",
        "mgr-error-unavailable-text",
        format!("{e:?}"),
    )
}

fn not_found(c: Ctx) -> Response {
    error_page(
        c,
        StatusCode::NOT_FOUND,
        "mgr-error-endpoint-title",
        "mgr-error-endpoint-text",
        String::new(),
    )
}

/// Loads the endpoint of `/ui/e/{ep}`, or the error response.
#[allow(clippy::result_large_err)]
pub(super) async fn load(c: Ctx, name: &str) -> Result<(Ctx, Endpoint), Response> {
    match c.runtime.backend.get(name).await {
        Ok(Some(e)) => Ok((c, e)),
        Ok(None) => Err(not_found(c)),
        Err(e) => Err(unavailable(c, &e)),
    }
}

// ---------------------------------------------------------------------------
// Overview
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
pub(crate) struct OverviewQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    created: Option<String>,
    #[serde(default)]
    changed: Option<String>,
    #[serde(default)]
    deleted: Option<String>,
    #[serde(default)]
    enabled: Option<String>,
    #[serde(default)]
    disabled: Option<String>,
    #[serde(default)]
    tenant: Option<String>,
    /// Resources purged with the deleted endpoint.
    #[serde(default)]
    purged: Option<u64>,
    /// Leftover data of this tenant was purged (`count` resources).
    #[serde(default)]
    leftover_purged: Option<String>,
    #[serde(default)]
    count: Option<u64>,
    /// Purging this tenant's leftover data failed.
    #[serde(default)]
    leftover_failed: Option<String>,
}

/// One tile of the health strip.
pub(crate) struct HealthTile {
    pub label_key: &'static str,
    pub value: String,
    pub value_key: &'static str,
    pub tone: &'static str,
}

fn health_tiles(h: &ServerHealth) -> Vec<HealthTile> {
    let state = |s: HealthState| -> (&'static str, &'static str) {
        match s {
            HealthState::Ok => ("ok", "mgr-health-ok"),
            HealthState::Degraded => ("warn", "mgr-health-degraded"),
            HealthState::Down => ("danger", "mgr-health-down"),
            HealthState::Unknown => ("muted", "mgr-health-unknown"),
        }
    };
    let (db_tone, db_key) = state(h.database);
    let (tx_tone, tx_key) = state(h.terminology);
    vec![
        HealthTile {
            label_key: "mgr-health-database",
            value: h
                .database_latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_default(),
            value_key: db_key,
            tone: db_tone,
        },
        HealthTile {
            label_key: "mgr-health-terminology",
            value: String::new(),
            value_key: tx_key,
            tone: tx_tone,
        },
        HealthTile {
            label_key: "mgr-health-instances",
            value: h.instances.map(|n| n.to_string()).unwrap_or_default(),
            value_key: if h.instances.is_some() {
                ""
            } else {
                "mgr-health-unknown"
            },
            tone: if h.instances.is_some() { "ok" } else { "muted" },
        },
        HealthTile {
            label_key: "mgr-health-keyring",
            value: String::new(),
            value_key: if h.key_ring {
                "mgr-health-keyring-set"
            } else {
                "mgr-health-keyring-unset"
            },
            tone: if h.key_ring { "ok" } else { "warn" },
        },
        HealthTile {
            label_key: "mgr-health-console",
            value: String::new(),
            value_key: match h.console_mode {
                helios_endpoints::ConsoleAuthMode::None => "mgr-console-none",
                helios_endpoints::ConsoleAuthMode::Oidc => "mgr-console-oidc",
                helios_endpoints::ConsoleAuthMode::Local => "mgr-console-local",
            },
            tone: "info",
        },
    ]
}

#[derive(Template)]
#[template(path = "pages/manager/overview.html")]
struct OverviewPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    cards: Vec<EndpointCard>,
    shown: usize,
    total: usize,
    enabled: usize,
    disabled: usize,
    q: String,
    status_filter: String,
    health: Vec<HealthTile>,
    can_admin: bool,
    flash_key: &'static str,
    flash_arg: String,
    flash_tenant: String,
    flash_count: String,
    flash_error: String,
    leftovers: Vec<super::lifecycle::LeftoverRow>,
}

impl OverviewPage {
    /// A health fact's value: its word and/or figure ("OK 3 ms").
    fn tile_value(&self, tile: &HealthTile) -> String {
        let word = if tile.value_key.is_empty() {
            String::new()
        } else {
            self.i18n.t(tile.value_key)
        };
        match (word.is_empty(), tile.value.is_empty()) {
            (false, false) => format!("{word} {}", tile.value),
            (true, _) => tile.value.clone(),
            (false, true) => word,
        }
    }

    /// All / Enabled / Disabled, keeping the search term.
    fn status_tabs(&self) -> Vec<helios_ui_chrome::ds::Tab> {
        let q: String = form_urlencoded::byte_serialize(self.q.as_bytes()).collect();
        let f = self.status_filter.as_str();
        vec![
            helios_ui_chrome::ds::Tab::new(format!("/ui?q={q}"), self.i18n.t("mgr-filter-all"))
                .current(f.is_empty() || f == "all")
                .count(self.total.to_string()),
            helios_ui_chrome::ds::Tab::new(
                format!("/ui?status=enabled&q={q}"),
                self.i18n.t("mgr-status-enabled"),
            )
            .current(f == "enabled")
            .count(self.enabled.to_string()),
            helios_ui_chrome::ds::Tab::new(
                format!("/ui?status=disabled&q={q}"),
                self.i18n.t("mgr-status-disabled"),
            )
            .current(f == "disabled")
            .count(self.disabled.to_string()),
        ]
    }

    /// The card's second line: the path, or "Default endpoint".
    fn card_sub(&self, card: &EndpointCard) -> String {
        if card.is_default {
            self.i18n.t("mgr-default-endpoint")
        } else {
            format!("/{}", card.name)
        }
    }

    fn opt_num(&self, n: &Option<u64>) -> String {
        n.map(|n| self.i18n.num(n)).unwrap_or_else(|| "—".into())
    }

    fn card_types(&self, card: &EndpointCard) -> String {
        self.opt_num(&card.types.map(|t| t as u64))
    }

    fn rpm(&self, card: &EndpointCard) -> String {
        card.stats
            .as_ref()
            .and_then(|s| s.requests_per_minute)
            .map(|r| self.i18n.dec(r, 1))
            .unwrap_or_else(|| "—".into())
    }

    fn card_last_write(&self, card: &EndpointCard) -> String {
        card.last_write.clone().unwrap_or_else(|| "—".into())
    }
}

/// Resource totals of a tenant from the dashboard provider, when known.
async fn counts(tenant: String) -> Option<(u64, usize)> {
    let snap = helios_observability::dashboard::snapshot(
        helios_observability::dashboard::DashboardWindow::default(),
        &tenant,
        &[],
        false,
    )
    .await?;
    snap.figures
        .is_known()
        .then_some((snap.total_resources, snap.distinct_types))
}

pub(crate) async fn overview(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Query(q): Query<OverviewQuery>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let backend = c.runtime.backend.clone();
    let all = match backend.list().await {
        Ok(list) => list,
        Err(e) => return unavailable(c, &e),
    };
    // Sync state names both ends of a job: worked out on every endpoint,
    // shown on the visible ones only.
    let jobs = view::actionable_jobs(sync_jobs_of(&backend).await.unwrap_or_default(), &all);
    // Only the endpoints this requester holds a role on; the others do not
    // exist for them (no card, no count, no health figure about them).
    let endpoints: Vec<Endpoint> = all.into_iter().filter(|e| c.sees(e.name())).collect();
    // Server health (database, terminology, instances, key ring, console)
    // is platform information: auditors and system-admins only.
    let health = if c.sees_all() {
        health_tiles(&backend.health().await)
    } else {
        Vec::new()
    };
    // Counts and stats for every endpoint concurrently: one slow tenant must
    // not serialize the page.
    let mut tasks = Vec::with_capacity(endpoints.len());
    for e in &endpoints {
        let tenant = e.tenant_id().to_string();
        let name = e.name().to_string();
        let backend = backend.clone();
        tasks.push(tokio::spawn(async move {
            let (c, s) = futures_lite::future::zip(counts(tenant), backend.stats(&name)).await;
            (c, s)
        }));
    }
    let now = Utc::now();
    let mut cards = Vec::with_capacity(endpoints.len());
    for (e, task) in endpoints.iter().zip(tasks) {
        let (counts, stats) = task.await.unwrap_or((None, None));
        let mut card = EndpointCard::new(e, &c.server_base, &c.env, counts, stats, &jobs, now);
        if e.spec.status == EndpointStatus::Provisioning {
            card.provisioning =
                super::provisioning::view_of(e.name(), "card", c.can_admin_server())
                    .await
                    .map(|(_, v)| v);
            if card.provisioning.is_some() {
                // The bar says it; the copy job's "sync running" badge would repeat it.
                card.sync = None;
            }
        }
        cards.push(card);
    }
    let total = cards.len();
    let enabled = cards.iter().filter(|c| c.status_slug == "enabled").count();
    let disabled = cards.iter().filter(|c| c.status_slug == "disabled").count();
    cards.retain(|card| card.matches(&q.q, &q.status));
    // Each outcome says what happened (UX-14).
    let (flash_key, flash_arg) = if let Some(n) = &q.created {
        ("mgr-flash-created", n.clone())
    } else if let Some(n) = &q.deleted
        && q.purged.is_some()
    {
        ("mgr-flash-deleted-purged", n.clone())
    } else if let Some(n) = &q.deleted {
        ("mgr-flash-deleted", n.clone())
    } else if let Some(t) = &q.leftover_purged {
        ("mgr-flash-leftover-purged", t.clone())
    } else if let Some(n) = &q.disabled {
        ("mgr-flash-disabled", n.clone())
    } else if let Some(n) = &q.enabled {
        ("mgr-flash-enabled", n.clone())
    } else if let Some(n) = &q.changed {
        ("mgr-flash-status", n.clone())
    } else {
        ("", String::new())
    };
    let flash_tenant = q.tenant.clone().unwrap_or_default();
    let flash_count = c.i18n.num(q.purged.or(q.count).unwrap_or(0));
    let flash_error = q
        .leftover_failed
        .as_ref()
        .map(|t| {
            c.i18n
                .t_arg("mgr-leftover-purge-failed", "tenant", t.clone())
        })
        .unwrap_or_default();
    // Leftover data of deleted endpoints: server administration.
    let leftovers = if c.system_admin {
        super::lifecycle::leftover_rows(backend.as_ref(), &c.i18n).await
    } else {
        Vec::new()
    };
    let can_admin = c.can_admin_server();
    render(OverviewPage {
        status: c.status,
        i18n: c.i18n,
        active_page: "overview",
        shown: cards.len(),
        cards,
        total,
        enabled,
        disabled,
        q: q.q,
        status_filter: q.status,
        health,
        can_admin,
        flash_key,
        flash_arg,
        flash_tenant,
        flash_count,
        flash_error,
        leftovers,
    })
}

// ---------------------------------------------------------------------------
// Endpoint home
// ---------------------------------------------------------------------------

/// A configuration summary row of the endpoint home.
pub(crate) struct SummaryRow {
    pub label_key: &'static str,
    pub value: String,
    pub value_key: &'static str,
    pub inherited: bool,
    pub href: String,
}

/// A row of the top resource types.
pub(crate) struct TypeRow {
    pub name: String,
    pub total: u64,
    pub percent: u8,
    pub href: String,
}

/// An AuditEvent row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuditRow {
    pub at: String,
    /// Fluent key of the action code as a word (`E` → "Execute"), or "".
    pub action_key: &'static str,
    /// Fluent key of the event type/subtype code, or "" (then `kind`).
    pub kind_key: &'static str,
    /// The console's own background traffic (settings polling, metadata).
    pub console: bool,
    pub action: String,
    pub outcome_ok: bool,
    pub outcome: String,
    pub agent: String,
    pub what: String,
    pub kind: String,
}

/// A config revision row.
pub(crate) struct RevisionRow {
    pub revision: u64,
    pub change_key: &'static str,
    pub at: String,
    pub by: String,
    pub diff: Vec<DiffRow>,
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-home.html")]
struct HomePage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    can_admin: bool,
    resources: Option<u64>,
    types: Option<usize>,
    export_jobs: Option<u64>,
    import_jobs: Option<u64>,
    top_types: Vec<TypeRow>,
    summary: Vec<SummaryRow>,
    revisions: Vec<RevisionRow>,
    audit: Vec<AuditRow>,
    audit_error: bool,
    sync_rows: Vec<SyncRow>,
    sync_available: bool,
    notices: Vec<forms::Notice>,
    /// Resource types whose search index misses a SearchParameter change
    /// (last evaluated): a notice linking to IG Packages' "Rebuild index".
    reindex_pending: Option<helios_observability::dashboard::ReindexPending>,
    data_href: String,
    provisioning: Option<super::provisioning::ProvView>,
    /// Who holds a role on the endpoint (system-admins see it).
    access: Option<EndpointAccess>,
}

/// Who may use one endpoint: the accounts bound to it, besides the system
/// roles that reach every endpoint.
pub(crate) struct EndpointAccess {
    /// `(subject, server role)`, by subject.
    pub bindings: Vec<(String, &'static str)>,
    /// Accounts with a server-wide role: `(username, system role)`.
    pub server_wide: Vec<(String, &'static str)>,
    /// The store could not be read.
    pub error: bool,
}

/// The bindings on `endpoint` and the accounts whose system role reaches
/// every endpoint (auditors read, system-admins administer).
async fn endpoint_access(
    console: &helios_admin_auth::console::ConsoleAuth,
    endpoint: &str,
) -> EndpointAccess {
    let bindings = console.store().list_role_bindings().await;
    let users = console.list_users().await;
    let error = bindings.is_err() || users.is_err();
    let mut bindings: Vec<(String, &'static str)> = bindings
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.endpoint == endpoint)
        .map(|b| (b.subject, b.role.as_str()))
        .collect();
    bindings.sort();
    let server_wide = users
        .unwrap_or_default()
        .into_iter()
        .filter(|u| !u.disabled && u.role >= helios_endpoints::SystemRole::Auditor)
        .map(|u| (u.username, u.role.as_str()))
        .collect();
    EndpointAccess {
        bindings,
        server_wide,
        error,
    }
}

impl HomePage {
    /// "66 resource types" under the resource count.
    fn types_sub(&self) -> String {
        match self.types {
            Some(t) => self.i18n.t_arg("mgr-kpi-types", "count", t),
            None => self.i18n.t("mgr-kpi-pending"),
        }
    }

    /// The event's localized label (G2-34).
    fn kind_label(&self, a: &AuditRow) -> String {
        audit_label(&self.i18n, a)
    }

    /// The pending-rebuild notice's sentence (the type count selects the
    /// plural form).
    fn reindex_pending_text(&self, p: &helios_observability::dashboard::ReindexPending) -> String {
        self.i18n.t_arg2(
            "search-index-pending",
            "types",
            p.types,
            "count",
            self.i18n.num(p.resources),
        )
    }

    fn sync_empty(&self) -> String {
        self.i18n.t(if self.sync_available {
            "mgr-sync-none"
        } else {
            "mgr-sync-unavailable"
        })
    }
}

/// An audit row's event as words: the localized type, and the action when
/// it adds something ("Search · Execute").
pub(crate) fn audit_label(i18n: &I18n, a: &AuditRow) -> String {
    if a.kind_key.is_empty() {
        a.kind.clone()
    } else {
        i18n.t(a.kind_key)
    }
}

fn summary(e: &Endpoint, env: &EnvDefaults) -> Vec<SummaryRow> {
    let spec = &e.spec;
    let href = |s: &str| format!("/ui/e/{}/{s}", e.name());
    let auth_mode = spec.auth.as_ref().map(|a| a.mode).unwrap_or(env.auth_mode);
    let issuer = spec
        .auth
        .as_ref()
        .and_then(|a| a.issuer.clone())
        .or_else(|| env.auth_issuer.clone())
        .unwrap_or_default();
    let v = spec.validation.as_ref();
    let term = spec
        .terminology
        .as_ref()
        .and_then(|t| t.server_url.clone())
        .or_else(|| env.terminology_server.clone());
    vec![
        SummaryRow {
            label_key: "mgr-field-auth-mode",
            value: if auth_mode == AuthMode::Off {
                String::new()
            } else {
                issuer
            },
            value_key: view::auth_mode_key(auth_mode),
            inherited: spec.auth.is_none(),
            href: href("security"),
        },
        SummaryRow {
            label_key: "mgr-field-validation-mode",
            value: String::new(),
            value_key: view::validation_badge(v, env).key,
            inherited: v.is_none(),
            href: href("validation"),
        },
        SummaryRow {
            label_key: "mgr-field-terminology-server",
            value: term.clone().unwrap_or_default(),
            value_key: if term.is_some() { "" } else { "mgr-none" },
            inherited: spec.terminology.is_none(),
            href: href("terminology"),
        },
        SummaryRow {
            label_key: "mgr-field-cors",
            value: spec
                .cors
                .as_ref()
                .map(|c| c.allowed_origins.join(", "))
                .or_else(|| env.cors_origins.clone())
                .unwrap_or_default(),
            value_key: "",
            inherited: spec.cors.is_none(),
            href: href("security"),
        },
        SummaryRow {
            label_key: "mgr-field-rate-limit",
            value: spec
                .rate_limit
                .as_ref()
                .map(|r| {
                    format!(
                        "{} / {}",
                        r.anonymous_per_minute, r.authenticated_per_minute
                    )
                })
                .unwrap_or_default(),
            value_key: "",
            inherited: spec.rate_limit.is_none(),
            href: href("security"),
        },
        SummaryRow {
            label_key: "mgr-field-tenant",
            value: e.tenant_id().to_string(),
            value_key: "",
            inherited: false,
            href: href("config"),
        },
    ]
}

/// Revisions with a diff against the previous one.
fn revision_rows(revs: Vec<helios_endpoints::store::EndpointRevision>) -> Vec<RevisionRow> {
    // Newest first; the diff of each is against the next (older) entry.
    let mut out = Vec::with_capacity(revs.len());
    for (i, r) in revs.iter().enumerate() {
        let diff = match revs.get(i + 1) {
            Some(prev) => view::diff_rows(&prev.spec, &r.spec),
            None => Vec::new(),
        };
        out.push(RevisionRow {
            revision: r.revision,
            change_key: match r.change {
                helios_endpoints::store::ChangeKind::Create => "mgr-change-create",
                helios_endpoints::store::ChangeKind::Update => "mgr-change-update",
                helios_endpoints::store::ChangeKind::Status => "mgr-change-status",
            },
            at: r.changed_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
            by: r.changed_by.clone().unwrap_or_default(),
            diff,
        });
    }
    out
}

/// An audit row's "Who": `name (subject)`, the name alone when it already
/// carries the subject (new events render `Name (local:alice)` themselves),
/// the subject alone without a name.
fn who_with_subject(name: &str, subject: &str) -> String {
    if subject.is_empty() || name.contains(subject) {
        name.to_string()
    } else if name.is_empty() {
        subject.to_string()
    } else {
        format!("{name} ({subject})")
    }
}

/// AuditEvent rows from a search Bundle.
/// How many "Recent activity" rows the endpoint home lists beside
/// `revisions` configuration changes: three more, between four and six.
fn home_activity_rows(revisions: usize) -> usize {
    (revisions + 3).clamp(4, 6)
}

pub(crate) fn audit_rows(bundle: &serde_json::Value) -> Vec<AuditRow> {
    let s = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_str()).unwrap_or("").to_string();
    bundle["entry"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| e.get("resource"))
                // A search can carry an OperationOutcome entry (search mode
                // `outcome`, e.g. an unsupported `_sort` warning); it is not
                // an event and rendered as an empty row.
                .filter(|r| r["resourceType"] == "AuditEvent")
                .map(|r| {
                    let outcome = s(r.get("outcome"));
                    let agent = r["agent"]
                        .as_array()
                        .and_then(|a| a.first())
                        .map(|a| {
                            // The name (display, name or reference) and
                            // always the stable subject identifier with it:
                            // a name alone is whatever the actor chose.
                            let name = [
                                s(a["who"].get("display")),
                                s(a.get("name")),
                                s(a["who"].get("reference")),
                            ]
                            .into_iter()
                            .map(|v| v.trim().to_string())
                            .find(|v| !v.is_empty())
                            .unwrap_or_default();
                            who_with_subject(&name, s(a["who"]["identifier"].get("value")).trim())
                        })
                        .unwrap_or_default();
                    let what = audit_what(r);
                    let code = r["subtype"]
                        .as_array()
                        .and_then(|a| a.first())
                        .map(|c| s(c.get("code")))
                        .filter(|c| !c.is_empty())
                        .unwrap_or_else(|| s(r["type"].get("code")));
                    let what = relative_path(&what);
                    let action = s(r.get("action"));
                    let kind = {
                        let sub = r["subtype"]
                            .as_array()
                            .and_then(|a| a.first())
                            .map(|c| {
                                let d = s(c.get("display"));
                                if d.is_empty() { s(c.get("code")) } else { d }
                            })
                            .unwrap_or_default();
                        if sub.is_empty() {
                            let t = &r["type"];
                            let d = s(t.get("display"));
                            if d.is_empty() { s(t.get("code")) } else { d }
                        } else {
                            sub
                        }
                    };
                    AuditRow {
                        at: audit_time(&s(r.get("recorded"))),
                        action_key: audit_action_key(&action),
                        kind_key: audit_kind_key(&code),
                        console: is_console_traffic(&what),
                        action,
                        outcome_ok: outcome.is_empty() || outcome == "0",
                        outcome,
                        agent,
                        what,
                        kind,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What an AuditEvent is about, for the one-line "resource" column: the first
/// entity reference, else an entity description, a named object (a signing
/// key), a detail naming a package or an operation, and finally the event's
/// outcome description. Empty only when the event names nothing at all (the
/// row then shows a dash).
fn audit_what(r: &serde_json::Value) -> String {
    let s =
        |v: Option<&serde_json::Value>| v.and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let entities = r["entity"].as_array().cloned().unwrap_or_default();
    for e in &entities {
        let w = s(e["what"].get("reference"));
        if !w.is_empty() {
            return w;
        }
    }
    for e in &entities {
        for v in [
            s(e.get("description")),
            s(e["what"].get("display")),
            s(e.get("name")),
        ] {
            if !v.is_empty() {
                return v;
            }
        }
    }
    for e in &entities {
        if let Some(details) = e["detail"].as_array() {
            for key in ["package", "resource", "audit-operation", "operation"] {
                if let Some(d) = details.iter().find(|d| s(d.get("type")) == key) {
                    let v = s(d.get("valueString"));
                    if !v.is_empty() {
                        return if key == "package" {
                            format!("package {v}")
                        } else {
                            v
                        };
                    }
                }
            }
        }
    }
    s(r.get("outcomeDesc"))
}

#[cfg(test)]
mod audit_what_tests {
    use super::audit_what;
    use serde_json::json;

    #[test]
    fn falls_back_through_entity_fields_and_outcome() {
        let pkg = json!({"entity": [{"detail": [{"type": "package", "valueString": "tw.gov.mohw.twcore#1.0.0"}]}], "outcomeDesc": "Installed"});
        assert_eq!(
            audit_what(
                &json!({"entity": [{"description": "GET /metadata"}, {"what": {"reference": "Patient/1"}}]})
            ),
            "Patient/1"
        );
        assert_eq!(
            audit_what(&json!({"entity": [{"description": "GET /metadata"}]})),
            "GET /metadata"
        );
        assert_eq!(
            audit_what(&json!({"entity": [{"what": {"display": "kid-1"}}]})),
            "kid-1"
        );
        assert_eq!(audit_what(&pkg), "package tw.gov.mohw.twcore#1.0.0");
        assert_eq!(
            audit_what(
                &json!({"entity": [{"detail": [{"type": "audit-operation", "valueString": "lifecycle-startup"}]}]})
            ),
            "lifecycle-startup"
        );
        assert_eq!(
            audit_what(&json!({"entity": [], "outcomeDesc": "console sign-in"})),
            "console sign-in"
        );
        assert_eq!(audit_what(&json!({})), "");
    }
}

/// A request URL of an audit entity as its path and query, so every
/// endpoint's trail reads the same way (audit G2-10).
fn relative_path(what: &str) -> String {
    match reqwest::Url::parse(what) {
        Ok(u) if u.scheme().starts_with("http") => match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        },
        _ => what.to_string(),
    }
}

/// The console's own polling (per-user settings, capability and
/// compartment reads, its own audit reads) — hidden by default (G2-10).
pub(crate) fn is_console_traffic(path: &str) -> bool {
    path.contains("/_user/")
        || path.ends_with("/metadata")
        || path.contains("CompartmentDefinition?_count=")
        || path.contains("AuditEvent?_sort=-date")
}

/// `2026-12-05T01:06:35.856Z` → `2026-12-05 01:06:35 UTC` (the shared
/// timestamp format of config history, audit G2-11).
fn audit_time(recorded: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(recorded) {
        Ok(t) => t
            .with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M:%S UTC")
            .to_string(),
        Err(_) => recorded.replace('T', " "),
    }
}

/// The AuditEvent action code as a word.
fn audit_action_key(code: &str) -> &'static str {
    match code {
        "C" => "mgr-audit-action-c",
        "R" => "mgr-audit-action-r",
        "U" => "mgr-audit-action-u",
        "D" => "mgr-audit-action-d",
        "E" => "mgr-audit-action-e",
        _ => "",
    }
}

/// Localized label of an AuditEvent type/subtype code (audit G2-34).
fn audit_kind_key(code: &str) -> &'static str {
    match code {
        "rest" => "mgr-audit-kind-rest",
        "read" => "mgr-audit-kind-read",
        "vread" => "mgr-audit-kind-vread",
        "update" => "mgr-audit-kind-update",
        "patch" => "mgr-audit-kind-patch",
        "delete" => "mgr-audit-kind-delete",
        "create" => "mgr-audit-kind-create",
        "search" | "search-type" | "search-system" => "mgr-audit-kind-search",
        "history" | "history-instance" | "history-type" | "history-system" => {
            "mgr-audit-kind-history"
        }
        "capabilities" => "mgr-audit-kind-capabilities",
        "transaction" => "mgr-audit-kind-transaction",
        "batch" => "mgr-audit-kind-batch",
        "operation" => "mgr-audit-kind-operation",
        // Console account and role actions (`urn:helios:console:admin-action`).
        "role-binding-set" => "mgr-audit-kind-role-binding-set",
        "role-binding-removed" => "mgr-audit-kind-role-binding-removed",
        "user-created" => "mgr-audit-kind-user-created",
        "user-updated" => "mgr-audit-kind-user-updated",
        "user-deleted" => "mgr-audit-kind-user-deleted",
        "user-password-reset" => "mgr-audit-kind-user-password-reset",
        _ => "",
    }
}

/// One FHIR read through the UI's loopback self-call, as the requesting
/// user (their credential when in scope, else the outbound service one).
async fn fhir_get(
    state: &WebState,
    scope: &EndpointScope,
    path_and_query: &str,
) -> Result<serde_json::Value, String> {
    let response = fhir_send(state, scope, path_and_query).await?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    response.json().await.map_err(|e| e.to_string())
}

/// The status of one FHIR read through the loopback self-call (as
/// [`fhir_get`]), with the body when it succeeded; `Err` when the call
/// itself failed (no answer, no credential).
pub(crate) async fn fhir_status(
    state: &WebState,
    scope: &EndpointScope,
    path_and_query: &str,
) -> Result<(u16, Option<serde_json::Value>), String> {
    let response = fhir_send(state, scope, path_and_query).await?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Ok((status, None));
    }
    Ok((status, response.json().await.ok()))
}

async fn fhir_send(
    state: &WebState,
    scope: &EndpointScope,
    path_and_query: &str,
) -> Result<reqwest::Response, String> {
    let url = format!(
        "{}{}{}",
        state.self_base_url,
        scope.self_call_prefix(),
        path_and_query
    );
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(8))
        .build()
        .map_err(|e| e.to_string())?;
    let mut request = client
        .get(&url)
        .header("Accept", "application/fhir+json")
        .header("X-Tenant-ID", scope.endpoint.tenant_id());
    request = match (
        crate::conformance::current_request_authorization(),
        crate::conformance::current_console_session(),
    ) {
        (Some(a), _) => request.header("Authorization", a),
        (None, Some(session)) => session.apply(request, &state.self_base_url),
        // Tenant data: never the outbound service credential (#2692).
        (None, None) => request,
    };
    request.send().await.map_err(|e| e.to_string())
}

fn scope_for(rt: &RequestTenant, runtime: &ManagerRuntime, e: &Endpoint) -> EndpointScope {
    rt.scope
        .as_deref()
        .cloned()
        .unwrap_or_else(|| EndpointScope {
            endpoint: Arc::new(e.clone()),
            routing: runtime.routing,
            explicit: true,
        })
}

pub(crate) async fn home(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Option<axum::Extension<Arc<helios_admin_auth::console::ConsoleAuth>>>,
    Path(ep): Path<String>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    // Who may use this endpoint (system-admins only: it names accounts).
    let access = match (&console, c.system_admin) {
        (Some(console), true) => Some(endpoint_access(&console.0, &ep).await),
        _ => None,
    };
    let backend = c.runtime.backend.clone();
    let scope = scope_for(&rt, &c.runtime, &e);
    let tenant = e.tenant_id().to_string();
    let (snap, (revs, (audit, jobs))) = futures_lite::future::zip(
        helios_observability::dashboard::snapshot(
            helios_observability::dashboard::DashboardWindow::default(),
            &tenant,
            &[],
            false,
        ),
        futures_lite::future::zip(
            backend.history(&ep),
            futures_lite::future::zip(
                // `_total`: the audit trail's size, which the dashboard
                // counters do not see once events live in the audit tables.
                fhir_get(
                    &state,
                    &scope,
                    "/AuditEvent?_sort=-date&_count=30&_total=accurate",
                ),
                sync_jobs_of(&backend),
            ),
        ),
    )
    .await;
    let known = snap.as_ref().filter(|s| s.figures.is_known());
    // The dashboard counts stored resources; events of the audit tables are
    // not among them. The trail's real size (the API's union of both) takes
    // the place of the counters' AuditEvent figure.
    let audit_total = audit
        .as_ref()
        .ok()
        .and_then(|b| b.get("total"))
        .and_then(|t| t.as_u64());
    let mut available: Vec<(String, u64)> = known
        .map(|s| {
            s.available
                .iter()
                .map(|t| (t.resource_type.clone(), t.total))
                .collect()
        })
        .unwrap_or_default();
    let mut total_resources = known.map(|s| s.total_resources);
    if let (Some(audit_total), Some(total)) = (audit_total, total_resources.as_mut()) {
        let counted = available
            .iter()
            .find(|(t, _)| t == "AuditEvent")
            .map_or(0, |(_, n)| *n);
        *total = total.saturating_sub(counted) + audit_total;
        available.retain(|(t, _)| t != "AuditEvent");
        if audit_total > 0 {
            available.push(("AuditEvent".to_string(), audit_total));
        }
        available.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
    // Bars relative to the largest type, so the ranking reads at a glance.
    let total = available.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
    let top_types = known
        .map(|_| {
            available
                .iter()
                .take(6)
                .map(|(name, n)| TypeRow {
                    name: name.clone(),
                    total: *n,
                    percent: ((n * 100) / total).min(100) as u8,
                    href: format!("/ui/e/{ep}/data/resources?type={name}"),
                })
                .collect()
        })
        .unwrap_or_default();
    let others: Vec<Endpoint> = backend.list().await.unwrap_or_default();
    let other_specs: Vec<&EndpointSpec> = others.iter().map(|o| &o.spec).collect();
    let jobs = view::actionable_jobs(jobs.unwrap_or_default(), &others);
    let mut revisions = revision_rows(revs.unwrap_or_default());
    revisions.truncate(5);
    // "Recent activity" sits beside "Recent configuration changes": it lists
    // at most three rows more than its neighbour (four to six), so a busy
    // endpoint with few configuration changes does not leave an empty
    // region under the shorter card (DESIGN.md § 4b). "View all" has the rest.
    let activity_rows = home_activity_rows(revisions.len());
    let (audit, audit_error) = match audit {
        // Real client calls, not the console's own polling (G2-10).
        Ok(b) => (
            audit_rows(&b)
                .into_iter()
                .filter(|r| !r.console)
                .take(activity_rows)
                .collect(),
            false,
        ),
        Err(_) => (Vec::new(), true),
    };
    let can_admin = c.can_admin();
    let provisioning = super::provisioning::view_of(&ep, "page", c.can_admin_server())
        .await
        .filter(|(s, _)| super::provisioning::ProvView::worth_showing(s, Utc::now()))
        .map(|(_, v)| v);
    render(HomePage {
        access,
        provisioning,
        head: c.head(&e),
        resources: total_resources,
        // The same set as the total and the top types (G2-27).
        types: known.map(|_| available.len()),
        export_jobs: known.and_then(|s| s.export_jobs.map(|j| j.running + j.queued)),
        import_jobs: known.and_then(|s| s.import_jobs_active),
        top_types,
        summary: summary(&e, &c.env),
        revisions,
        audit,
        audit_error,
        sync_rows: c.sync_rows(&ep, &jobs),
        sync_available: sync_on(backend.as_ref()),
        notices: c.notices(forms::notices(&e.spec, &other_specs, c.env.auth_mode)),
        reindex_pending: snap.as_ref().and_then(|s| s.reindex_pending),
        data_href: format!("/ui/e/{ep}/data"),
        can_admin,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-home",
    })
}

// ---------------------------------------------------------------------------
// Configuration sections
// ---------------------------------------------------------------------------

/// Every form value of the four configuration sections, as strings/bools.
#[derive(Debug, Clone, Default)]
pub(crate) struct FormValues {
    // general
    pub display_name: String,
    pub description: String,
    pub path: String,
    pub fhir_version: &'static str,
    pub console_access: &'static str,
    pub legacy_tenant_header: bool,
    pub labels: String,
    // security
    pub auth_inherit: bool,
    pub auth_mode: &'static str,
    pub auth_issuer: String,
    pub auth_jwks_url: String,
    pub auth_audience: String,
    pub auth_algorithms: String,
    pub auth_clock_skew: String,
    pub auth_jwks_max_age: String,
    pub scopes_accept_v1: bool,
    pub scopes_allow_patient: bool,
    pub scopes_allow_user: bool,
    pub scopes_allow_system: bool,
    pub scopes_non_compartment_deny: bool,
    pub smart_discover: bool,
    pub smart_authorization_endpoint: String,
    pub smart_token_endpoint: String,
    pub smart_jwks_uri: String,
    pub accept_admin: bool,
    pub cors_inherit: bool,
    pub cors_enabled: bool,
    pub cors_origins: String,
    pub cors_credentials: bool,
    pub cors_headers: String,
    pub rl_inherit: bool,
    pub rl_anonymous: String,
    pub rl_authenticated: String,
    pub rl_burst: String,
    // validation
    pub val_inherit: bool,
    pub val_mode: &'static str,
    pub val_terminology: &'static str,
    pub val_stored_profiles: bool,
    pub val_required: String,
    // terminology
    pub term_inherit: bool,
    pub term_server_url: String,
    pub term_public_url: String,
    pub term_timeout: String,
    pub term_token_set: bool,
}

fn opt_num(n: Option<u32>) -> String {
    n.map(|n| n.to_string()).unwrap_or_default()
}

impl FormValues {
    /// Show the server's effective values in the (disabled) fields of every
    /// section that inherits them.
    ///
    /// Before UIF an inheriting section showed the spec type's defaults —
    /// validation "Off" and terminology "Embedded value sets only" under a
    /// toggle reading "Server setting: Validation: log" — so the greyed form
    /// contradicted the line above it. Switching the toggle off now starts
    /// from what the endpoint actually does today.
    pub(crate) fn with_inherited(mut self, env: &view::EnvDefaults) -> Self {
        if self.auth_inherit {
            self.auth_mode = auth_mode_value(env.auth_mode);
            self.auth_issuer = env.auth_issuer.clone().unwrap_or_default();
            self.auth_audience = env.auth_audience.clone().unwrap_or_default();
        }
        if self.val_inherit {
            self.val_mode = validation_mode_value(env.validation_mode);
            self.val_terminology = terminology_validation_value(env.validation_terminology);
        }
        if self.term_inherit {
            self.term_server_url = env.terminology_server.clone().unwrap_or_default();
        }
        self
    }

    pub(crate) fn from_spec(spec: &EndpointSpec) -> Self {
        let auth = spec.auth.clone().unwrap_or_default();
        let cors = spec.cors.clone().unwrap_or_default();
        let rl = spec.rate_limit.clone().unwrap_or_default();
        let val = spec.validation.clone().unwrap_or_default();
        let term = spec.terminology.clone().unwrap_or_default();
        Self {
            display_name: spec.display_name.clone(),
            description: spec.description.clone().unwrap_or_default(),
            path: spec.path.as_str().to_string(),
            fhir_version: release_label(spec.fhir_version),
            console_access: match spec.console_access {
                helios_endpoints::ConsoleAccess::Off => "off",
                helios_endpoints::ConsoleAccess::ReadOnly => "read-only",
                helios_endpoints::ConsoleAccess::RoleBased => "role-based",
            },
            legacy_tenant_header: spec.legacy_tenant_header,
            labels: spec
                .labels
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n"),
            auth_inherit: spec.auth.is_none(),
            auth_mode: auth_mode_value(auth.mode),
            auth_issuer: auth.issuer.unwrap_or_default(),
            auth_jwks_url: auth.jwks_url.unwrap_or_default(),
            auth_audience: auth.audience.unwrap_or_default(),
            auth_algorithms: auth.algorithms.join(", "),
            auth_clock_skew: opt_num(auth.clock_skew_secs),
            auth_jwks_max_age: opt_num(auth.jwks_max_age_secs),
            scopes_accept_v1: auth.scopes.accept_v1,
            scopes_allow_patient: auth.scopes.allow_patient,
            scopes_allow_user: auth.scopes.allow_user,
            scopes_allow_system: auth.scopes.allow_system,
            scopes_non_compartment_deny: auth.scopes.patient_non_compartment
                == helios_endpoints::model::NonCompartmentPolicy::Deny,
            smart_discover: auth.smart.discover_from_issuer,
            smart_authorization_endpoint: auth.smart.authorization_endpoint.unwrap_or_default(),
            smart_token_endpoint: auth.smart.token_endpoint.unwrap_or_default(),
            smart_jwks_uri: auth.smart.jwks_uri.unwrap_or_default(),
            accept_admin: auth.accept_admin_credential,
            cors_inherit: spec.cors.is_none(),
            cors_enabled: cors.enabled,
            cors_origins: cors.allowed_origins.join("\n"),
            cors_credentials: cors.allow_credentials,
            cors_headers: cors.extra_headers.join(", "),
            rl_inherit: spec.rate_limit.is_none(),
            rl_anonymous: rl.anonymous_per_minute.to_string(),
            rl_authenticated: rl.authenticated_per_minute.to_string(),
            rl_burst: rl.burst_seconds.to_string(),
            val_inherit: spec.validation.is_none(),
            val_mode: validation_mode_value(val.mode),
            val_terminology: terminology_validation_value(val.terminology),
            val_stored_profiles: val.stored_profiles,
            val_required: val
                .required_profiles
                .iter()
                .map(|r| format!("{} {}", r.resource_type, r.profile))
                .collect::<Vec<_>>()
                .join("\n"),
            term_inherit: spec.terminology.is_none(),
            term_server_url: term.server_url.unwrap_or_default(),
            term_public_url: term.public_url.unwrap_or_default(),
            term_timeout: opt_num(term.timeout_secs),
            term_token_set: term.token.is_some(),
        }
    }
}

/// Inherited server values shown next to each "Inherit" toggle.
pub(crate) struct EnvView {
    pub auth_mode_key: &'static str,
    pub auth_issuer: String,
    pub auth_audience: String,
    pub auth_jwks: String,
    pub validation_key: &'static str,
    pub terminology_server: String,
    pub cors_origins: String,
    pub rate_limit: String,
}

impl EnvView {
    fn new(env: &EnvDefaults) -> Self {
        Self {
            auth_mode_key: view::auth_mode_key(env.auth_mode),
            auth_issuer: env.auth_issuer.clone().unwrap_or_default(),
            auth_audience: env.auth_audience.clone().unwrap_or_default(),
            auth_jwks: env.auth_jwks_url.clone().unwrap_or_default(),
            validation_key: view::validation_badge(None, env).key,
            terminology_server: env
                .terminology_server
                .clone()
                .filter(|u| !u.trim().is_empty())
                .unwrap_or_else(|| {
                    // Embedded terminology has no URL: say what inheriting
                    // means (the server's own /tx).
                    if crate::editor::terminology_is_embedded() {
                        "/tx".into()
                    } else {
                        String::new()
                    }
                }),
            cors_origins: env.cors_origins.clone().unwrap_or_else(|| "*".into()),
            rate_limit: format!(
                "{} / {}",
                env.rate_limit.0.clone().unwrap_or_else(|| "0".into()),
                env.rate_limit.1.clone().unwrap_or_else(|| "0".into())
            ),
        }
    }
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-section.html")]
struct SectionPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    title_key: &'static str,
    section: &'static str,
    head: EpHeader,
    v: FormValues,
    errors: FieldErrors,
    env: EnvView,
    can_edit: bool,
    locked_key: &'static str,
    saved: bool,
    conflict: Option<u64>,
    revision: u64,
    notices: Vec<forms::Notice>,
    versions: Vec<&'static str>,
    data_href: String,
    /// The failed verification that stopped a Save (UX-06).
    verify_block: Option<super::verify::ReportView>,
}

impl SectionPage {
    /// The error of a field path, or `""`.
    fn err(&self, path: &str) -> String {
        self.errors
            .get(path)
            .map(|m| forms::error_message(&self.i18n, m))
            .unwrap_or_default()
    }

    /// The error summary: each problem with its field label and a link that
    /// focuses the field (UX-21, UX-03).
    fn error_links(&self) -> Vec<forms::ErrorLink> {
        forms::error_links(&self.i18n, &self.errors)
    }

    /// Whether the field has an error (for `aria-invalid`).
    fn bad(&self, path: &str) -> bool {
        self.errors.contains_key(path)
    }

    fn version_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::version_options(&self.versions, self.v.fhir_version)
    }

    /// "Tenant · Fixed after creation." under the read-only storage field.
    fn storage_hint(&self) -> String {
        format!(
            "{} · {}",
            self.i18n.t("mgr-field-storage-tenant"),
            self.i18n.t("mgr-field-storage-hint")
        )
    }

    fn console_access_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::CONSOLE_ACCESS, self.v.console_access)
    }

    fn auth_mode_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::AUTH_MODES, self.v.auth_mode)
    }

    fn validation_mode_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::VALIDATION_MODES, self.v.val_mode)
    }

    fn term_check_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::TERM_CHECKS, self.v.val_terminology)
    }

    fn non_compartment_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        let deny = self.v.scopes_non_compartment_deny;
        vec![
            helios_ui_chrome::ds::Opt::new("allow", self.i18n.t("mgr-non-compartment-allow"))
                .selected(!deny),
            helios_ui_chrome::ds::Opt::new("deny", self.i18n.t("mgr-non-compartment-deny"))
                .selected(deny),
        ]
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct SavedQuery {
    #[serde(default)]
    saved: Option<String>,
}

pub(super) fn locked_key(c: &Ctx, e: &Endpoint) -> &'static str {
    if e.spec.managed_by == ManagedBy::Env {
        "mgr-locked-env"
    } else if !c.runtime.backend.writable() {
        "mgr-locked-readonly"
    } else if c.role < ConsoleRole::Admin {
        "mgr-locked-role"
    } else {
        ""
    }
}

fn enabled_versions() -> Vec<&'static str> {
    crate::search_params::enabled_versions()
        .into_iter()
        .map(|v| v.as_str())
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn section_response(
    c: Ctx,
    section: Section,
    e: &Endpoint,
    spec: &EndpointSpec,
    errors: FieldErrors,
    saved: bool,
    conflict: Option<u64>,
    others: &[Endpoint],
) -> Response {
    section_response_full(c, section, e, spec, errors, saved, conflict, others, None)
}

/// Runs the auth verification a Save needs (UX-06, UX-03): fills an empty
/// JWKS URL from discovery, and answers the report when it has failures
/// and the user did not choose "Save anyway". `None` = go ahead.
async fn verify_before_save(
    c: &Ctx,
    endpoint: Option<&str>,
    auth: Option<&mut EndpointAuth>,
    overridden: bool,
) -> Option<super::verify::ReportView> {
    let auth = auth?;
    if auth.mode == helios_endpoints::AuthMode::Off {
        return None;
    }
    let mut report = c
        .runtime
        .backend
        .verify_auth(endpoint, auth, None)
        .await
        .ok()?;
    super::verify_pages::redact_report(&mut report, &c.i18n, |n| c.sees(n));
    if auth.jwks_url.as_deref().is_none_or(|u| u.trim().is_empty())
        && let Some(jwks) = report.suggestions.get("jwksUrl")
    {
        auth.jwks_url = Some(jwks.clone());
    }
    if report.failures() == 0 || overridden {
        return None;
    }
    Some(super::verify::view(
        &c.i18n,
        &report,
        super::verify::AUTH_FIELDS,
    ))
}

#[allow(clippy::too_many_arguments)]
fn section_response_full(
    c: Ctx,
    section: Section,
    e: &Endpoint,
    spec: &EndpointSpec,
    errors: FieldErrors,
    saved: bool,
    conflict: Option<u64>,
    others: &[Endpoint],
    verify_block: Option<super::verify::ReportView>,
) -> Response {
    let locked = locked_key(&c, e);
    let other_specs: Vec<&EndpointSpec> = others.iter().map(|o| &o.spec).collect();
    let code = if !errors.is_empty() || verify_block.is_some() {
        StatusCode::UNPROCESSABLE_ENTITY
    } else if conflict.is_some() {
        StatusCode::CONFLICT
    } else {
        StatusCode::OK
    };
    let mut response = render(SectionPage {
        head: c.head(e),
        section: section.slug(),
        v: FormValues::from_spec(spec).with_inherited(&c.env),
        errors,
        env: EnvView::new(&c.env),
        can_edit: locked.is_empty(),
        locked_key: locked,
        saved,
        conflict,
        revision: e.revision,
        // Each warning on the section it is about (UX-15), not on all four.
        notices: c
            .notices(forms::notices(spec, &other_specs, c.env.auth_mode))
            .into_iter()
            .filter(|n| forms::warning_section(n.key) == section)
            .collect(),
        versions: enabled_versions(),
        data_href: format!("/ui/e/{}/data", e.name()),
        verify_block,
        title_key: match section {
            Section::General => "mgr-nav-config",
            Section::Security => "mgr-nav-security",
            Section::Validation => "mgr-nav-validation",
            Section::Terminology => "mgr-nav-terminology",
        },
        active_page: match section {
            Section::General => "ep-config",
            Section::Security => "ep-security",
            Section::Validation => "ep-validation",
            Section::Terminology => "ep-terminology",
        },
        status: c.status,
        i18n: c.i18n,
    });
    *response.status_mut() = code;
    response
}

pub(crate) async fn section_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((ep, slug)): Path<(String, String)>,
    Query(q): Query<SavedQuery>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let Some(section) = Section::from_slug(&slug) else {
        return not_found(c);
    };
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let others = c.runtime.backend.list().await.unwrap_or_default();
    let spec = e.spec.clone();
    section_response(
        c,
        section,
        &e,
        &spec,
        FieldErrors::new(),
        q.saved.is_some(),
        None,
        &others,
    )
}

pub(crate) async fn save_section(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((ep, slug)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let Some(section) = Section::from_slug(&slug) else {
        return not_found(c);
    };
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !locked_key(&c, &e).is_empty() {
        return forbidden(c);
    }
    let form = Form::parse(&body);
    let mut errors = FieldErrors::new();
    let mut spec = e.spec.clone();
    let secrets = forms::apply_section(section, &form, &mut spec, &mut errors);
    let others = c.runtime.backend.list().await.unwrap_or_default();
    if !errors.is_empty() {
        return section_response(c, section, &e, &spec, errors, false, None, &others);
    }
    // Configure-then-verify on Save (UX-06): a token configuration that
    // fails verification is not saved silently; the JWKS URL left empty is
    // the one the issuer publishes (UX-03).
    let blocked = if section == Section::Security {
        verify_before_save(
            &c,
            Some(&ep),
            spec.auth.as_mut(),
            form.checked("verify_override"),
        )
        .await
    } else {
        None
    };
    // Field errors come first: they say exactly what to fill in.
    if let Err(v) = spec.validate() {
        for fe in v.0 {
            errors.entry(fe.field).or_insert(fe.message);
        }
        return section_response(c, section, &e, &spec, errors, false, None, &others);
    }
    // Opening the FHIR API to anonymous callers (auth off or write-protect,
    // set or inherited) exposes data beyond the console's roles: the
    // system-admin's decision, not a server admin's.
    let mode = |s: &EndpointSpec| s.auth.as_ref().map_or(c.env.auth_mode, |a| a.mode);
    let openness = |m: AuthMode| match m {
        AuthMode::Full => 0,
        AuthMode::WriteProtect => 1,
        AuthMode::Off => 2,
    };
    if !c.system_admin && openness(mode(&spec)) > openness(mode(&e.spec)) {
        errors.insert(
            "auth.mode".into(),
            c.i18n.t("mgr-auth-open-needs-system-admin"),
        );
        return section_response(c, section, &e, &spec, errors, false, None, &others);
    }
    if let Some(blocked) = blocked {
        return section_response_full(
            c,
            section,
            &e,
            &spec,
            FieldErrors::new(),
            false,
            None,
            &others,
            Some(blocked),
        );
    }
    // "Overwrite" after a conflict posts the revision the user was shown.
    let expected = form.revision().unwrap_or(e.revision);
    let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
    match c
        .runtime
        .backend
        .update(&ep, expected, spec.clone(), secrets, &actor)
        .await
    {
        Ok(_) => {
            if section == Section::Security {
                crate::idp::security::after_save(&ep, &spec).await;
            }
            Redirect::to(&format!("/ui/e/{ep}/{}?saved=1", section.slug())).into_response()
        }
        Err(BackendError::Conflict { current }) => {
            section_response(c, section, &e, &spec, errors, false, Some(current), &others)
        }
        Err(
            err @ (BackendError::Invalid(_)
            | BackendError::Duplicate { .. }
            | BackendError::Forbidden(_)),
        ) => {
            let errors = err.field_errors_for(|n| c.sees(n));
            section_response(c, section, &e, &spec, errors, false, None, &others)
        }
        Err(err) => unavailable(c, &err),
    }
}

#[derive(Template)]
#[template(path = "partials/manager/diff-preview.html")]
struct DiffPreview {
    i18n: I18n,
    rows: Vec<DiffRow>,
    errors: FieldErrors,
    warnings: Vec<&'static str>,
}

/// `POST /ui/e/{ep}/{section}/preview` — the save bar's "Review changes".
pub(crate) async fn preview_section(
    State(state): State<WebState>,
    locale: RequestLocale,
    Path((ep, slug)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let i18n = I18n::new(locale);
    let Some(section) = Section::from_slug(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let rt = runtime(&state);
    let Ok(Some(e)) = rt.backend.get(&ep).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let form = Form::parse(&body);
    let mut errors = FieldErrors::new();
    let mut spec = e.spec.clone();
    forms::apply_section(section, &form, &mut spec, &mut errors);
    if let Err(v) = spec.validate() {
        for fe in v.0 {
            errors.entry(fe.field).or_insert(fe.message);
        }
    }
    let before = redacted_spec(&e.spec);
    let after = redacted_spec(&spec);
    let others = rt.backend.list().await.unwrap_or_default();
    let other_specs: Vec<&EndpointSpec> = others.iter().map(|o| &o.spec).collect();
    render(DiffPreview {
        i18n,
        rows: view::diff_rows(&before, &after),
        errors,
        warnings: forms::warnings(&spec, &other_specs),
    })
}

fn redacted_spec(spec: &EndpointSpec) -> serde_json::Value {
    let mut v = serde_json::to_value(spec).unwrap_or_default();
    helios_endpoints::secret::redact_sealed(&mut v);
    v
}

#[derive(Deserialize)]
pub(crate) struct StatusForm {
    action: String,
    #[serde(default)]
    revision: Option<u64>,
    #[serde(default)]
    confirm: String,
    #[serde(default)]
    back: String,
}

/// `POST /ui/e/{ep}/status` — enable / disable / delete.
pub(crate) async fn set_status(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path(ep): Path<String>,
    axum::Form(form): axum::Form<StatusForm>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !locked_key(&c, &e).is_empty() || e.spec.is_default() {
        return forbidden(c);
    }
    let status = match form.action.as_str() {
        "enable" => EndpointStatus::Enabled,
        "disable" => EndpointStatus::Disabled,
        "delete" => {
            if form.confirm.trim() != ep {
                let others = c.runtime.backend.list().await.unwrap_or_default();
                let mut errs = FieldErrors::new();
                errs.insert("confirm".into(), c.i18n.t("mgr-danger-confirm-mismatch"));
                let spec = e.spec.clone();
                return section_response(
                    c,
                    Section::General,
                    &e,
                    &spec,
                    errs,
                    false,
                    None,
                    &others,
                );
            }
            EndpointStatus::Deleted
        }
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
    match c
        .runtime
        .backend
        .set_status(&ep, form.revision.unwrap_or(e.revision), status, &actor)
        .await
    {
        Ok(_) if status == EndpointStatus::Deleted => Redirect::to(&format!(
            "/ui?deleted={ep}&tenant={}",
            form_urlencoded::byte_serialize(e.tenant_id().as_bytes()).collect::<String>()
        ))
        .into_response(),
        Ok(_) => {
            let back = crate::navigation::safe_ui_return(Some(&form.back))
                .unwrap_or_else(|| format!("/ui/e/{ep}"));
            let action = if status == EndpointStatus::Enabled {
                "enabled"
            } else {
                "disabled"
            };
            let back = back.replace(&format!("changed={ep}"), &format!("{action}={ep}"));
            Redirect::to(&back).into_response()
        }
        Err(BackendError::Conflict { current }) => {
            let others = c.runtime.backend.list().await.unwrap_or_default();
            let spec = e.spec.clone();
            section_response(
                c,
                Section::General,
                &e,
                &spec,
                FieldErrors::new(),
                false,
                Some(current),
                &others,
            )
        }
        Err(err) => unavailable(c, &err),
    }
}

// ---------------------------------------------------------------------------
// Sync, audit, history
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "pages/manager/endpoint-sync.html")]
struct SyncPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    sync_rows: Vec<SyncRow>,
    available: bool,
    can_admin: bool,
}

pub(crate) async fn sync_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(ep): Path<String>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let live = c.runtime.backend.list().await.unwrap_or_default();
    let jobs = view::actionable_jobs(
        sync_jobs_of(&c.runtime.backend).await.unwrap_or_default(),
        &live,
    );
    // A new sync job is server administration (`/ui/sync/new`).
    let can_admin = c.can_admin_server();
    render(SyncPage {
        head: c.head(&e),
        sync_rows: c.sync_rows(&ep, &jobs),
        available: sync_on(c.runtime.backend.as_ref()),
        can_admin,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-sync",
    })
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-audit.html")]
struct AuditPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    rows: Vec<AuditRow>,
    error: String,
    count: u32,
    has_more: bool,
    more_href: String,
    /// Console traffic shown (`?console=show`).
    show_console: bool,
    /// Failed events only (`?outcome=failed`).
    failed_only: bool,
    /// Filter links.
    all_href: String,
    failed_href: String,
    console_href: String,
}

impl AuditPage {
    /// All / Failed only.
    fn filters(&self) -> Vec<helios_ui_chrome::ds::Tab> {
        vec![
            helios_ui_chrome::ds::Tab::new(self.all_href.clone(), self.i18n.t("mgr-audit-all"))
                .current(!self.failed_only),
            helios_ui_chrome::ds::Tab::new(
                self.failed_href.clone(),
                self.i18n.t("mgr-audit-failed-only"),
            )
            .current(self.failed_only),
        ]
    }

    fn kind_label(&self, a: &AuditRow) -> String {
        audit_label(&self.i18n, a)
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct AuditQuery {
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    console: Option<String>,
    #[serde(default)]
    outcome: Option<String>,
}

pub(crate) async fn audit_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(ep): Path<String>,
    Query(q): Query<AuditQuery>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    // 25 rows a page (G2-11); the console's own polling is hidden unless
    // asked for (G2-10), so the read takes a margin for what it drops.
    let count = q.count.unwrap_or(25).clamp(10, 500);
    let show_console = q.console.as_deref() == Some("show");
    let failed_only = q.outcome.as_deref() == Some("failed");
    let fetch = if show_console && !failed_only {
        count
    } else {
        (count * 4).min(1000)
    };
    let scope = scope_for(&rt, &c.runtime, &e);
    let (rows, fetched, error) = match fhir_get(
        &state,
        &scope,
        &format!("/AuditEvent?_sort=-date&_count={fetch}"),
    )
    .await
    {
        Ok(b) => {
            let all = audit_rows(&b);
            let fetched = all.len() as u32;
            let rows: Vec<AuditRow> = all
                .into_iter()
                .filter(|r| show_console || !r.console)
                .filter(|r| !failed_only || !r.outcome_ok)
                .take(count as usize)
                .collect();
            (rows, fetched, String::new())
        }
        Err(err) => (Vec::new(), 0, err),
    };
    let link = |count: u32, console: bool, failed: bool| {
        let mut href = format!("/ui/e/{ep}/audit?count={count}");
        if console {
            href.push_str("&console=show");
        }
        if failed {
            href.push_str("&outcome=failed");
        }
        href
    };
    render(AuditPage {
        head: c.head(&e),
        more_href: link((count * 2).min(500), show_console, failed_only),
        has_more: fetched >= fetch && count < 500,
        all_href: link(count, show_console, false),
        failed_href: link(count, show_console, true),
        console_href: link(count, !show_console, failed_only),
        show_console,
        failed_only,
        count: rows.len() as u32,
        rows,
        error,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-audit",
    })
}

#[derive(Template)]
#[template(path = "pages/manager/admin-log.html")]
struct AdminLogPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    rows: Vec<AuditRow>,
    error: String,
    more_href: String,
}

impl AdminLogPage {
    fn kind_label(&self, a: &AuditRow) -> String {
        audit_label(&self.i18n, a)
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct AdminLogQuery {
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    cursor: Option<String>,
}

/// `GET /ui/admin-log` — the administration trail (console sign-in and
/// accounts, role bindings, endpoint administration, sync jobs), newest
/// first. Auditors and system-admins (the gate's rule); it lives in a tenant
/// no endpoint serves, so endpoint audit pages never show it.
pub(crate) async fn admin_log_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Query(q): Query<AdminLogQuery>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    // Defence in depth behind the gate: a user without a server-wide role.
    if !c.sees_all() {
        return forbidden(c);
    }
    let count = q.count.unwrap_or(50).clamp(10, 200);
    let (rows, next, error) = match c.runtime.backend.admin_audit(count, q.cursor).await {
        Ok((events, next)) => {
            let bundle = serde_json::json!({
                "entry": events
                    .into_iter()
                    .map(|r| serde_json::json!({ "resource": r }))
                    .collect::<Vec<_>>(),
            });
            (audit_rows(&bundle), next, String::new())
        }
        Err(BackendError::NotImplemented) => {
            (Vec::new(), None, c.i18n.t("mgr-admin-log-unavailable"))
        }
        Err(e) => (Vec::new(), None, format!("{e:?}")),
    };
    let more_href = next
        .map(|n| {
            let enc: String = form_urlencoded::byte_serialize(n.as_bytes()).collect();
            format!("/ui/admin-log?count={count}&cursor={enc}")
        })
        .unwrap_or_default();
    render(AdminLogPage {
        rows,
        error,
        more_href,
        status: c.status,
        i18n: c.i18n,
        active_page: "admin-log",
    })
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-history.html")]
struct HistoryPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    rows: Vec<RevisionRow>,
    error: String,
}

impl HistoryPage {
    /// "admin · 2026-12-04 16:35:01 UTC".
    fn byline(&self, r: &RevisionRow) -> String {
        if r.by.is_empty() {
            r.at.clone()
        } else {
            format!("{} · {}", r.by, r.at)
        }
    }

    /// A diff value in the settings' own words (`full` → "SMART required").
    fn show(&self, path: &str, value: &str) -> String {
        view::diff_value_key(path, value)
            .map(|k| self.i18n.t(k))
            .unwrap_or_else(|| value.to_string())
    }
}

pub(crate) async fn history_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(ep): Path<String>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (rows, error) = match c.runtime.backend.history(&ep).await {
        Ok(revs) => (revision_rows(revs), String::new()),
        Err(err) => (Vec::new(), format!("{err:?}")),
    };
    render(HistoryPage {
        head: c.head(&e),
        rows,
        error,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-history",
    })
}

/// `/ui/e/{ep}/subscriptions` and `/bulk` live with the data pages.
pub(crate) async fn to_data(uri: axum::http::Uri) -> Response {
    let path = uri.path();
    let target = if let Some(base) = path.strip_suffix("/bulk") {
        format!("{base}/data/bulk-export")
    } else if let Some(base) = path.strip_suffix("/subscriptions") {
        format!("{base}/data/subscriptions")
    } else if let Some(base) = path.strip_suffix("/status") {
        base.to_string()
    } else {
        "/ui".to_string()
    };
    Redirect::to(&target).into_response()
}

// ---------------------------------------------------------------------------
// New endpoint and duplicate
// ---------------------------------------------------------------------------

/// Values of the new-endpoint form (re-rendered on errors).
#[derive(Debug, Clone)]
pub(crate) struct NewValues {
    pub display_name: String,
    pub name: String,
    pub path: String,
    /// The group code (empty: the name).
    pub code: String,
    pub description: String,
    pub fhir_version: String,
    pub data_source: String,
    pub adopt_tenant: String,
    pub duplicate_from: String,
    pub duplicate_data: String,
    pub auth_choice: String,
    pub v: FormValues,
    pub val_choice: String,
    pub term_choice: String,
    pub labels: String,
}

impl NewValues {
    fn empty(default_version: &'static str) -> Self {
        let mut spec = EndpointSpec::named(
            helios_endpoints::EndpointName::parse("new").expect("valid"),
            "",
        );
        spec.auth = Some(Default::default());
        spec.validation = Some(Default::default());
        Self {
            display_name: String::new(),
            name: String::new(),
            path: String::new(),
            code: String::new(),
            description: String::new(),
            fhir_version: default_version.to_string(),
            data_source: "empty".into(),
            adopt_tenant: String::new(),
            duplicate_from: String::new(),
            duplicate_data: "none".into(),
            auth_choice: "inherit".into(),
            v: FormValues::from_spec(&spec),
            val_choice: "inherit".into(),
            term_choice: "inherit".into(),
            labels: String::new(),
        }
    }

    fn from_form(form: &Form, default_version: &'static str) -> Self {
        let mut v = Self::empty(default_version);
        let mut spec = EndpointSpec::named(
            helios_endpoints::EndpointName::parse("new").expect("valid"),
            "",
        );
        let mut errs = FieldErrors::new();
        spec.auth = Some(forms::parse_auth(form, None, &mut errs));
        spec.validation = Some(forms::parse_validation(form, &mut errs));
        let mut secrets = super::backend::SecretChanges::new();
        spec.terminology = Some(forms::parse_terminology(
            form,
            None,
            &mut errs,
            &mut secrets,
        ));
        v.v = FormValues::from_spec(&spec);
        v.display_name = form.get("display_name").into();
        v.name = form.get("name").into();
        v.path = form.get("path").into();
        v.code = form.get("code").into();
        v.description = form.get("description").into();
        if !form.get("fhir_version").is_empty() {
            v.fhir_version = form.get("fhir_version").into();
        }
        for (field, value) in [
            (&mut v.data_source, "data_source"),
            (&mut v.adopt_tenant, "adopt_tenant"),
            (&mut v.duplicate_from, "duplicate_from"),
            (&mut v.duplicate_data, "duplicate_data"),
            (&mut v.auth_choice, "auth_choice"),
            (&mut v.val_choice, "val_choice"),
            (&mut v.term_choice, "term_choice"),
        ] {
            if !form.get(value).is_empty() {
                *field = form.get(value).to_string();
            }
        }
        v.labels = form.get("labels").into();
        v
    }
}

/// An endpoint choice in a select.
pub(crate) struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-new.html")]
struct NewPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    nv: NewValues,
    errors: FieldErrors,
    endpoints: Vec<Choice>,
    tenants: Vec<String>,
    env: EnvView,
    versions: Vec<&'static str>,
    server_base: String,
    /// The failed verification that stopped Create (UX-06).
    verify_block: Option<super::verify::ReportView>,
}

impl NewPage {
    fn err(&self, path: &str) -> String {
        self.errors
            .get(path)
            .map(|m| forms::error_message(&self.i18n, m))
            .unwrap_or_default()
    }

    /// The error summary: each problem with its field label and a link that
    /// focuses the field (UX-21, UX-03).
    fn error_links(&self) -> Vec<forms::ErrorLink> {
        forms::error_links(&self.i18n, &self.errors)
    }

    fn bad(&self, path: &str) -> bool {
        self.errors.contains_key(path)
    }

    /// The wizard's steps (manager.js moves the current one).
    fn step_items(&self) -> Vec<helios_ui_chrome::ds::Step> {
        [
            "mgr-new-step-basics",
            "mgr-new-step-data",
            "mgr-new-step-security",
            "mgr-new-step-validation",
            "mgr-new-step-review",
        ]
        .iter()
        .enumerate()
        .map(|(i, k)| {
            helios_ui_chrome::ds::Step::new(self.i18n.t(k), if i == 0 { "current" } else { "todo" })
        })
        .collect()
    }

    fn version_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::version_options(&self.versions, &self.nv.fhir_version)
    }

    fn data_source_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        let mut opts = view::options(
            &self.i18n,
            &[
                ("empty", "mgr-data-empty", "mgr-data-empty-desc"),
                ("adopt", "mgr-data-adopt", "mgr-data-adopt-desc"),
                ("duplicate", "mgr-data-duplicate", "mgr-data-duplicate-desc"),
            ],
            &self.nv.data_source,
        );
        // With every tenant bound to an endpoint there is nothing to adopt:
        // the choice is shown disabled with the reason, instead of leading
        // to a "choose the tenant to adopt" error for a field that is not
        // there (C9).
        if self.tenants.is_empty() {
            if let Some(adopt) = opts.iter_mut().find(|o| o.value == "adopt") {
                adopt.disabled = true;
                adopt.selected = false;
                adopt.desc = self.i18n.t("mgr-data-adopt-none");
            }
        }
        opts
    }

    fn duplicate_data_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::DUPLICATE_DATA, &self.nv.duplicate_data)
    }

    /// Inherit / Own settings of the auth, validation or terminology step.
    fn choice_options(&self, kind: &str) -> Vec<helios_ui_chrome::ds::Opt> {
        let (inherit_desc, own_key, selected) = match kind {
            "auth" => (
                self.i18n.t_arg(
                    "mgr-inherit-auth",
                    "mode",
                    self.i18n.t(self.env.auth_mode_key),
                ),
                "mgr-own-auth-desc",
                &self.nv.auth_choice,
            ),
            "val" => (
                self.i18n.t_arg(
                    "mgr-inherit-validation",
                    "mode",
                    self.i18n.t(self.env.validation_key),
                ),
                "mgr-own-validation-desc",
                &self.nv.val_choice,
            ),
            _ => (
                self.i18n.t_arg(
                    "mgr-inherit-terminology",
                    "url",
                    self.env.terminology_server.clone(),
                ),
                "mgr-own-terminology-desc",
                &self.nv.term_choice,
            ),
        };
        vec![
            helios_ui_chrome::ds::Opt::new("inherit", self.i18n.t("mgr-inherit-label"))
                .desc(inherit_desc)
                .selected(selected == "inherit"),
            helios_ui_chrome::ds::Opt::new("custom", self.i18n.t("mgr-own-settings"))
                .desc(self.i18n.t(own_key))
                .selected(selected == "custom"),
        ]
    }

    fn auth_mode_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::AUTH_MODES, self.nv.v.auth_mode)
    }

    fn validation_mode_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::VALIDATION_MODES, self.nv.v.val_mode)
    }

    fn term_check_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::TERM_CHECKS, self.nv.v.val_terminology)
    }

    fn tenant_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        std::iter::once(helios_ui_chrome::ds::Opt::new("", "—"))
            .chain(self.tenants.iter().map(|t| {
                helios_ui_chrome::ds::Opt::new(t.clone(), t.clone())
                    .selected(*t == self.nv.adopt_tenant)
            }))
            .collect()
    }

    fn endpoint_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        std::iter::once(helios_ui_chrome::ds::Opt::new("", "—"))
            .chain(self.endpoints.iter().map(|e| {
                helios_ui_chrome::ds::Opt::new(e.value.clone(), e.label.clone())
                    .selected(e.value == self.nv.duplicate_from)
            }))
            .collect()
    }

    /// The URL the endpoint will get, as the live hint under Path (G1-32).
    fn url_preview(&self) -> String {
        let seg = if self.nv.path.is_empty() {
            &self.nv.name
        } else {
            &self.nv.path
        };
        format!("{}/{}", self.server_base, seg)
    }
}

/// Tenants of the store not bound to any endpoint ("adopt existing").
async fn unbound_tenants(state: &WebState, endpoints: &[Endpoint]) -> Vec<String> {
    let Some(registry) = &state.tenants else {
        return Vec::new();
    };
    let bound: std::collections::BTreeSet<&str> = endpoints.iter().map(|e| e.tenant_id()).collect();
    registry
        .list_tenants()
        .await
        .map(|records| {
            records
                .into_iter()
                .map(|r| r.id)
                .filter(|id| !bound.contains(id.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

fn default_version_label(state: &WebState) -> &'static str {
    state.fhir_version.as_str()
}

async fn new_response(state: &WebState, c: Ctx, nv: NewValues, errors: FieldErrors) -> Response {
    new_response_full(state, c, nv, errors, None).await
}

async fn new_response_full(
    state: &WebState,
    c: Ctx,
    nv: NewValues,
    errors: FieldErrors,
    verify_block: Option<super::verify::ReportView>,
) -> Response {
    let endpoints = c.runtime.backend.list().await.unwrap_or_default();
    let tenants = unbound_tenants(state, &endpoints).await;
    let code = if errors.is_empty() && verify_block.is_none() {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    let mut response = render(NewPage {
        nv,
        errors,
        verify_block,
        endpoints: endpoints
            .iter()
            .map(|e| Choice {
                value: e.name().to_string(),
                label: format!("{} ({})", e.spec.display_name, e.name()),
            })
            .collect(),
        tenants,
        env: EnvView::new(&c.env),
        versions: enabled_versions(),
        server_base: c.server_base.clone(),
        status: c.status,
        i18n: c.i18n,
        active_page: "overview",
    });
    *response.status_mut() = code;
    response
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct NewQuery {
    #[serde(default)]
    from: Option<String>,
}

pub(crate) async fn new_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Query(q): Query<NewQuery>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    if !c.can_admin_server() {
        return forbidden(c);
    }
    let mut nv = NewValues::empty(default_version_label(&state));
    if let Some(from) = q.from {
        nv.data_source = "duplicate".into();
        nv.duplicate_from = from;
    }
    new_response(&state, c, nv, FieldErrors::new()).await
}

pub(crate) async fn create(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    body: Bytes,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    if !c.can_admin_server() {
        return forbidden(c);
    }
    let mut form = Form::parse(&body);
    // Configure-then-verify on Create (UX-02/03/06): the JWKS URL comes from
    // discovery when left empty; a failing token configuration needs an
    // explicit "Create anyway".
    if form.get("auth_choice") == "custom" && !form.get("auth_issuer").is_empty() {
        let mut errs = FieldErrors::new();
        let mut auth = forms::parse_auth(&form, None, &mut errs);
        let blocked =
            verify_before_save(&c, None, Some(&mut auth), form.checked("verify_override")).await;
        if let Some(jwks) = auth.jwks_url.as_deref()
            && form.get("auth_jwks_url").is_empty()
        {
            form.set("auth_jwks_url", jwks);
        }
        if let Some(block) = blocked {
            let nv = NewValues::from_form(&form, default_version_label(&state));
            if let Err(errors) = forms::parse_new(&form) {
                return new_response(&state, c, nv, errors).await;
            }
            return new_response_full(&state, c, nv, FieldErrors::new(), Some(block)).await;
        }
    }
    let nv = NewValues::from_form(&form, default_version_label(&state));
    let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
    let parsed = match forms::parse_new(&form) {
        Ok(p) => p,
        Err(errors) => return new_response(&state, c, nv, errors).await,
    };
    let result = match parsed {
        NewEndpoint::Create(spec, secrets) => c
            .runtime
            .backend
            .create(*spec, secrets, &actor)
            .await
            .map(|e| e.name().to_string()),
        NewEndpoint::Duplicate { source, request } => c
            .runtime
            .backend
            .duplicate(&source, request, &actor)
            .await
            .map(|o| o.endpoint),
    };
    match result {
        Ok(name) => Redirect::to(&format!("/ui/e/{name}?created=1")).into_response(),
        Err(BackendError::NotImplemented) => {
            let mut errors = FieldErrors::new();
            errors.insert("dataSource".into(), c.i18n.t("mgr-duplicate-unavailable"));
            new_response(&state, c, nv, errors).await
        }
        Err(err @ BackendError::Unavailable(_)) => unavailable(c, &err),
        Err(err) => {
            let errors = err.field_errors_for(|n| c.sees(n));
            new_response(&state, c, nv, errors).await
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct CheckQuery {
    #[serde(default)]
    name: String,
    #[serde(default)]
    path: String,
}

#[derive(Template)]
#[template(path = "partials/manager/availability.html")]
struct Availability {
    ok: bool,
    message: String,
    url: String,
}

/// `GET /ui/endpoints/check?name=&path=` — live availability of a name/path.
pub(crate) async fn check_name(
    State(state): State<WebState>,
    locale: RequestLocale,
    Query(q): Query<CheckQuery>,
) -> Response {
    let i18n = I18n::new(locale);
    let name = q.name.trim();
    let path = if q.path.trim().is_empty() {
        name
    } else {
        q.path.trim()
    };
    let endpoints = runtime(&state).backend.list().await.unwrap_or_default();
    let (ok, message) = if name.is_empty() {
        (false, i18n.t("mgr-check-empty"))
    } else if let Err(e) = helios_endpoints::EndpointName::parse(name) {
        (false, e.to_string())
    } else if name == helios_endpoints::DEFAULT_ENDPOINT_NAME {
        (false, i18n.t("mgr-check-default"))
    } else if let Err(e) = helios_endpoints::EndpointPath::parse(path) {
        (false, e.to_string())
    } else if let Some(by) = endpoints
        .iter()
        .find(|e| e.name() == name || e.spec.path.as_str() == path || e.tenant_id() == name)
    {
        (
            false,
            i18n.t_arg("mgr-check-taken", "endpoint", by.name().to_string()),
        )
    } else {
        (true, i18n.t("mgr-check-available"))
    };
    render(Availability {
        ok,
        message,
        url: format!("{}/{path}", state.public_base_url.trim_end_matches('/')),
    })
}

#[derive(Template)]
#[template(path = "partials/manager/new-preview.html")]
struct NewPreview {
    i18n: I18n,
    json: String,
    errors: FieldErrors,
    warnings: Vec<&'static str>,
    duplicate: bool,
    summary: Vec<ReviewRow>,
}

impl NewPreview {
    fn error_links(&self) -> Vec<forms::ErrorLink> {
        forms::error_links(&self.i18n, &self.errors)
    }
}

/// `POST /ui/endpoints/preview` — the wizard's review step.
pub(crate) async fn preview_new(
    State(state): State<WebState>,
    locale: RequestLocale,
    body: Bytes,
) -> Response {
    let i18n = I18n::new(locale);
    let mut form = Form::parse(&body);
    // As Create does (UX-03): an empty JWKS URL is the one discovery names.
    if form.get("auth_choice") == "custom"
        && !form.get("auth_issuer").is_empty()
        && form.get("auth_jwks_url").is_empty()
    {
        let mut errs = FieldErrors::new();
        let auth = forms::parse_auth(&form, None, &mut errs);
        if let Ok(report) = runtime(&state).backend.verify_auth(None, &auth, None).await
            && let Some(jwks) = report.suggestions.get("jwksUrl")
        {
            form.set("auth_jwks_url", jwks);
        }
    }
    let others = runtime(&state).backend.list().await.unwrap_or_default();
    let other_specs: Vec<&EndpointSpec> = others.iter().map(|o| &o.spec).collect();
    let mut summary = Vec::new();
    let (json, errors, warnings, duplicate) = match forms::parse_new(&form) {
        Ok(NewEndpoint::Create(spec, _)) => {
            summary = review_rows(&i18n, &spec);
            (
                serde_json::to_string_pretty(&redacted_spec(&spec)).unwrap_or_default(),
                FieldErrors::new(),
                forms::warnings(&spec, &other_specs),
                false,
            )
        }
        Ok(NewEndpoint::Duplicate { source, request }) => (
            serde_json::to_string_pretty(&serde_json::json!({
                "duplicateOf": source,
                "request": request,
            }))
            .unwrap_or_default(),
            FieldErrors::new(),
            Vec::new(),
            true,
        ),
        Err(errors) => (String::new(), errors, Vec::new(), false),
    };
    render(NewPreview {
        i18n,
        json,
        errors,
        warnings,
        duplicate,
        summary,
    })
}

/// One line of the wizard's readable review (UX-22): step, label, value.
pub(crate) struct ReviewRow {
    pub step: usize,
    pub label: String,
    pub value: String,
}

fn review_rows(i18n: &I18n, spec: &EndpointSpec) -> Vec<ReviewRow> {
    let row = |step: usize, key: &str, value: String| ReviewRow {
        step,
        label: i18n.t(key),
        value,
    };
    let inherited = i18n.t("mgr-inherit-label");
    let mut rows = vec![
        row(0, "mgr-field-display-name", spec.display_name.clone()),
        row(0, "mgr-field-name", spec.name.to_string()),
        row(
            0,
            "mgr-field-path",
            if spec.path.is_root() {
                "/".into()
            } else {
                format!("/{}", spec.path.as_str())
            },
        ),
        row(
            1,
            "mgr-field-fhir-version",
            release_label(spec.fhir_version).to_string(),
        ),
    ];
    match &spec.auth {
        None => rows.push(row(2, "mgr-field-auth-mode", inherited.clone())),
        Some(a) => {
            rows.push(row(
                2,
                "mgr-field-auth-mode",
                i18n.t(view::auth_mode_key(a.mode)),
            ));
            if a.mode != AuthMode::Off {
                rows.push(row(
                    2,
                    "mgr-field-issuer",
                    a.issuer.clone().unwrap_or_default(),
                ));
                rows.push(row(
                    2,
                    "mgr-field-audience",
                    a.audience.clone().unwrap_or_else(|| "—".into()),
                ));
                rows.push(row(
                    2,
                    "mgr-field-jwks",
                    a.jwks_url.clone().unwrap_or_default(),
                ));
            }
        }
    }
    rows.push(row(
        3,
        "mgr-field-validation-mode",
        match &spec.validation {
            None => inherited.clone(),
            Some(v) => format!("{:?}", v.mode).to_lowercase(),
        },
    ));
    rows.push(row(
        3,
        "mgr-term-server",
        match &spec.terminology {
            None => inherited,
            Some(t) => t.server_url.clone().unwrap_or_default(),
        },
    ));
    rows
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-duplicate.html")]
struct DuplicatePage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    suggested: String,
    suggested_display: String,
    errors: FieldErrors,
    can_admin: bool,
    /// The form as sent (kept across a refused submit).
    data_choice: String,
    packages: bool,
    auth: bool,
    keep_in_sync: bool,
    /// The target tenant still holds data.
    leftover: Option<LeftoverNotice>,
}

/// The duplicate dialog's "target tenant holds data" notice.
pub(crate) struct LeftoverNotice {
    pub tenant: String,
    pub resources: String,
    /// The deleted endpoint the data came from; empty: from no endpoint.
    pub endpoint: String,
    /// Whether "purge and continue" is offered.
    pub purgeable: bool,
    /// A free name to pick instead.
    pub alternative: String,
}

impl DuplicatePage {
    fn err(&self, path: &str) -> String {
        self.errors
            .get(path)
            .map(|m| forms::error_message(&self.i18n, m))
            .unwrap_or_default()
    }

    fn data_options(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        view::options(&self.i18n, &view::DUPLICATE_DATA, &self.data_choice)
    }

    fn leftover_text(&self, l: &LeftoverNotice) -> String {
        if l.purgeable {
            self.i18n.t_arg3(
                "mgr-dup-leftover",
                "tenant",
                l.tenant.clone(),
                "count",
                l.resources.clone(),
                "endpoint",
                l.endpoint.clone(),
            )
        } else {
            self.i18n.t_arg2(
                "mgr-dup-unbound-data",
                "tenant",
                l.tenant.clone(),
                "count",
                l.resources.clone(),
            )
        }
    }
}

pub(crate) async fn duplicate_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(ep): Path<String>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    let can_admin = c.can_admin_server();
    let base = if e.spec.is_default() {
        "default-copy".to_string()
    } else {
        format!("{}-copy", e.name())
    };
    // Skip names whose tenant is taken or still holds data.
    let live = c.runtime.backend.list().await.unwrap_or_default();
    let suggested =
        super::lifecycle::free_name(c.runtime.backend.as_ref(), &live, &base, false).await;
    render(DuplicatePage {
        data_choice: "none".into(),
        packages: true,
        auth: false, // unchecked: a copied audience makes tokens interchangeable (G2-21)
        keep_in_sync: false,
        leftover: None,
        head: c.head(&e),
        suggested_display: c
            .i18n
            .t_arg("mgr-copy-of", "name", e.spec.display_name.clone()),
        suggested,
        errors: FieldErrors::new(),
        can_admin,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-config",
    })
}

pub(crate) async fn duplicate(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path(ep): Path<String>,
    body: Bytes,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !c.can_admin_server() {
        return forbidden(c);
    }
    let form = Form::parse(&body);
    // Reuse the new-endpoint parser with the source fixed.
    let mut pairs: Vec<(String, String)> = form_urlencoded::parse(&body)
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    pairs.push(("data_source".into(), "duplicate".into()));
    pairs.push(("duplicate_from".into(), ep.clone()));
    let encoded = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish();
    let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
    let purge_leftover = form.get("purge_leftover") == "1";
    let mut leftover = None;
    let errors = match forms::parse_new(&Form::parse(encoded.as_bytes())) {
        Ok(NewEndpoint::Duplicate { source, request }) => {
            match c
                .runtime
                .backend
                .duplicate_with(&source, request, purge_leftover, &actor)
                .await
            {
                Ok(o) => {
                    return Redirect::to(&format!("/ui/e/{}?created=1", o.endpoint))
                        .into_response();
                }
                Err(BackendError::NotImplemented) => {
                    let mut m = FieldErrors::new();
                    m.insert(String::new(), c.i18n.t("mgr-duplicate-unavailable"));
                    m
                }
                Err(BackendError::TenantHoldsData {
                    tenant,
                    resources,
                    deleted_endpoints,
                }) => {
                    let live = c.runtime.backend.list().await.unwrap_or_default();
                    let alternative = super::lifecycle::free_name(
                        c.runtime.backend.as_ref(),
                        &live,
                        &tenant,
                        true,
                    )
                    .await;
                    let endpoint = deleted_endpoints.first().cloned().unwrap_or_default();
                    let mut m = FieldErrors::new();
                    m.insert(
                        "name".into(),
                        c.i18n.t_arg2(
                            "mgr-dup-tenant-holds-short",
                            "tenant",
                            tenant.clone(),
                            "count",
                            c.i18n.num(resources),
                        ),
                    );
                    leftover = Some(LeftoverNotice {
                        purgeable: !endpoint.is_empty(),
                        resources: c.i18n.num(resources),
                        tenant,
                        endpoint,
                        alternative,
                    });
                    m
                }
                Err(BackendError::Duplicate { field, value, by })
                    if field == "storage.tenantId" || field == "path" =>
                {
                    // The form has one name field: name = path = tenant.
                    let mut m = FieldErrors::new();
                    let message = if c.sees(&by) {
                        c.i18n
                            .t_arg2("mgr-dup-tenant-in-use", "tenant", value, "endpoint", by)
                    } else {
                        c.i18n
                            .t_arg("mgr-dup-tenant-in-use-hidden", "tenant", value)
                    };
                    m.insert("name".into(), message);
                    m
                }
                Err(err) => err.field_errors_for(|n| c.sees(n)),
            }
        }
        Ok(_) => FieldErrors::new(),
        Err(errs) => errs,
    };
    let can_admin = c.can_admin_server();
    let data_choice = match form.get("duplicate_data") {
        v @ ("current" | "history") => v.to_string(),
        _ => "none".to_string(),
    };
    let mut response = render(DuplicatePage {
        data_choice,
        packages: form.checked("duplicate_packages"),
        auth: form.checked("duplicate_auth"),
        keep_in_sync: form.checked("duplicate_keep_in_sync"),
        leftover,
        head: c.head(&e),
        suggested: form.get("name").to_string(),
        suggested_display: form.get("display_name").to_string(),
        errors,
        can_admin,
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-config",
    });
    *response.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    response
}

// ---------------------------------------------------------------------------
// About
// ---------------------------------------------------------------------------

/// A third-party component listed on the About page.
pub(crate) struct License {
    pub name: &'static str,
    pub license: &'static str,
    pub url: &'static str,
}

const LICENSES: &[License] = &[
    License {
        name: "Helios FHIR Server",
        license: "MIT",
        url: "https://github.com/HeliosSoftware/hfs",
    },
    License {
        name: "htmx 2.0.4",
        license: "0BSD",
        url: "https://htmx.org",
    },
    License {
        name: "CodeMirror 6",
        license: "MIT",
        url: "https://codemirror.net",
    },
    License {
        name: "Figtree",
        license: "SIL OFL 1.1",
        url: "https://github.com/erikdkennedy/figtree",
    },
    License {
        name: "axum",
        license: "MIT",
        url: "https://github.com/tokio-rs/axum",
    },
    License {
        name: "Askama",
        license: "MIT / Apache-2.0",
        url: "https://github.com/askama-rs/askama",
    },
    License {
        name: "Project Fluent",
        license: "MIT / Apache-2.0",
        url: "https://projectfluent.org",
    },
];

#[derive(Template)]
#[template(path = "pages/manager/about.html")]
struct AboutPage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    licenses: &'static [License],
    endpoints: Option<usize>,
    default_version: &'static str,
}

pub(crate) async fn about(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    console: Option<axum::Extension<Arc<helios_admin_auth::console::ConsoleAuth>>>,
    principal: Option<axum::Extension<helios_endpoints::ConsolePrincipal>>,
) -> Response {
    // A public page: the count of the endpoints the visitor may see, none
    // before console sign-in.
    let endpoints = match &state.manager {
        Some(_) if console.is_some() && principal.is_none() => None,
        Some(m) => Some(
            m.registry
                .snapshot()
                .endpoints()
                .iter()
                .filter(|e| rt.nav.sees(e.name()))
                .count(),
        ),
        None => Some(1),
    };
    render(AboutPage {
        status: current_status(&state, rv.0, &rt),
        i18n: I18n::new(locale),
        active_page: "about",
        licenses: LICENSES,
        endpoints,
        default_version: release_label(match state.fhir_version.as_str() {
            "R4B" => FhirRelease::R4B,
            "R5" => FhirRelease::R5,
            "R6" => FhirRelease::R6,
            _ => FhirRelease::R4,
        }),
    })
}

/// Sync jobs for the manager pages: the backend's own, else those of the
/// installed sync service.
pub(crate) async fn sync_jobs_of(
    backend: &Arc<dyn ManagerBackend>,
) -> Result<Vec<SyncJobView>, BackendError> {
    if !backend.sync_available()
        && let Some(views) = crate::sync_pages::service_job_views().await
    {
        return Ok(views);
    }
    backend.sync_jobs().await
}

/// Whether sync is available to the manager pages (backend or service).
fn sync_on(backend: &dyn ManagerBackend) -> bool {
    backend.sync_available() || crate::sync_pages::service_available()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_activity_stays_near_the_height_of_its_neighbour() {
        assert_eq!(home_activity_rows(0), 4);
        assert_eq!(home_activity_rows(1), 4);
        assert_eq!(home_activity_rows(2), 5);
        assert_eq!(home_activity_rows(5), 6);
    }

    #[test]
    fn audit_rows_read_the_useful_fields() {
        let bundle = serde_json::json!({"entry": [
            {"resource": {"resourceType": "AuditEvent", "recorded": "2026-11-20T01:02:03Z",
              "type": {"code": "rest", "display": "RESTful Operation"},
              "subtype": [{"code": "create"}], "action": "C", "outcome": "0",
              "agent": [{"who": {"display": "admin"}}],
              "entity": [{"what": {"reference": "Patient/1"}}]}},
            {"resource": {"resourceType": "AuditEvent", "recorded": "2026-11-20T01:02:04Z",
              "type": {"code": "rest"}, "outcome": "8",
              "agent": [{"name": "svc"}], "entity": [{"description": "Endpoint/lab"}]}},
            {"search": {"mode": "outcome"}, "resource": {"resourceType": "OperationOutcome",
              "issue": [{"severity": "warning", "code": "not-supported"}]}}
        ]});
        let rows = audit_rows(&bundle);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "create");
        assert_eq!(rows[0].at, "2026-11-20 01:02:03 UTC");
        assert!(rows[0].outcome_ok);
        assert_eq!(rows[0].what, "Patient/1");
        assert_eq!(rows[1].kind, "rest");
        assert!(!rows[1].outcome_ok);
        assert_eq!(rows[1].agent, "svc");
        assert_eq!(rows[1].what, "Endpoint/lab");
        assert!(audit_rows(&serde_json::json!({})).is_empty());
    }

    /// "Who" always shows the stable subject next to the name the actor
    /// controls — for older events from `who.identifier` — so nobody passes
    /// for "admin" by choosing that display name.
    #[test]
    fn audit_who_shows_the_subject_with_the_name() {
        let ev = |agent: serde_json::Value| {
            audit_rows(&serde_json::json!({"entry": [{"resource": {
                "resourceType": "AuditEvent", "agent": [agent]}}]}))
            .remove(0)
            .agent
        };
        // An older event: a chosen display name and the subject identifier.
        assert_eq!(
            ev(serde_json::json!({"who": {"display": "admin",
                "identifier": {"value": "oidc:https://idp|mallory"}}})),
            "admin (oidc:https://idp|mallory)"
        );
        // A new event renders `Name (subject)` itself: not doubled.
        assert_eq!(
            ev(serde_json::json!({"who": {"display": "Alice (local:alice)",
                "identifier": {"value": "local:alice"}}})),
            "Alice (local:alice)"
        );
        // The subject alone.
        assert_eq!(
            ev(serde_json::json!({"who": {"identifier": {"value": "admin"}}})),
            "admin"
        );
        assert_eq!(who_with_subject("", ""), "");
    }

    #[test]
    fn form_values_round_trip_through_forms() {
        let mut spec =
            EndpointSpec::named(helios_endpoints::EndpointName::parse("lab").unwrap(), "Lab");
        spec.auth = Some(helios_endpoints::EndpointAuth {
            mode: AuthMode::Full,
            issuer: Some("https://i.example".into()),
            jwks_url: Some("https://i.example/certs".into()),
            audience: Some("aud".into()),
            ..Default::default()
        });
        let v = FormValues::from_spec(&spec);
        assert!(!v.auth_inherit && v.cors_inherit && v.val_inherit);
        // Inherited sections show the server's values, explicit ones keep theirs.
        let env = view::EnvDefaults::from_lookup(|k| match k {
            "HFS_VALIDATION_MODE" => Some("log".into()),
            "HFS_VALIDATION_TERMINOLOGY" => Some("remote".into()),
            "HFS_AUTH_MODE" => Some("write-protect".into()),
            "HFS_TERMINOLOGY_SERVER" => Some("http://hts:8090".into()),
            _ => None,
        });
        let w = FormValues::from_spec(&spec).with_inherited(&env);
        assert_eq!((w.val_mode, w.val_terminology), ("log", "remote"));
        assert_eq!(w.term_server_url, "http://hts:8090");
        assert_eq!(
            w.auth_mode, "full",
            "an explicit auth section is not overridden"
        );
        assert_eq!(v.auth_mode, "full");
        assert_eq!(v.path, "lab");
        let health = health_tiles(&ServerHealth::default());
        assert_eq!(health.len(), 5);
        assert!(health.iter().all(|t| !t.tone.is_empty()));
    }
}
