//! What each console request needs (design §7.2; two-axis roles of the
//! user and permission design, phase 1).
//!
//! Two axes ([`helios_endpoints::console`]): a **system role** (`user`,
//! `auditor`, `system-admin`) and a **server role** per endpoint
//! (`viewer`, `editor`, `admin`). The effective server role on an endpoint
//! is [`ConsolePrincipal::role_for`]; `None` means the endpoint does not
//! exist for that user, and every surface answers `404` ([`Requirement::EndpointRole`]
//! is never a `403` for an unassigned endpoint), so a user cannot learn the
//! names of endpoints they are not assigned to.
//!
//! | Route | Requirement |
//! |---|---|
//! | sign-in flow, assets, about | public |
//! | `/ui/account/**` | any signed-in user (not an anonymous visitor) |
//! | overview `/ui`, console search `/ui/find`, activity chip, design gallery, previews, per-browser preferences, the Terminology section (it checks its own role) | any console user, `user` included (each page shows only what the user may see) |
//! | the users page `/ui/settings/users` | auditor to read, system-admin to change |
//! | server administration: `/ui/settings/**` (users, roles, sign-in), `/ui/endpoints/**` (create), IG Packages, Tenants, Bulk Import/Export, SQL Export, leftover data | system-admin |
//! | built-in authorization servers `/ui/idp/**` | system-admin |
//! | a user's resource access `/ui/idp/{realm}/users/{user}/access[/…]` | auditor to read, system-admin to change |
//! | sync jobs `/ui/sync/**`, `/ui/status`, the tenant picker | auditor to read, system-admin to change |
//! | `/ui/e/{ep}/{delete,duplicate}`, `/ui/e/{ep}/provisioning/{action}` | system-admin (creating and deleting endpoints) |
//! | `/ui/e/{ep}/**` other writes (settings, status, verification) | admin on `ep` |
//! | `/ui/e/{ep}/**` reads | viewer on `ep` |
//! | endpoint data pages (`/ui/resources`, editor, batch, SQL on FHIR, …): reached as `/ui/e/{ep}/data/…` | viewer on `ep` to read and preview, editor on `ep` to write |
//! | anything not listed | system-admin (fail closed; the route inventory test refuses a registered route that falls here) |
//!
//! The admin API's rules are [`admin_api_requirement`].

use axum::http::Method;
use helios_endpoints::console::{ConsolePrincipal, ConsoleRole, SystemRole};

use crate::{is_read_only, under};

/// What a request needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Requirement {
    /// Nothing (sign-in pages, assets).
    Public,
    /// A real session (not an anonymous `none`-mode visitor).
    SignedIn,
    /// Any console principal — a session, or the anonymous visitor of mode
    /// `none` when it has a role — whatever its roles: the page shows only
    /// what the principal may see.
    Console,
    /// At least this system role.
    System(SystemRole),
    /// At least this server role on the endpoint
    /// ([`ConsolePrincipal::role_for`]); no role there at all is a `404`.
    EndpointRole(String, ConsoleRole),
}

/// The rule a route matched, before the request's endpoint scope is known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    /// A final requirement.
    Is(Requirement),
    /// An endpoint data page (`/ui/resources`, …): this server role on the
    /// endpoint the request is scoped to ([`ScopedEndpoint`]). Unscoped
    /// (no endpoint in the address or the referring page), a read needs an
    /// auditor and a write a system-admin.
    Data(ConsoleRole),
    /// Nothing matched: system-admin, so a new route is closed until it is
    /// classified (see the module docs).
    Unclassified,
}

impl Rule {
    /// The requirement when the request acts on `scoped`.
    pub fn resolve(self, scoped: Option<&str>) -> Requirement {
        match self {
            Rule::Is(r) => r,
            Rule::Data(role) => match scoped.filter(|ep| !ep.is_empty()) {
                Some(ep) => Requirement::EndpointRole(ep.to_string(), role),
                None if role == ConsoleRole::Viewer => Requirement::System(SystemRole::Auditor),
                None => Requirement::System(SystemRole::SystemAdmin),
            },
            Rule::Unclassified => Requirement::System(SystemRole::SystemAdmin),
        }
    }
}

