//! The FHIR server manager console (design `docs/design/fhir-server-manager.md`
//! §10, package P5).
//!
//! With a [`ManagerRuntime`] installed ([`set_manager`], called by the `hfs`
//! wiring when `HFS_MANAGER=on`), the console becomes a manager of many FHIR
//! endpoints:
//!
//! * `/ui` — overview of every endpoint ([`pages::overview`]);
//! * `/ui/endpoints/new` — create an endpoint;
//! * `/ui/e/{endpoint}` — one endpoint's home, and its configuration pages
//!   (`config`, `security`, `validation`, `terminology`), `sync`, `audit`,
//!   `history`, `duplicate`;
//! * `/ui/e/{endpoint}/data/…` — every pre-existing data page (resources,
//!   editor, batch, `$validate`, bulk, SQL on FHIR, conformance…), scoped to
//!   the endpoint by [`scope`], which rewrites the address onto the
//!   unchanged handler and stamps the endpoint's tenant, FHIR release and
//!   API base on the request;
//! * `/ui/e/{endpoint}/provisioning` — a duplicated endpoint's copy
//!   progress, polled by its card and its home ([`provisioning`]);
//! * `/ui/about` — product, version and attribution.
//!
//! Old addresses (`/ui/resources`, …) answer `302` to the endpoint the
//! visitor came from, else the default endpoint.
//!
//! Without a runtime the console renders exactly as before (D-18).

pub mod backend;
pub(crate) mod forms;
pub(crate) mod lifecycle;
pub mod nav;
pub(crate) mod pages;
pub(crate) mod provisioning;
pub(crate) mod scope;
pub(crate) mod switch;
/// Verify panels: the checklist view of a verification report.
pub(crate) mod verify;
/// Verify panels: their routes.
pub(crate) mod verify_pages;
pub(crate) mod view;

use std::sync::{Arc, RwLock};

use helios_endpoints::{
    ConsolePrincipal, ConsoleRole, Endpoint, EndpointRegistry, EndpointSnapshot, EndpointSpec,
    FhirRelease,
};

pub use backend::{
    BackendError, DeleteOutcome, DuplicateOutcome, EndpointStats, HealthState, LeftoverData,
    ManagerBackend, PeerAuth, PeerRole, ProbeLine, SecretChange, SecretChanges, ServerHealth,
    SnapshotBackend, StoreBackend, SyncJobView, SyncPeerVerifyRequest, TenantUsage, VerifyReport,
    VerifyStatus, VerifyStep, probe_terminology, sorted_counts,
};
pub use scope::EndpointScope;

/// The P0 contracts the manager speaks, re-exported so a host wiring the
/// console (the `hfs` binary) needs no direct dependency.
pub use helios_endpoints;

/// How browser and self-calls reach a named endpoint's FHIR API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EndpointRouting {
    /// The P1 dispatcher serves `{HFS_BASE_URL}/{path}/…` (`HFS_MANAGER=on`
    /// with package P1): calls go to the endpoint's own base.
    #[default]
    Dispatcher,
    /// No dispatcher: calls go to the server base with `X-Tenant-ID` set to
    /// the endpoint's tenant (development and the pre-P1 integration).
    TenantHeader,
}

/// Everything the manager console needs, installed once at startup.
#[derive(Clone)]
pub struct ManagerRuntime {
    /// Data port.
    pub backend: Arc<dyn ManagerBackend>,
    /// Live routing snapshot: resolves `/ui/e/{endpoint}` synchronously.
    pub registry: Arc<EndpointRegistry>,
    /// How endpoint APIs are addressed.
    pub routing: EndpointRouting,
}

impl ManagerRuntime {
    /// A runtime over a backend and the registry it keeps current.
    pub fn new(backend: Arc<dyn ManagerBackend>, registry: Arc<EndpointRegistry>) -> Self {
        Self {
            backend,
            registry,
            routing: EndpointRouting::Dispatcher,
        }
    }

    /// Selects how endpoint APIs are addressed.
    pub fn with_routing(mut self, routing: EndpointRouting) -> Self {
        self.routing = routing;
        self
    }

    /// The read-only "default endpoint only" runtime of a deployment without
    /// an endpoint store.
    pub fn default_only(default_tenant: &str, fhir_version: FhirRelease) -> Self {
        let endpoint = Endpoint {
            id: "default".into(),
            revision: 1,
            spec: EndpointSpec::default_endpoint(default_tenant, fhir_version),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
            created_by: None,
            updated_by: None,
        };
        let snapshot =
            EndpointSnapshot::new(1, vec![endpoint]).expect("the default endpoint alone is valid");
        let registry = Arc::new(EndpointRegistry::new(snapshot));
        let backend = Arc::new(SnapshotBackend::new(registry.snapshot()));
        Self::new(backend, registry).with_routing(EndpointRouting::TenantHeader)
    }
}

