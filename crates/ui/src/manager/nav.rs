//! The console's navigation registry (now `helios_ui_chrome::nav`, shared
//! with the embedded terminology console and line IdP; re-exported here).
//!
//! The sidebar is built from [`NavItem`]s grouped by [`NavSection`]. The
//! manager registers its own items; other packages add theirs with
//! [`register`] (P3: Settings → Authentication / Users; P6: Sync jobs) from
//! the code that mounts their routes, so the layout never needs editing to
//! gain an entry.
//!
//! ```no_run
//! use helios_ui::manager::nav::{register, NavItem, NavRole, NavSection};
//! register(
//!     NavItem::new(NavSection::Settings, "settings-users", "nav-settings-users", "/ui/settings/users")
//!         .icon("users")
//!         .min_role(NavRole::Admin)
//!         .order(20),
//! );
//! ```

use axum::http::Method;
use helios_admin_auth::console::access::{Requirement, scoped_requirement};
use helios_endpoints::{ConsoleRole, SystemRole};

pub use helios_ui_chrome::nav::{
    NavBlock, NavGroup, NavItem, NavLink, NavRole, NavScope, NavSection, nav_key, register, tabs,
};

/// The registry's role for a console role.
pub fn nav_role(role: ConsoleRole) -> NavRole {
    match role {
        ConsoleRole::Viewer => NavRole::Viewer,
        ConsoleRole::Editor => NavRole::Editor,
        ConsoleRole::Admin => NavRole::Admin,
    }
}

const fn item(
    section: NavSection,
    id: &'static str,
    label_key: &'static str,
    href: &'static str,
    icon: &'static str,
    order: u16,
) -> NavItem {
    NavItem::new(section, id, label_key, href)
        .icon(icon)
        .order(order)
}

/// The manager's own entries.
fn builtin() -> Vec<NavItem> {
    use NavSection::*;
    let mut v = vec![
        item(Manager, "overview", "mgr-nav-overview", "/ui", "grid", 0),
        item(
            EndpointData,
            "ep-home",
            "mgr-nav-endpoint-home",
            "/ui/e/{ep}",
            "home",
            0,
        ),
        item(
            EndpointData,
            "resources",
            "nav-resources",
            "/ui/e/{ep}/data/resources",
            "layers",
            10,
        ),
        item(
            EndpointData,
            "batch",
            "nav-batch-transaction",
            "/ui/e/{ep}/data/batch",
            "send",
            20,
        ),
        item(
            EndpointData,
            "validate",
            "nav-validate",
            "/ui/e/{ep}/data/validate",
            "check-circle",
            30,
        ),
        item(
            EndpointData,
            "validation-scan",
            "nav-validation-scan",
            "/ui/e/{ep}/data/validation-scan",
            "activity",
            31,
        ),
        item(
            EndpointData,
            "bulk-import",
            "nav-import",
            "/ui/e/{ep}/data/bulk-import",
            "import",
            40,
        ),
        item(
            EndpointData,
            "bulk-export",
            "nav-export",
            "/ui/e/{ep}/data/bulk-export",
            "export",
            50,
        ),
        item(
            EndpointData,
            "sql-view-definitions",
            "nav-sql-view-definitions",
            "/ui/e/{ep}/data/sql/view-definitions",
            "grid",
            60,
        ),
        item(
            EndpointData,
            "sql-queries",
            "nav-sql-queries",
            "/ui/e/{ep}/data/sql/queries",
            "code",
            61,
        ),
        item(
            EndpointData,
            "sql-views",
            "nav-sql-views",
            "/ui/e/{ep}/data/sql/views",
            "layers-platforms",
            62,
        ),
        item(
            EndpointData,
            "sql-export",
            "nav-sql-export",
            "/ui/e/{ep}/data/sql/export",
            "export",
            63,
        ),
        item(
            EndpointData,
            "cql",
            "nav-cql",
            "/ui/e/{ep}/data/cql",
            "hierarchy",
            65,
        ),
        item(
            EndpointData,
            "capability-statement",
            "nav-capability-conformance",
            "/ui/e/{ep}/data/capability-statement",
            "shield",
            70,
        ),
        item(
            EndpointData,
            "search-parameters",
            "nav-search-parameters",
            "/ui/e/{ep}/data/search-parameters",
            "search",
            71,
        ),
        item(
            EndpointData,
            "compartments",
            "nav-compartments",
            "/ui/e/{ep}/data/compartments",
            "compartments",
            72,
        ),
        item(
            EndpointData,
            "subscriptions",
            "nav-subscriptions",
            "/ui/e/{ep}/data/subscriptions",
            "sync",
            73,
        ),
        item(
            EndpointConfigure,
            "ep-config",
            "mgr-nav-config",
            "/ui/e/{ep}/config",
            "sliders",
            0,
        ),
        item(
            EndpointConfigure,
            "ep-security",
            "mgr-nav-security",
            "/ui/e/{ep}/security",
            "shield",
            10,
        ),
        item(
            EndpointConfigure,
            "ep-validation",
            "mgr-nav-validation",
            "/ui/e/{ep}/validation",
            "check-circle",
            20,
        ),
        item(
            EndpointConfigure,
            "ep-terminology",
            "mgr-nav-terminology",
            "/ui/e/{ep}/terminology",
            "book",
            30,
        ),
        item(
            EndpointOperate,
            "ep-sync",
            "mgr-nav-sync",
            "/ui/e/{ep}/sync",
            "sync",
            0,
        ),
        item(
            EndpointOperate,
            "ep-audit",
            "mgr-nav-audit",
            "/ui/e/{ep}/audit",
            "history",
            10,
        ),
        item(
            EndpointOperate,
            "ep-history",
            "mgr-nav-history",
            "/ui/e/{ep}/history",
            "pencil",
            20,
        ),
        item(
            Settings,
            "settings-auth",
            "mgr-nav-settings-auth",
            "/ui/settings/auth",
            "shield",
            10,
        ),
        item(
            Settings,
            "settings-users",
            "mgr-nav-settings-users",
            "/ui/settings/users",
            "users",
            20,
        ),
        item(
            Settings,
            "admin-log",
            "mgr-nav-admin-log",
            "/ui/admin-log",
            "activity",
            30,
        ),
        item(
            Settings,
            "account",
            "mgr-nav-account",
            "/ui/account",
            "key",
            80,
        ),
        item(
            Settings,
            "tenants",
            "nav-tenants",
            "/ui/tenants",
            "building",
            50,
        ),
        item(Settings, "about", "mgr-nav-about", "/ui/about", "info", 90),
    ];
    for i in v.iter_mut() {
        if matches!(i.id, "tenants" | "settings-auth" | "settings-users") {
            i.min_role = NavRole::Admin;
        }
        // The console redesign's sidebar (§5.1): sibling pages share one
        // entry and become route tabs; account and About live in the
        // account menu.
        i.group = match i.id {
            "overview" => Some(("overview", "mgr-nav-home", "grid")),
            "ep-home" => Some(("ep-home", "mgr-nav-ep-home", "home")),
            "batch" | "validate" | "bulk-import" | "bulk-export" => {
                Some(("data-tools", "mgr-nav-group-data-tools", "tool"))
            }
            "sql-view-definitions" | "sql-queries" | "sql-views" | "sql-export" => {
                Some(("sql", "mgr-nav-group-sql", "database"))
            }
            "capability-statement" | "search-parameters" | "compartments" => {
                Some(("conformance", "mgr-nav-group-conformance", "badge"))
            }
            "ep-sync" | "ep-audit" | "ep-history" => {
                Some(("activity", "mgr-nav-group-activity", "activity"))
            }
            "ep-config" | "ep-security" | "ep-validation" | "ep-terminology" => {
                Some(("ep-settings", "mgr-nav-group-settings", "sliders"))
            }
            "settings-auth" | "settings-users" | "tenants" | "admin-log" => {
                Some(("console-settings", "mgr-nav-group-console", "users"))
            }
            _ => None,
        };
        if i.id == "subscriptions" {
            i.icon = "bell";
        }
        if matches!(i.id, "account" | "about") {
            i.sidebar = false;
        }
        // Every page script is lifecycle-clean (HM.page, data-swap-safe;
        // ds_lint.py tpl-script-swap is zero): every page swaps in place.
    }
    v
}