/// Reachable without a session in every mode.
pub const PUBLIC_PATHS: &[&str] = &[
    "/ui/login",
    "/ui/callback",
    "/ui/logout",
    "/ui/admin/login",
    "/ui/admin/logout",
    "/ui/assets",
    "/ui/about",
];

/// Pages every console principal may open (`user` included): they show
/// nothing of an endpoint the principal cannot see, or nothing of any
/// endpoint at all. Exact paths.
pub const CONSOLE_PAGES_EXACT: &[&str] = &["/ui", "/ui/"];

/// Like [`CONSOLE_PAGES_EXACT`], for a path and everything below it.
pub const CONSOLE_PAGES: &[&str] = &[
    // The console search: its results are filtered by the principal.
    "/ui/find",
    // The topbar activity chip: filtered by the principal.
    "/ui/activity",
    // The gate's own refusal page.
    "/ui/console/denied",
    // The design-system gallery (no data).
    "/ui/_design",
    // This browser's preferred FHIR version (changes nothing on the server).
    "/ui/version",
    // Renders posted JSON (no data).
    "/ui/json-view",
    // The Terminology section: it checks the terminology role of every
    // request itself (`helios_terminology::access`); a user without one is
    // refused there.
    "/ui/terminology",
    "/ui/hts",
];

/// Server administration an auditor may read (not change): the users page.
pub const AUDITOR_READ_PAGES: &[&str] = &["/ui/settings/users"];

/// Server-wide administration: system-admin, any method.
pub const ADMIN_PAGES: &[&str] = &[
    "/ui/settings",
    "/ui/endpoints",
    "/ui/packages",
    "/ui/tenants",
    "/ui/bulk-import",
    "/ui/bulk-export",
    "/ui/sql/export",
    "/ui/leftover",
];

/// Server-wide pages over every endpoint: an auditor reads them, a
/// system-admin changes them.
pub const AUDITOR_PAGES: &[&str] = &["/ui/sync", "/ui/status", "/ui/tenant", "/ui/admin-log"];

/// Endpoint data pages, reached as `/ui/e/{ep}/data/…` (the dispatcher
/// rewrites them to these paths and scopes them, [`ScopedEndpoint`]).
pub const DATA_PAGES: &[&str] = &[
    "/ui/dashboard",
    "/ui/resources",
    "/ui/editor",
    "/ui/history",
    "/ui/search",
    "/ui/search-parameters",
    "/ui/batch",
    "/ui/validate",
    "/ui/compartments",
    "/ui/capability-statement",
    "/ui/subscriptions",
    "/ui/sql",
    "/ui/cql",
    "/ui/lookup",
    "/ui/validation-scan",
];

/// Writes to data pages that change nothing on the server (previews, runs
/// of a query): viewer on the endpoint.
pub const OPEN_WRITES: &[&str] = &[
    "/ui/capability-statement/json-expand",
    "/ui/sql/view-definitions/lint",
    "/ui/sql/view-definitions/complete",
    "/ui/sql/view-definitions/run",
    "/ui/sql/queries/run",
    "/ui/sql/queries/document",
    "/ui/sql/views/run",
    "/ui/sql/views/document",
    "/ui/lookup/patient-options",
    "/ui/lookup/group-options",
    "/ui/lookup/table-options",
    "/ui/editor/render",
    "/ui/history/diff",
];

/// `/ui/e/{ep}/{section}` pages only a system-admin may use: they create
/// or delete endpoints (deleting shows which other endpoints share the
/// tenant; duplicating creates one).
const ENDPOINT_SYSTEM_SECTIONS: &[&str] = &["delete", "duplicate"];

/// The endpoint a console request acts on when its path does not name it:
/// `/ui/e/{ep}/data/X` is rewritten to `/ui/X` before the gate sees it, and
/// an htmx request to `/ui/X` from an endpoint page is scoped by its
/// `Referer`. The console's endpoint dispatcher inserts this extension so
/// the gate checks the role **on that endpoint** instead of a system role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopedEndpoint(pub String);

/// Marks a request scoped (by its referring page) to an endpoint that does
/// not exist. The gate decides it as it would a hidden endpoint (`404` for
/// a principal that cannot see it), and a principal that passes gets the
/// `404` anyway — the request is never served on another endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingEndpoint(pub String);