static MANAGER: RwLock<Option<ManagerRuntime>> = RwLock::new(None);

/// Installs the manager console. Called once by the server before the UI is
/// mounted (the mount captures it); the most recent call wins.
pub fn set_manager(runtime: ManagerRuntime) {
    *MANAGER.write().unwrap_or_else(|p| p.into_inner()) = Some(runtime);
}

/// Removes an installed manager (tests).
#[doc(hidden)]
pub fn clear_manager() {
    *MANAGER.write().unwrap_or_else(|p| p.into_inner()) = None;
}

pub(crate) fn installed() -> Option<Arc<ManagerRuntime>> {
    MANAGER
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .map(Arc::new)
}

/// The console role of a request: the P3 [`ConsolePrincipal`] when the
/// console guard stamped one; otherwise (until P3 lands, and in `none` mode)
/// `admin` when no administrator password gate is configured or an
/// administrator is signed in, else `viewer`.
pub(crate) fn role_of(
    parts: &axum::http::Extensions,
    gate_open: bool,
    admin_signed_in: bool,
    endpoint: Option<&Endpoint>,
) -> ConsoleRole {
    if let Some(principal) = parts.get::<ConsolePrincipal>() {
        // What the page may offer; the console gate has already decided
        // whether the request may be served at all. No role (a `user` off
        // any endpoint) shows the least: viewer.
        let role = match endpoint {
            Some(e) => principal.role_for(e.name()),
            None => principal.role.implied_server_role(),
        };
        return role.unwrap_or(ConsoleRole::Viewer);
    }
    if gate_open || admin_signed_in {
        ConsoleRole::Admin
    } else {
        ConsoleRole::Viewer
    }
}

/// The console gate's own verdict on a `GET` of `href` (a console
/// address; `/ui/e/{ep}/data/X` is the data page `/ui/X` on `ep`, as the
/// dispatcher makes it): `principal`'s roles, else `fallback` (no console
/// sign-in: the administrator gate's role) for every rule.
pub(crate) fn gate_allows(
    principal: Option<&ConsolePrincipal>,
    fallback: ConsoleRole,
    href: &str,
) -> bool {
    use helios_admin_auth::console::access::{Requirement, scoped_requirement};
    let href = href.split(['?', '#']).next().unwrap_or(href);
    let (path, scoped) = match scope::split_endpoint_path(href) {
        Some((ep, rest)) => match rest.strip_prefix("/data") {
            Some("") | Some("/") => ("/ui/dashboard".to_string(), Some(ep)),
            Some(data) if data.starts_with('/') => (format!("/ui{data}"), Some(ep)),
            _ => (href.to_string(), Some(ep)),
        },
        None => (href.to_string(), None),
    };
    let Some(req) = scoped_requirement(&axum::http::Method::GET, &path, scoped) else {
        return true;
    };
    match principal {
        Some(p) => match req {
            Requirement::Public | Requirement::Console => true,
            Requirement::SignedIn => p.via != helios_endpoints::console::ConsoleVia::Anonymous,
            Requirement::System(r) => p.role >= r,
            Requirement::EndpointRole(ep, r) => p.has_on(&ep, r),
        },
        None => match req {
            Requirement::Public | Requirement::Console | Requirement::SignedIn => true,
            Requirement::System(helios_endpoints::SystemRole::SystemAdmin) => {
                fallback == ConsoleRole::Admin
            }
            Requirement::System(_) => true,
            Requirement::EndpointRole(_, r) => fallback >= r,
        },
    }
}

/// The console session's CSRF synchronizer token (design §7.3): P3's type,
/// stamped by the console gate, which accepts it as `X-CSRF-Token` or form
/// field `_csrf`. The layout emits `<meta name="csrf-token">`, htmx sends it
/// as `X-CSRF-Token` and every manager form carries it as `_csrf`.
pub use helios_admin_auth::console::guard::CsrfToken;

/// An endpoint as the sidebar's switcher shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EndpointChip {
    pub name: String,
    pub display: String,
    pub initials: String,
    pub tone: &'static str,
    pub status_key: &'static str,
    pub href: String,
    /// The endpoint's URL path under the FHIR base (`/` for the default).
    pub path: String,
    /// The endpoint's FHIR release (`R4`, `R4B`, …), shown next to the path.
    pub fhir_version: &'static str,
    pub serving: bool,
}