/// Every entry the sidebar can show (the manager's own merged with the
/// registered ones, a registered id replacing a built-in one), unfiltered:
/// the global search builds its page index from it.
pub(crate) fn all_items() -> Vec<NavItem> {
    let mut items = builtin();
    for extra in helios_ui_chrome::nav::registered() {
        items.retain(|i| i.id != extra.id);
        items.push(extra);
    }
    items.sort_by_key(|i| (i.section, i.order));
    items
}

/// The roles that decide what the sidebar of one request shows. `None`
/// is no role at all (a `user` without a binding): the entries that need
/// one are hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavRoles {
    /// System role (server administration, user management).
    pub system: SystemRole,
    /// The server role the system role implies on every endpoint
    /// (auditor: viewer, system-admin: admin, user: none).
    pub global: Option<ConsoleRole>,
    /// Effective role on the sidebar's endpoint (per-endpoint sections).
    pub endpoint: Option<ConsoleRole>,
    /// Terminology role: the higher of the implied one and the
    /// `terminology` binding.
    pub terminology: Option<ConsoleRole>,
}

impl NavRoles {
    /// The roles a system role gives without any binding.
    pub fn of_system(system: SystemRole) -> Self {
        let implied = system.implied_server_role();
        Self {
            system,
            global: implied,
            endpoint: implied,
            terminology: implied,
        }
    }

    /// The highest role anywhere (the sidebar's cache key).
    pub fn key_role(&self) -> NavRole {
        nav_role(
            [self.global, self.endpoint, self.terminology]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(ConsoleRole::Viewer),
        )
    }

    /// The part of the sidebar's cache key the roles decide.
    pub fn key(&self) -> String {
        let r = |r: Option<ConsoleRole>| r.map_or("-", |r| r.as_str());
        format!(
            "{}.{}.{}",
            self.system.as_str(),
            r(self.endpoint),
            r(self.terminology)
        )
    }