/// [`requirement`] for a request acting on `scoped` (see
/// [`ScopedEndpoint`]).
pub fn scoped_requirement(
    method: &Method,
    path: &str,
    scoped: Option<&str>,
) -> Option<Requirement> {
    classify(method, path).map(|rule| rule.resolve(scoped))
}

/// The requirement of `(method, path)` for an unscoped request; `None`
/// outside `/ui`.
pub fn requirement(method: &Method, path: &str) -> Option<Requirement> {
    scoped_requirement(method, path, None)
}

/// The rule `(method, path)` matches; `None` outside `/ui`.
pub fn classify(method: &Method, path: &str) -> Option<Rule> {
    if !under(path, "/ui") {
        return None;
    }
    use Requirement as R;
    let read = is_read_only(method);
    let system = |role| Some(Rule::Is(R::System(role)));
    if PUBLIC_PATHS.iter().any(|p| under(path, p)) {
        return Some(Rule::Is(R::Public));
    }
    if under(path, "/ui/account") {
        return Some(Rule::Is(R::SignedIn));
    }
    if CONSOLE_PAGES_EXACT.contains(&path) || CONSOLE_PAGES.iter().any(|p| under(path, p)) {
        return Some(Rule::Is(R::Console));
    }
    if AUDITOR_READ_PAGES.iter().any(|p| under(path, p)) {
        return system(if read {
            SystemRole::Auditor
        } else {
            SystemRole::SystemAdmin
        });
    }
    if ADMIN_PAGES.iter().any(|p| under(path, p)) {
        return system(SystemRole::SystemAdmin);
    }
    if under(path, "/ui/idp") {
        // The built-in authorization server's console: realms, clients
        // (secrets), users (passwords), keys and sessions are server
        // administration. A user's resource-access editor reads data on
        // the realm's endpoints: an auditor may look, a system-admin change.
        return if is_idp_user_access(path) && read {
            system(SystemRole::Auditor)
        } else {
            system(SystemRole::SystemAdmin)
        };
    }
    if AUDITOR_PAGES.iter().any(|p| under(path, p)) {
        return system(if read {
            SystemRole::Auditor
        } else {
            SystemRole::SystemAdmin
        });
    }
    if let Some(rest) = path.strip_prefix("/ui/e/") {
        let mut parts = rest.split('/');
        // The handlers see the decoded name (axum `Path`): `/ui/e/l%61b`
        // is endpoint `lab` and needs the role on `lab`.
        let endpoint = percent_decode(parts.next().unwrap_or_default());
        if endpoint.is_empty() {
            return Some(Rule::Unclassified);
        }
        let section = parts.next().unwrap_or_default();
        if ENDPOINT_SYSTEM_SECTIONS.contains(&section) || (section == "provisioning" && !read) {
            return system(SystemRole::SystemAdmin);
        }
        let role = if read {
            ConsoleRole::Viewer
        } else if section == "data" {
            // Only reached unrewritten when the endpoint does not exist.
            ConsoleRole::Editor
        } else {
            // Settings, status, verification: the endpoint's own admin.
            ConsoleRole::Admin
        };
        return Some(Rule::Is(R::EndpointRole(endpoint, role)));
    }
    if DATA_PAGES.iter().any(|p| under(path, p)) {
        return Some(Rule::Data(if read || OPEN_WRITES.contains(&path) {
            ConsoleRole::Viewer
        } else {
            ConsoleRole::Editor
        }));
    }
    Some(Rule::Unclassified)
}

/// `%XX`-decodes a path segment (invalid escapes are kept as they are).
fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What an admin API request needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiNeed {
    /// At least this system role.
    System(SystemRole),
    /// At least this server role on the endpoint (no role there: `404`).
    Endpoint(String, ConsoleRole),
}

impl ApiNeed {
    /// Whether `principal` meets it.
    pub fn allows(&self, principal: &ConsolePrincipal) -> bool {
        match self {
            ApiNeed::System(r) => principal.role >= *r,
            ApiNeed::Endpoint(ep, r) => principal.has_on(ep, *r),
        }
    }