impl EndpointChip {
    fn new(e: &Endpoint) -> Self {
        let badge = view::status_badge(e.spec.status);
        let display = e.spec.display_name.clone();
        let initials = helios_ui_chrome::avatar_initials(&display);
        Self {
            name: e.name().to_string(),
            initials: if initials.is_empty() {
                "?".into()
            } else {
                initials
            },
            display,
            tone: badge.tone,
            status_key: badge.key,
            href: format!("/ui/e/{}", e.name()),
            path: if e.spec.path.is_root() {
                "/".to_string()
            } else {
                format!("/{}", e.spec.path.as_str())
            },
            fhir_version: forms::release_label(e.spec.fhir_version),
            serving: e.spec.status.is_serving(),
        }
    }
}

/// The roles of a request for the sidebar and the terminology section:
/// system, on one endpoint, and terminology (the higher of the implied role
/// and the `terminology` binding, design §7.2).
pub(crate) fn nav_roles(
    parts: &axum::http::Extensions,
    gate_open: bool,
    admin_signed_in: bool,
    endpoint: Option<&str>,
) -> nav::NavRoles {
    if let Some(principal) = parts.get::<ConsolePrincipal>() {
        let implied = principal.role.implied_server_role();
        return nav::NavRoles {
            system: principal.role,
            global: implied,
            endpoint: endpoint.map_or(implied, |e| principal.role_for(e)),
            terminology: principal.role_for(TERMINOLOGY_BINDING),
        };
    }
    nav::NavRoles::of_system(if gate_open || admin_signed_in {
        helios_endpoints::SystemRole::SystemAdmin
    } else {
        helios_endpoints::SystemRole::Auditor
    })
}

/// The role-binding scope that raises (or sets) a user's role on the
/// terminology section only (hm-0012; `terminology` is a reserved endpoint
/// name, so the binding never collides with an endpoint).
pub const TERMINOLOGY_BINDING: &str = "terminology";

/// Cookie remembering the endpoint the sidebar shows on pages outside any
/// endpoint (Overview, Terminology, Server, Settings), so the sidebar does
/// not change shape when moving between sections.
pub const NAV_ENDPOINT_COOKIE: &str = "hm_ep";

/// What the layout needs from the manager on every page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManagerChrome {
    /// Sidebar sections.
    pub nav: Vec<nav::NavGroup>,
    /// The sidebar's context key (endpoint, role, sections).
    pub nav_key: String,
    /// The endpoint the sidebar shows (in scope, else remembered).
    pub nav_endpoint: Option<EndpointChip>,
    /// The endpoint in scope.
    pub endpoint: Option<EndpointChip>,
    /// The endpoints the requester can see, for the switcher.
    pub endpoints: Vec<EndpointChip>,
    /// The requester's role.
    pub role: ConsoleRole,
}

impl ManagerChrome {
    pub(crate) fn new(
        runtime: &ManagerRuntime,
        scope: Option<&EndpointScope>,
        role: ConsoleRole,
        nav_ctx: &crate::NavCtx,
    ) -> Self {
        let snapshot = runtime.registry.snapshot();
        // `nav_ctx.endpoint` was chosen among the visible endpoints only
        // (`resolve_prefs`).
        let nav_endpoint = match scope {
            Some(s) => Some(EndpointChip::new(&s.endpoint)),
            None => nav_ctx
                .endpoint
                .as_deref()
                .and_then(|name| snapshot.endpoints().iter().find(|e| e.name() == name))
                .map(|e| EndpointChip::new(e)),
        };
        let ep_name = nav_endpoint.as_ref().map(|c| c.name.clone());
        let key_extra = format!("{}|{}", nav_ctx.key_extra, nav_ctx.roles.key());
        Self {
            nav: nav::build(ep_name.as_deref(), nav_ctx.roles),
            nav_key: nav::nav_key(ep_name.as_deref(), nav_ctx.roles.key_role(), &key_extra),
            nav_endpoint,
            endpoint: scope.map(|s| EndpointChip::new(&s.endpoint)),
            endpoints: snapshot
                .endpoints()
                .iter()
                .filter(|e| {
                    nav_ctx
                        .visible
                        .as_ref()
                        .is_none_or(|v| v.contains(e.name()))
                })
                .map(|e| EndpointChip::new(e))
                .collect(),
            role,
        }
    }
}