    /// Whether the entry is shown: the console gate's own rule for its
    /// address (so the sidebar never offers a page the gate refuses), and
    /// the entry's minimum role.
    fn allows(&self, item: &NavItem, endpoint: Option<&str>) -> bool {
        if item.scope == NavScope::Terminology {
            return self
                .terminology
                .is_some_and(|t| nav_role(t) >= item.min_role);
        }
        let href = match endpoint {
            Some(ep) => item.href.replace("{ep}", ep),
            None => item.href.to_string(),
        };
        // `/ui/e/{ep}/data/X` is the data page `/ui/X` on that endpoint
        // (what the dispatcher makes of it before the gate sees it).
        let (path, scoped) = match crate::manager::scope::split_endpoint_path(&href) {
            Some((ep, rest)) => match rest.strip_prefix("/data") {
                Some("") | Some("/") => ("/ui/dashboard".to_string(), Some(ep.to_string())),
                Some(data) if data.starts_with('/') => (format!("/ui{data}"), Some(ep.to_string())),
                _ => (href.clone(), Some(ep.to_string())),
            },
            None => (href.clone(), None),
        };
        let role = match (item.scope, item.section.per_endpoint()) {
            (NavScope::Console, true) => self.endpoint,
            _ => self.global,
        };
        let min_ok = |r: Option<ConsoleRole>| r.is_some_and(|r| nav_role(r) >= item.min_role);
        match scoped_requirement(&Method::GET, &path, scoped.as_deref()) {
            Some(Requirement::Public | Requirement::SignedIn | Requirement::Console) => {
                item.min_role == NavRole::Viewer || min_ok(role)
            }
            Some(Requirement::System(need)) => self.system >= need && min_ok(self.global),
            Some(Requirement::EndpointRole(_, need)) => {
                self.endpoint.is_some_and(|e| e >= need) && min_ok(self.endpoint)
            }
            // Outside `/ui`: the entry's own minimum.
            None => min_ok(role),
        }
    }
}

/// The sidebar for a request: per-endpoint sections only with an endpoint,
/// entries the requester may not open hidden, registered entries merged in.
pub fn build(endpoint: Option<&str>, roles: NavRoles) -> Vec<NavGroup> {
    helios_ui_chrome::nav::build(builtin(), endpoint, |i| roles.allows(i, endpoint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_sections_need_an_endpoint() {
        let without = build(None, NavRoles::of_system(SystemRole::SystemAdmin));
        assert!(without.iter().all(|g| !g.section.per_endpoint()));
        let with = build(Some("twcore"), NavRoles::of_system(SystemRole::SystemAdmin));
        let data = with
            .iter()
            .find(|g| g.section == NavSection::EndpointData)
            .unwrap();
        assert_eq!(data.links[0].href, "/ui/e/twcore");
        assert!(
            data.links
                .iter()
                .any(|l| l.href == "/ui/e/twcore/data/resources")
        );
        // Sections are in declaration order.
        let order: Vec<_> = with.iter().map(|g| g.section).collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted);
    }

    #[test]
    fn roles_hide_entries_and_registration_merges() {
        let viewer = build(None, NavRoles::of_system(SystemRole::Auditor));
        assert!(
            viewer
                .iter()
                .flat_map(|g| &g.links)
                .all(|l| l.id != "tenants")
        );
        register(
            NavItem::new(
                NavSection::Settings,
                "test-settings-extra",
                "mgr-nav-about",
                "/ui/settings/extra",
            )
            .icon("users")
            .min_role(NavRole::Admin)
            .order(1),
        );
        // A user without a binding: no endpoint sections, no settings.
        let user = build(Some("twcore"), NavRoles::of_system(SystemRole::User));
        assert!(
            user.iter().all(|g| !g.section.per_endpoint()),
            "{:?}",
            user.iter().map(|g| g.section).collect::<Vec<_>>()
        );
        assert!(user.iter().all(|g| g.section != NavSection::Settings));
        // A server admin of twcore: its settings, not server settings or
        // the server-wide import/export pages.
        let server_admin = NavRoles {
            endpoint: Some(ConsoleRole::Admin),
            ..NavRoles::of_system(SystemRole::User)
        };
        let links: Vec<String> = build(Some("twcore"), server_admin)
            .iter()
            .flat_map(|g| g.links.iter().map(|l| l.href.clone()))
            .collect();
        assert!(
            links.contains(&"/ui/e/twcore/config".to_string()),
            "{links:?}"
        );
        assert!(links.contains(&"/ui/e/twcore/data/resources".to_string()));
        assert!(
            !links
                .iter()
                .any(|l| l.contains("bulk-import") || l.starts_with("/ui/settings"))
        );
        let admin = build(None, NavRoles::of_system(SystemRole::SystemAdmin));
        let settings = admin
            .iter()
            .find(|g| g.section == NavSection::Settings)
            .unwrap();
        assert_eq!(settings.links[0].id, "test-settings-extra");
        assert!(
            build(None, NavRoles::of_system(SystemRole::Auditor))
                .iter()
                .flat_map(|g| &g.links)
                .all(|l| l.id != "test-settings-extra")
        );
    }
}