    /// The endpoint it names, when `principal` cannot see it — the refusal
    /// is then a `404`, not a `403`.
    pub fn hidden_endpoint<'a>(&'a self, principal: &ConsolePrincipal) -> Option<&'a str> {
        match self {
            ApiNeed::Endpoint(ep, _) if !principal.can_see(ep) => Some(ep),
            _ => None,
        }
    }

    /// A short description for a `403` (`the admin role on endpoint lab`).
    pub fn describe(&self) -> String {
        match self {
            ApiNeed::System(r) => format!("the {} system role", r.as_str()),
            ApiNeed::Endpoint(ep, r) => format!("the {} role on endpoint {ep}", r.as_str()),
        }
    }
}

/// `/admin/endpoints/{name}/…` actions that create endpoints or reach into
/// another tenant's data: system-admin, although they name an endpoint.
const ENDPOINT_API_SYSTEM_ACTIONS: &[&str] = &["$duplicate", "provisioning"];

/// What a console session needs for an admin API request (design §7.2 and
/// §8, two-axis roles):
///
/// * `GET /admin/endpoints` — any console user: the list is filtered to the
///   endpoints the user can see;
/// * `GET /admin/endpoints/{name}[/…]` — viewer on `{name}` (config is
///   shown redacted, no secrets);
/// * writes under `/admin/endpoints/{name}/…` other than delete, `$duplicate`
///   and provisioning — admin **on that endpoint** (a server admin);
/// * a user's resource access in bulk
///   (`/admin/idp/realms/{realm}/users/{user}/links`) — auditor to read,
///   system-admin to change;
/// * everything else — creating, deleting or duplicating endpoints,
///   `$rewrap`, console user and binding changes, console sessions and
///   settings, packages, tenants, sync, the IdP — **system-admin**;
/// * reading console users (local and OIDC) and bindings — auditor.
pub fn admin_api_requirement(method: &Method, path: &str) -> ApiNeed {
    let read = is_read_only(method);
    if is_idp_user_links(path) {
        return ApiNeed::System(if read {
            SystemRole::Auditor
        } else {
            SystemRole::SystemAdmin
        });
    }
    if path == "/admin/endpoints" && read {
        return ApiNeed::System(SystemRole::User);
    }
    // The administration trail: auditors read it, nobody writes it.
    if path == "/admin/audit" && read {
        return ApiNeed::System(SystemRole::Auditor);
    }
    // Console users, OIDC users and their assignments: auditors read them,
    // a system-admin changes them.
    if read && is_console_directory_read(path) {
        return ApiNeed::System(SystemRole::Auditor);
    }
    let named = path
        .strip_prefix("/admin/endpoints/")
        .map(|rest| {
            let mut parts = rest.split('/');
            (
                parts.next().unwrap_or_default().to_string(),
                parts.next().unwrap_or_default().to_string(),
            )
        })
        .filter(|(n, _)| !n.is_empty() && !n.starts_with('$'));
    let Some((endpoint, action)) = named else {
        return ApiNeed::System(SystemRole::SystemAdmin);
    };
    if read {
        return ApiNeed::Endpoint(endpoint, ConsoleRole::Viewer);
    }
    if *method == Method::DELETE && action.is_empty()
        || ENDPOINT_API_SYSTEM_ACTIONS.contains(&action.as_str())
    {
        return ApiNeed::System(SystemRole::SystemAdmin);
    }
    ApiNeed::Endpoint(endpoint, ConsoleRole::Admin)
}

/// The console user directory as an auditor may read it: users (local and
/// OIDC) and role bindings — not sessions or settings.
fn is_console_directory_read(path: &str) -> bool {
    path == "/admin/console/bindings"
        || ["/admin/console/users", "/admin/console/oidc-users"]
            .iter()
            .any(|p| path == *p || path.strip_prefix(p).is_some_and(|r| r.starts_with('/')))
}

/// `/ui/idp/{realm}/users/{user}/access[/…]` (the resource-access editor).
fn is_idp_user_access(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/ui/idp/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    matches!(parts.as_slice(), [realm, "users", user, "access", ..] if !realm.is_empty() && !user.is_empty() && *realm != "new")
}

/// `/admin/idp/realms/{realm}/users/{user}/links` (exactly).
fn is_idp_user_links(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/admin/idp/realms/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    matches!(parts.as_slice(), [realm, "users", user, "links"] if !realm.is_empty() && !user.is_empty())
}

/// Whether `principal` may make this admin API request.
pub fn admin_api_allows(principal: &ConsolePrincipal, method: &Method, path: &str) -> bool {
    admin_api_requirement(method, path).allows(principal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ConsoleRole::*;
    use helios_endpoints::console::ConsoleVia;

    fn req(m: Method, p: &str) -> Option<Requirement> {
        requirement(&m, p)
    }

    fn sys(r: SystemRole) -> Option<Requirement> {
        Some(Requirement::System(r))
    }

    fn ep(name: &str, r: ConsoleRole) -> Option<Requirement> {
        Some(Requirement::EndpointRole(name.into(), r))
    }

    #[test]
    fn classification() {
        assert_eq!(req(Method::GET, "/Patient"), None);
        assert_eq!(req(Method::GET, "/uix"), None);
        for p in [
            "/ui/login",
            "/ui/login/local",
            "/ui/callback",
            "/ui/assets/app.css",
            "/ui/about",
        ] {
            assert_eq!(req(Method::GET, p), Some(Requirement::Public), "{p}");
        }
        assert_eq!(req(Method::POST, "/ui/logout"), Some(Requirement::Public));
        assert_eq!(req(Method::GET, "/ui/account"), Some(Requirement::SignedIn));
        assert_eq!(
            req(Method::POST, "/ui/account/password"),
            Some(Requirement::SignedIn)
        );
        // The users page: an auditor reads it, a system-admin changes it.
        assert_eq!(
            req(Method::GET, "/ui/settings/users"),
            sys(SystemRole::Auditor)
        );
        for p in [
            "/ui/settings/users",
            "/ui/settings/oidc-users",
            "/ui/settings/bindings",
        ] {
            assert_eq!(req(Method::POST, p), sys(SystemRole::SystemAdmin), "{p}");
        }
        for p in [
            "/ui/settings/auth",
            "/ui/endpoints/new",
            "/ui/packages",
            "/ui/tenants/rows",
            "/ui/bulk-export",
            "/ui/sql/export/new",
        ] {
            assert_eq!(req(Method::GET, p), sys(SystemRole::SystemAdmin), "{p}");
        }
        assert_eq!(
            req(Method::POST, "/ui/leftover/t1/purge"),
            sys(SystemRole::SystemAdmin)
        );
        for p in [
            "/ui",
            "/ui/",
            "/ui/find",
            "/ui/activity",
            "/ui/terminology/x",
        ] {
            assert_eq!(req(Method::GET, p), Some(Requirement::Console), "{p}");
        }
        assert_eq!(req(Method::POST, "/ui/version"), Some(Requirement::Console));
        // Data pages, unscoped: an auditor reads, a system-admin writes.
        assert_eq!(req(Method::GET, "/ui/resources"), sys(SystemRole::Auditor));
        assert_eq!(
            req(Method::POST, "/ui/editor/render"),
            sys(SystemRole::Auditor)
        );
        assert_eq!(
            req(Method::POST, "/ui/sql/view-definitions"),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(req(Method::GET, "/ui/sync"), sys(SystemRole::Auditor));
        assert_eq!(
            req(Method::POST, "/ui/sync/jobs"),
            sys(SystemRole::SystemAdmin)
        );
        // Unclassified: closed.
        assert_eq!(
            req(Method::GET, "/ui/anything"),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(
            classify(&Method::GET, "/ui/anything"),
            Some(Rule::Unclassified)
        );
        assert_eq!(
            req(Method::DELETE, "/ui/anything"),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(
            req(Method::GET, "/ui/e/lab/data/Patient"),
            ep("lab", Viewer)
        );
        assert_eq!(
            req(Method::POST, "/ui/e/lab/data/Patient"),
            ep("lab", Editor)
        );
        assert_eq!(req(Method::PUT, "/ui/e/lab/security"), ep("lab", Admin));
        assert_eq!(req(Method::POST, "/ui/e/lab/status"), ep("lab", Admin));
        assert_eq!(
            req(Method::POST, "/ui/e/lab/config/preview"),
            ep("lab", Admin)
        );
        assert_eq!(
            req(Method::GET, "/ui/e/lab/provisioning"),
            ep("lab", Viewer)
        );
        for (m, p) in [
            (Method::GET, "/ui/e/lab/delete"),
            (Method::POST, "/ui/e/lab/delete"),
            (Method::GET, "/ui/e/lab/duplicate"),
            (Method::POST, "/ui/e/lab/duplicate"),
            (Method::POST, "/ui/e/lab/provisioning/retry"),
        ] {
            assert_eq!(req(m.clone(), p), sys(SystemRole::SystemAdmin), "{m} {p}");
        }
        assert_eq!(classify(&Method::GET, "/ui/e/"), Some(Rule::Unclassified));
        // A percent-encoded name is the endpoint the handler will act on.
        assert_eq!(req(Method::POST, "/ui/e/l%61b/security"), ep("lab", Admin));
        assert_eq!(req(Method::GET, "/ui/e/l%6/x"), ep("l%6", Viewer));
    }

    /// A data page reached as `/ui/e/{ep}/data/X` is checked against the
    /// role on `ep` (the dispatcher rewrote the path to `/ui/X`).
    #[test]
    fn scoped_requests_use_the_endpoint_role() {
        let sreq = |m: Method, p: &str, ep: Option<&str>| scoped_requirement(&m, p, ep);
        assert_eq!(
            sreq(Method::POST, "/ui/sql/view-definitions", Some("lab")),
            ep("lab", Editor)
        );
        assert_eq!(
            sreq(Method::GET, "/ui/resources", Some("lab")),
            ep("lab", Viewer)
        );
        assert_eq!(
            sreq(Method::POST, "/ui/sql/view-definitions", None),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(
            sreq(Method::POST, "/ui/sql/view-definitions", Some("")),
            sys(SystemRole::SystemAdmin)
        );
        // Server administration stays a system role.
        assert_eq!(
            sreq(Method::GET, "/ui/bulk-export", Some("lab")),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(
            sreq(Method::POST, "/ui/sync/jobs", Some("lab")),
            sys(SystemRole::SystemAdmin)
        );
        assert_eq!(
            sreq(Method::GET, "/ui/login", Some("lab")),
            Some(Requirement::Public)
        );
        assert_eq!(
            sreq(Method::GET, "/ui/find", Some("lab")),
            Some(Requirement::Console)
        );
    }

    /// The built-in authorization server's console is server administration
    /// (it resets client secrets and sets user passwords); only a user's
    /// resource-access editor is open to auditors, read-only.
    #[test]
    fn idp_console_needs_a_system_admin() {
        for (m, p) in [
            (Method::GET, "/ui/idp"),
            (Method::GET, "/ui/idp/demo"),
            (Method::GET, "/ui/idp/demo/users/u1"),
            (Method::GET, "/ui/idp/demo/clients/app"),
            (Method::GET, "/ui/idp/demo/test/report.json"),
            (Method::POST, "/ui/idp/new"),
            (Method::POST, "/ui/idp/demo/clients/app/reset-secret"),
            (Method::POST, "/ui/idp/demo/users/u1/password"),
            (Method::POST, "/ui/idp/demo/keys/rotate"),
            (Method::POST, "/ui/idp/demo/settings/unbind"),
            (Method::GET, "/ui/idp/new/users/x/access"),
            (Method::POST, "/ui/idp/demo/users/u1/access/preview"),
            (Method::POST, "/ui/idp/demo/users/u1/access/apply"),
            (Method::POST, "/ui/idp/demo/users/u1/access/patch"),
        ] {
            assert_eq!(req(m.clone(), p), sys(SystemRole::SystemAdmin), "{m} {p}");
        }
        for p in [
            "/ui/idp/demo/users/u1/access",
            "/ui/idp/demo/users/u1/access/export",
            "/ui/idp/demo/users/u1/access/search",
        ] {
            assert_eq!(req(Method::GET, p), sys(SystemRole::Auditor), "{p}");
        }
    }

    fn principal(role: SystemRole) -> ConsolePrincipal {
        ConsolePrincipal {
            subject: "local:v".into(),
            display_name: "v".into(),
            role,
            endpoint_roles: Default::default(),
            via: ConsoleVia::Local,
        }
    }

    #[test]
    fn admin_api_policy() {
        let mut p = principal(SystemRole::User);
        // Anyone lists (filtered); nobody reads an endpoint they cannot see.
        assert!(admin_api_allows(&p, &Method::GET, "/admin/endpoints"));
        let need = admin_api_requirement(&Method::GET, "/admin/endpoints/lab/history");
        assert!(!need.allows(&p));
        assert_eq!(need.hidden_endpoint(&p), Some("lab"));
        assert!(!admin_api_allows(&p, &Method::POST, "/admin/endpoints"));
        p.role = SystemRole::Auditor;
        assert!(admin_api_allows(
            &p,
            &Method::GET,
            "/admin/endpoints/lab/history"
        ));
        assert!(!admin_api_allows(&p, &Method::PUT, "/admin/endpoints/lab"));
        assert_eq!(
            admin_api_requirement(&Method::PUT, "/admin/endpoints/lab").hidden_endpoint(&p),
            None
        );
        // An auditor reads the user directory, changes nothing in it.
        assert!(admin_api_allows(&p, &Method::GET, "/admin/console/users"));
        assert!(admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/oidc-users"
        ));
        assert!(admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/oidc-users/x"
        ));
        assert!(admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/bindings"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::POST,
            "/admin/console/oidc-users"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::PUT,
            "/admin/console/oidc-users/x"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::DELETE,
            "/admin/console/oidc-users/x"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::PUT,
            "/admin/console/bindings/s/lab"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/sessions"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/settings"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::GET,
            "/admin/console/users-x"
        ));
        assert!(!admin_api_allows(&p, &Method::GET, "/admin/packages"));
        p.endpoint_roles.insert("lab".into(), Admin);
        assert!(admin_api_allows(&p, &Method::PUT, "/admin/endpoints/lab"));
        assert!(admin_api_allows(
            &p,
            &Method::POST,
            "/admin/endpoints/lab/$disable"
        ));
        assert!(admin_api_allows(
            &p,
            &Method::POST,
            "/admin/endpoints/lab/packages"
        ));
        // A server admin neither deletes nor duplicates its endpoint.
        assert!(!admin_api_allows(
            &p,
            &Method::DELETE,
            "/admin/endpoints/lab"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::POST,
            "/admin/endpoints/lab/$duplicate"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::POST,
            "/admin/endpoints/lab/provisioning/$purge-and-retry"
        ));
        assert!(admin_api_allows(
            &p,
            &Method::DELETE,
            "/admin/endpoints/lab/packages/x/1"
        ));
        assert!(!admin_api_allows(&p, &Method::POST, "/admin/endpoints"));
        assert!(!admin_api_allows(
            &p,
            &Method::POST,
            "/admin/secrets/$rewrap"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::GET,
            "/admin/endpoints/$leftover-data"
        ));
        assert!(!admin_api_allows(
            &p,
            &Method::PUT,
            "/admin/endpoints/other"
        ));
        p.role = SystemRole::SystemAdmin;
        assert!(admin_api_allows(
            &p,
            &Method::DELETE,
            "/admin/endpoints/lab"
        ));
        assert!(admin_api_allows(&p, &Method::GET, "/admin/console/users"));
        assert!(admin_api_allows(
            &p,
            &Method::POST,
            "/admin/endpoints/x/$duplicate"
        ));
    }

    #[test]
    fn idp_user_links_follow_the_console_roles() {
        let links = "/admin/idp/realms/demo/users/u_1/links";
        let mut p = principal(SystemRole::User);
        assert!(!admin_api_allows(&p, &Method::GET, links));
        p.role = SystemRole::Auditor;
        assert!(admin_api_allows(&p, &Method::GET, links));
        assert!(!admin_api_allows(&p, &Method::PUT, links));
        assert!(!admin_api_allows(&p, &Method::PATCH, links));
        // The rest of the IdP API stays system-admin only.
        for path in [
            "/admin/idp/realms/demo/users/u_1",
            "/admin/idp/realms/demo/users/u_1/links/x",
            "/admin/idp/realms/demo/users//links",
        ] {
            assert!(!admin_api_allows(&p, &Method::GET, path), "{path}");
        }
        p.role = SystemRole::SystemAdmin;
        assert!(admin_api_allows(&p, &Method::PUT, links));
        assert!(admin_api_allows(&p, &Method::POST, "/admin/idp/realms"));
    }
}
