//! Web console authentication contracts (package P3 implements them).
//!
//! The console (`/ui`, and through its session cookie the browser's own
//! calls to the FHIR and admin APIs) has three modes ([`ConsoleAuthMode`]):
//!
//! * `none` — no sign-in; visitors get `anonymous_role` (default auditor).
//!   Administrative pages still need the break-glass administrator
//!   (`HFS_ADMIN_PASSWORD`) — fail closed as today.
//! * `oidc` — Authorization Code + PKCE against any OpenID Connect IdP
//!   (upstream #1449 flow), roles from a token claim ([`RoleMapping`]).
//! * `local` — built-in accounts ([`ConsoleUser`], argon2id hashes) with a
//!   sign-in form; **every** console page requires a session.
//!
//! In `oidc` and `local` the whole console requires sign-in on entry. The
//! break-glass administrator (`HFS_ADMIN_PASSWORD`) can always sign in on
//! `/ui/login?local=1` unless `break_glass` is turned off, so a broken IdP
//! configuration never locks the operator out.
//!
//! # Roles: two axes (phase 1 of the user and permission design)
//!
//! * [`SystemRole`] — what a user may do with the platform as a whole:
//!   `system-admin` (users, endpoints, console settings; full access to
//!   every endpoint), `auditor` (read-only on every endpoint) or `user`
//!   (nothing by default).
//! * [`ConsoleRole`] — the **server role** a user holds on one endpoint
//!   (`viewer < editor < admin`), from a per-endpoint binding
//!   (`hfs_console_role_bindings`).
//!
//! The effective role on an endpoint ([`ConsolePrincipal::role_for`]) is
//! `admin` for a system-admin; otherwise the higher of the binding and (for
//! an auditor) `viewer`; otherwise **none** — the endpoint does not exist
//! for that user (every surface answers `404`).
//!
//! Settings live in `hfs_console_settings` (fork migration
//! `hm-0009-console-auth`), editable by admins in the console; environment
//! variables `HFS_CONSOLE_AUTH_*` bootstrap them and, when set, **pin** the
//! corresponding fields (shown read-only, so a recovery is always possible
//! from the environment).

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::ConsoleAccess;
use crate::secret::SealedSecret;

/// Console sign-in mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleAuthMode {
    /// No sign-in (today's behaviour).
    #[default]
    None,
    /// OpenID Connect.
    Oidc,
    /// Built-in accounts.
    Local,
}

/// Server role on one endpoint, ordered by power (`Viewer < Editor < Admin`).
///
/// Held per endpoint through a role binding; a [`SystemRole`] adds an
/// implicit one (system-admin: admin everywhere; auditor: viewer
/// everywhere). There is deliberately no "none" variant: no role on an
/// endpoint is `None` from [`ConsolePrincipal::role_for`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConsoleRole {
    /// Browse the endpoint's data, config (secrets never shown), jobs, audit.
    Viewer,
    /// Viewer + write FHIR data through the console (editor, batch, imports).
    Editor,
    /// Editor + the endpoint's own settings and operations (security,
    /// validation, terminology, sync, purge, reindex). Never server-wide
    /// administration: that needs [`SystemRole::SystemAdmin`].
    Admin,
}

impl ConsoleRole {
    /// Column / claim value.
    pub fn as_str(self) -> &'static str {
        match self {
            ConsoleRole::Viewer => "viewer",
            ConsoleRole::Editor => "editor",
            ConsoleRole::Admin => "admin",
        }
    }

    /// Parses a column value.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "viewer" => Some(ConsoleRole::Viewer),
            "editor" => Some(ConsoleRole::Editor),
            "admin" => Some(ConsoleRole::Admin),
            _ => None,
        }
    }

    /// The SMART scopes the FHIR auth layer grants a console session of this
    /// role on an endpoint with the given [`ConsoleAccess`] (`None` = the
    /// session is no credential there). The console principal's issuer is
    /// [`CONSOLE_ISSUER`].
    pub fn data_scopes(self, access: ConsoleAccess) -> Option<&'static str> {
        match (access, self) {
            (ConsoleAccess::Off, _) => None,
            (ConsoleAccess::ReadOnly, _) | (ConsoleAccess::RoleBased, ConsoleRole::Viewer) => {
                Some("system/*.rs")
            }
            (ConsoleAccess::RoleBased, ConsoleRole::Editor) => Some("system/*.cruds"),
            (ConsoleAccess::RoleBased, ConsoleRole::Admin) => {
                Some("system/*.cruds system/purge system/reindex system/bulk-submit")
            }
        }
    }
}

/// System role: what a console user may do with the platform as a whole
/// (ordered `User < Auditor < SystemAdmin`).
///
/// Stored as `user`, `auditor`, `system-admin`. The pre-phase-1 global
/// roles are still **read** (sessions, settings JSON and claim mappings
/// written by older versions) and mapped so that nothing escalates — see
/// [`SystemRole::parse_legacy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SystemRole {
    /// No platform role: only the endpoints the user is bound to.
    User,
    /// Read-only on every endpoint (the former global "viewer").
    Auditor,
    /// Manages users, endpoints and console settings; admin everywhere.
    SystemAdmin,
}

impl SystemRole {
    /// Every system role, weakest first.
    pub const ALL: [SystemRole; 3] = [
        SystemRole::User,
        SystemRole::Auditor,
        SystemRole::SystemAdmin,
    ];

    /// Column / JSON value.
    pub fn as_str(self) -> &'static str {
        match self {
            SystemRole::User => "user",
            SystemRole::Auditor => "auditor",
            SystemRole::SystemAdmin => "system-admin",
        }
    }

    /// Parses a current value (`user`, `auditor`, `system-admin`) only.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "user" => Some(SystemRole::User),
            "auditor" => Some(SystemRole::Auditor),
            "system-admin" => Some(SystemRole::SystemAdmin),
            _ => None,
        }
    }

    /// Parses a current value, or a pre-phase-1 global role mapped without
    /// escalation (fork migration `hm-0070-console-system-roles` applies the
    /// same mapping to stored accounts):
    ///
    /// | legacy global role | system role |
    /// |---|---|
    /// | `admin` | `system-admin` |
    /// | `viewer` | `auditor` |
    /// | `editor` | `auditor` — read-only everywhere: the former "edit every endpoint" is **not** carried over; grant edit per endpoint with a binding |
    ///
    /// Anything else is `None` (unknown roles deny).
    pub fn parse_legacy(s: &str) -> Option<Self> {
        Self::parse(s).or(match s {
            "admin" => Some(SystemRole::SystemAdmin),
            "viewer" | "editor" => Some(SystemRole::Auditor),
            _ => None,
        })
    }

    /// The server role this system role implies on **every** endpoint
    /// (`None` for `user`).
    pub fn implied_server_role(self) -> Option<ConsoleRole> {
        match self {
            SystemRole::User => None,
            SystemRole::Auditor => Some(ConsoleRole::Viewer),
            SystemRole::SystemAdmin => Some(ConsoleRole::Admin),
        }
    }
}

impl<'de> Deserialize<'de> for SystemRole {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        SystemRole::parse_legacy(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "unknown system role {raw:?} (expected user, auditor or system-admin)"
            ))
        })
    }
}

impl std::fmt::Display for SystemRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Issuer stamped on principals derived from a console session.
pub const CONSOLE_ISSUER: &str = "urn:helios:console";

/// Maps IdP claim values to a [`SystemRole`]; the highest matching role
/// wins. The JSON keys predate the two-axis model and are kept so stored
/// settings and `HFS_CONSOLE_OIDC_*_VALUES` keep working:
///
/// * `admin` → `system-admin`;
/// * `viewer` → `auditor`;
/// * `editor` → `auditor` (deprecated: there is no global editor any more;
///   edit rights are granted per endpoint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RoleMapping {
    /// Claim values granting system-admin (e.g. `hfs-admin`).
    pub admin: Vec<String>,
    /// Claim values granting auditor (deprecated alias of `viewer`).
    pub editor: Vec<String>,
    /// Claim values granting auditor.
    pub viewer: Vec<String>,
}

impl RoleMapping {
    /// The highest system role any of `values` maps to, else `default`
    /// clamped below system-admin (`None` = the user is refused).
    pub fn resolve(&self, values: &[String], default: Option<SystemRole>) -> Option<SystemRole> {
        let has = |list: &Vec<String>| values.iter().any(|v| list.contains(v));
        if has(&self.admin) {
            Some(SystemRole::SystemAdmin)
        } else if has(&self.editor) || has(&self.viewer) {
            Some(SystemRole::Auditor)
        } else {
            // A default never makes anyone a system-admin, whatever is
            // stored (fail closed: refused instead).
            default.filter(|r| *r < SystemRole::SystemAdmin)
        }
    }
}

/// Extracts the string values at a dotted claim path (`roles`,
/// `realm_access.roles`, `resource_access.hfs-web.roles`, `groups`) from a
/// decoded ID/access token. A string becomes one value, an array of strings
/// its elements; anything else none.
pub fn claim_values(claims: &serde_json::Value, path: &str) -> Vec<String> {
    let mut cur = claims;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        match cur.get(part) {
            Some(v) => cur = v,
            None => return Vec::new(),
        }
    }
    match cur {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// The console's OIDC client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OidcClientSettings {
    /// Issuer (discovery at `{issuer}/.well-known/openid-configuration`).
    pub issuer: String,
    /// Client id registered for the console (e.g. `hfs-web`).
    pub client_id: String,
    /// Confidential client secret (sealed, AAD `console:oidc.clientSecret`);
    /// `None` = public client with PKCE only.
    #[serde(default)]
    pub client_secret: Option<SealedSecret>,
    /// Requested scopes.
    #[serde(default = "default_oidc_scopes")]
    pub scopes: String,
    /// Overrides of discovered endpoints.
    #[serde(default)]
    pub authorization_endpoint: Option<String>,
    /// Token endpoint override.
    #[serde(default)]
    pub token_endpoint: Option<String>,
    /// End-session endpoint override.
    #[serde(default)]
    pub end_session_endpoint: Option<String>,
    /// Dotted claim path carrying roles/groups (ID token, then userinfo).
    #[serde(default = "default_role_claim")]
    pub role_claim: String,
    /// Claim value → role.
    #[serde(default)]
    pub role_mapping: RoleMapping,
    /// System role of a signed-in user no mapping matches; `None` = refused
    /// ("you have no access to this console"). Default: refused (fail
    /// closed, also for settings written by older versions without the
    /// field); `user` only when configured (`HFS_CONSOLE_OIDC_DEFAULT_ROLE=user`
    /// or the sign-in settings page). Never `system-admin`: a stored
    /// `system-admin` or legacy `admin` default reads as refused
    /// ([`read_default_role`]) and [`RoleMapping::resolve`] clamps it too.
    #[serde(
        default = "default_oidc_default_role",
        deserialize_with = "read_default_role"
    )]
    pub default_role: Option<SystemRole>,
}

/// The default of [`OidcClientSettings::default_role`]: `None` (an
/// unmatched identity-provider user is refused).
pub fn default_oidc_default_role() -> Option<SystemRole> {
    None
}

/// Reads a stored [`OidcClientSettings::default_role`] without ever
/// escalating: `null`, an unknown value, `system-admin` and the legacy
/// `admin` all mean **refused** (a legacy `defaultRole: "admin"` made every
/// identity-provider user an administrator; mapping it to the next role
/// down, `auditor`, would still open every endpoint's data to every such
/// user, so refusing is the safe reading — map an admin claim value
/// instead). `viewer`/`editor` read as `auditor`, as everywhere else.
pub fn read_default_role<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<SystemRole>, D::Error> {
    let raw = Option::<String>::deserialize(d)?;
    Ok(raw
        .as_deref()
        .and_then(SystemRole::parse_legacy)
        .filter(|r| *r < SystemRole::SystemAdmin))
}

fn default_oidc_scopes() -> String {
    "openid profile email".into()
}

fn default_role_claim() -> String {
    "roles".into()
}

/// Built-in account policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LocalAuthSettings {
    /// Minimum password length.
    pub min_password_length: u8,
    /// Failed sign-ins per client address before lockout.
    pub lockout_failures: u8,
    /// Lockout and failure window, minutes.
    pub lockout_minutes: u16,
}

impl Default for LocalAuthSettings {
    fn default() -> Self {
        Self {
            min_password_length: 12,
            lockout_failures: 5,
            lockout_minutes: 15,
        }
    }
}

/// The console authentication configuration (`hfs_console_settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConsoleAuthSettings {
    /// Mode.
    pub mode: ConsoleAuthMode,
    /// System role of visitors in `none` mode (`None` = no access without
    /// the break-glass sign-in). Never `system-admin` unless
    /// `HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN=true` (development only).
    pub anonymous_role: Option<SystemRole>,
    /// OIDC client (`oidc` mode).
    pub oidc: Option<OidcClientSettings>,
    /// Local account policy (`local` mode).
    pub local: LocalAuthSettings,
    /// Idle session lifetime, minutes.
    pub session_idle_minutes: u32,
    /// Absolute session lifetime, hours.
    pub session_absolute_hours: u32,
    /// Allow the `HFS_ADMIN_PASSWORD` administrator to sign in in every mode.
    pub break_glass: bool,
    /// Extra origins accepted on cookie-authenticated writes (CSRF), on top
    /// of the request host and `HFS_BASE_URL`'s origin.
    pub allowed_origins: Vec<String>,
}

impl Default for ConsoleAuthSettings {
    fn default() -> Self {
        Self {
            mode: ConsoleAuthMode::None,
            anonymous_role: Some(SystemRole::Auditor),
            oidc: None,
            local: LocalAuthSettings::default(),
            session_idle_minutes: 480,
            session_absolute_hours: 24,
            break_glass: true,
            allowed_origins: Vec::new(),
        }
    }
}

/// A built-in account (`hfs_console_users`). `password_hash` is a PHC string
/// (`$argon2id$v=19$m=19456,t=2,p=1$…`) and is never serialized to API
/// responses (`skip_serializing`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleUser {
    /// UUID.
    pub id: String,
    /// Sign-in name (unique, case-insensitive).
    pub username: String,
    /// Display name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// E-mail.
    #[serde(default)]
    pub email: Option<String>,
    /// System role.
    pub role: SystemRole,
    /// Disabled accounts cannot sign in; their sessions end within 10 s.
    #[serde(default)]
    pub disabled: bool,
    /// Forced password change at next sign-in.
    #[serde(default)]
    pub must_change_password: bool,
    /// PHC hash; never leaves the server.
    #[serde(skip_serializing, default)]
    pub password_hash: Option<String>,
    /// Optimistic-concurrency revision.
    pub revision: u64,
    /// Created.
    pub created_at: DateTime<Utc>,
    /// Updated.
    pub updated_at: DateTime<Utc>,
    /// Last successful sign-in.
    #[serde(default)]
    pub last_login_at: Option<DateTime<Utc>>,
}

/// How a console principal authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConsoleVia {
    /// `none` mode visitor.
    Anonymous,
    /// Built-in account.
    Local,
    /// OIDC.
    Oidc,
    /// `HFS_ADMIN_PASSWORD`.
    BreakGlass,
}

/// The signed-in console user as every layer sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsolePrincipal {
    /// `local:{username}`, `oidc:{iss}|{sub}`, `admin`, `anonymous`.
    pub subject: String,
    /// For the account menu.
    pub display_name: String,
    /// System role.
    pub role: SystemRole,
    /// Per-endpoint server roles (endpoint name → role) from role bindings.
    /// They only ever **add** to what the system role implies
    /// ([`role_for`](Self::role_for)); server-wide administration
    /// (endpoints, users, console settings) always needs
    /// [`SystemRole::SystemAdmin`].
    #[serde(default)]
    pub endpoint_roles: BTreeMap<String, ConsoleRole>,
    /// How.
    pub via: ConsoleVia,
}

impl ConsolePrincipal {
    /// The effective server role on `endpoint`: `admin` for a system-admin;
    /// otherwise the higher of the endpoint's binding and the auditor's
    /// implied `viewer`; otherwise `None` — the endpoint is invisible to
    /// this principal and every surface answers `404`.
    pub fn role_for(&self, endpoint: &str) -> Option<ConsoleRole> {
        let implied = self.role.implied_server_role();
        if self.role == SystemRole::SystemAdmin {
            return implied;
        }
        let bound = self.endpoint_roles.get(endpoint).copied();
        match (bound, implied) {
            (Some(b), Some(i)) => Some(b.max(i)),
            (b, i) => b.or(i),
        }
    }

    /// Whether `endpoint` exists for this principal (any server role on it).
    pub fn can_see(&self, endpoint: &str) -> bool {
        self.role_for(endpoint).is_some()
    }

    /// Whether this principal holds at least `need` on `endpoint`.
    pub fn has_on(&self, endpoint: &str, need: ConsoleRole) -> bool {
        self.role_for(endpoint).is_some_and(|r| r >= need)
    }

    /// Whether this principal may change server configuration (users,
    /// endpoints, console settings): a system-admin.
    pub fn is_system_admin(&self) -> bool {
        self.role == SystemRole::SystemAdmin
    }

    /// Whether every endpoint is visible to this principal without a
    /// binding (auditor or system-admin).
    pub fn sees_every_endpoint(&self) -> bool {
        self.role >= SystemRole::Auditor
    }
}

/// Resolves the console session of a request. Implemented by P3; consumed
/// by the UI guard, the admin API guard and the FHIR auth layer (P2), which
/// turns a principal into an `helios_auth::Principal` with
/// [`ConsoleRole::data_scopes`]. Takes the raw `Cookie` header so this crate
/// needs no HTTP types.
#[async_trait]
pub trait ConsoleSessionResolver: Send + Sync {
    /// The principal of a valid session, else `None` (also for anonymous
    /// `none`-mode visitors: callers apply `anonymous_role` themselves).
    async fn resolve(&self, cookie_header: &str) -> Option<ConsolePrincipal>;

    /// Like [`resolve`](Self::resolve), plus the session's synchronizer CSRF
    /// token (design §7.3) when the session has one. FHIR API writes made
    /// with the console cookie must present it as `X-CSRF-Token`. The
    /// default (resolvers without tokens, e.g. test fakes) returns `None`,
    /// and callers then fall back to the same-site `Origin` check alone.
    async fn resolve_with_csrf(
        &self,
        cookie_header: &str,
    ) -> Option<(ConsolePrincipal, Option<String>)> {
        self.resolve(cookie_header).await.map(|p| (p, None))
    }
}

/// Store failures for console settings and users.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ConsoleStoreError {
    /// `404`.
    #[error("not found")]
    NotFound,
    /// `409` with the current revision.
    #[error("revision conflict: current revision is {current}")]
    Conflict {
        /// Stored revision.
        current: u64,
    },
    /// `409`.
    #[error("username {0:?} is taken")]
    DuplicateUsername(String),
    /// `409`: e.g. demoting or disabling the last enabled system-admin.
    #[error("{0}")]
    Forbidden(String),
    /// `503`.
    #[error("console store unavailable: {0}")]
    Unavailable(String),
}

/// Persistence of console settings, users and per-endpoint role bindings
/// (`hfs_console_settings`, `hfs_console_users`, `hfs_console_role_bindings`).
#[async_trait]
pub trait ConsoleStore: Send + Sync {
    /// Settings and their revision (`None` before first save → env defaults).
    async fn settings(&self) -> Result<Option<(ConsoleAuthSettings, u64)>, ConsoleStoreError>;
    /// CAS save (`expected_revision` 0 = first save).
    async fn save_settings(
        &self,
        settings: &ConsoleAuthSettings,
        expected_revision: u64,
        actor: &str,
    ) -> Result<u64, ConsoleStoreError>;
    /// All users, by username.
    async fn list_users(&self) -> Result<Vec<ConsoleUser>, ConsoleStoreError>;
    /// One user by username (case-insensitive).
    async fn user_by_name(&self, username: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError>;
    /// Creates a user (id, revision, timestamps assigned by the store).
    async fn create_user(&self, user: ConsoleUser) -> Result<ConsoleUser, ConsoleStoreError>;
    /// CAS update of profile, role, flags and (when `Some`) the hash.
    /// Refuses to leave no enabled system-admin.
    async fn update_user(
        &self,
        user: ConsoleUser,
        expected_revision: u64,
    ) -> Result<ConsoleUser, ConsoleStoreError>;
    /// Deletes a user (same last-system-admin rule) and ends their sessions.
    async fn delete_user(&self, id: &str) -> Result<(), ConsoleStoreError>;
    /// Stamps `last_login_at`.
    async fn record_login(&self, id: &str, at: DateTime<Utc>) -> Result<(), ConsoleStoreError>;
    /// Per-endpoint role bindings of a subject (endpoint name → role). An
    /// error must make the caller deny (no bindings), never allow.
    async fn endpoint_roles(
        &self,
        subject: &str,
    ) -> Result<BTreeMap<String, ConsoleRole>, ConsoleStoreError>;

    // ---- added by P3 (default methods, so P0 implementations stay valid) ----

    /// One user by id.
    async fn user_by_id(&self, id: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError> {
        Ok(self.list_users().await?.into_iter().find(|u| u.id == id))
    }

    /// Every per-endpoint role binding.
    async fn list_role_bindings(&self) -> Result<Vec<RoleBinding>, ConsoleStoreError> {
        Err(ConsoleStoreError::Unavailable(
            "role bindings are not supported by this store".into(),
        ))
    }

    /// Creates or replaces the binding of `subject` on endpoint `endpoint`
    /// (by name). `NotFound` when the endpoint does not exist.
    async fn set_role_binding(
        &self,
        _subject: &str,
        _endpoint: &str,
        _role: ConsoleRole,
        _actor: &str,
    ) -> Result<(), ConsoleStoreError> {
        Err(ConsoleStoreError::Unavailable(
            "role bindings are not supported by this store".into(),
        ))
    }

    /// Removes a binding; `NotFound` when there was none.
    async fn delete_role_binding(
        &self,
        _subject: &str,
        _endpoint: &str,
    ) -> Result<(), ConsoleStoreError> {
        Err(ConsoleStoreError::Unavailable(
            "role bindings are not supported by this store".into(),
        ))
    }
}

/// A per-endpoint role binding (`hfs_console_role_bindings`), endpoint by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleBinding {
    /// `local:{username}`, `oidc:{iss}|{sub}`.
    pub subject: String,
    /// Endpoint name.
    pub endpoint: String,
    /// Role on that endpoint.
    pub role: ConsoleRole,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_order_and_scopes() {
        assert!(
            ConsoleRole::Viewer < ConsoleRole::Editor && ConsoleRole::Editor < ConsoleRole::Admin
        );
        assert_eq!(ConsoleRole::Admin.data_scopes(ConsoleAccess::Off), None);
        assert_eq!(
            ConsoleRole::Admin.data_scopes(ConsoleAccess::ReadOnly),
            Some("system/*.rs")
        );
        assert_eq!(
            ConsoleRole::Viewer.data_scopes(ConsoleAccess::RoleBased),
            Some("system/*.rs")
        );
        assert_eq!(
            ConsoleRole::Editor.data_scopes(ConsoleAccess::RoleBased),
            Some("system/*.cruds")
        );
        for r in [ConsoleRole::Viewer, ConsoleRole::Editor, ConsoleRole::Admin] {
            assert_eq!(ConsoleRole::parse(r.as_str()), Some(r));
        }
    }

    #[test]
    fn role_mapping_highest_wins() {
        let m = RoleMapping {
            admin: vec!["hfs-admin".into()],
            editor: vec!["hfs-editor".into()],
            viewer: vec!["staff".into()],
        };
        let v = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            m.resolve(&v(&["staff", "hfs-admin"]), None),
            Some(SystemRole::SystemAdmin)
        );
        assert_eq!(m.resolve(&v(&["staff"]), None), Some(SystemRole::Auditor));
        // The legacy editor mapping no longer grants edit anywhere.
        assert_eq!(
            m.resolve(&v(&["hfs-editor"]), None),
            Some(SystemRole::Auditor)
        );
        assert_eq!(m.resolve(&v(&["other"]), None), None);
        assert_eq!(
            m.resolve(&v(&["other"]), Some(SystemRole::User)),
            Some(SystemRole::User)
        );
    }

    #[test]
    fn system_roles_parse_and_map_legacy_values_without_escalation() {
        for r in SystemRole::ALL {
            assert_eq!(SystemRole::parse(r.as_str()), Some(r));
            assert_eq!(SystemRole::parse_legacy(r.as_str()), Some(r));
            let json = serde_json::to_string(&r).unwrap();
            assert_eq!(json, format!("\"{}\"", r.as_str()));
            assert_eq!(serde_json::from_str::<SystemRole>(&json).unwrap(), r);
        }
        assert_eq!(SystemRole::parse("admin"), None);
        assert_eq!(
            SystemRole::parse_legacy("admin"),
            Some(SystemRole::SystemAdmin)
        );
        assert_eq!(
            SystemRole::parse_legacy("viewer"),
            Some(SystemRole::Auditor)
        );
        assert_eq!(
            SystemRole::parse_legacy("editor"),
            Some(SystemRole::Auditor)
        );
        for bad in ["", "none", "Admin", "root", "system_admin"] {
            assert_eq!(SystemRole::parse_legacy(bad), None, "{bad}");
            assert!(serde_json::from_str::<SystemRole>(&format!("\"{bad}\"")).is_err());
        }
        assert!(SystemRole::User < SystemRole::Auditor);
        assert!(SystemRole::Auditor < SystemRole::SystemAdmin);
    }

    #[test]
    fn oidc_default_role_fails_closed_and_never_escalates() {
        let read = |v: serde_json::Value| {
            let mut o = serde_json::json!({"issuer": "https://i", "clientId": "c"});
            o["defaultRole"] = v;
            serde_json::from_value::<OidcClientSettings>(o)
                .unwrap()
                .default_role
        };
        // Absent (settings of older versions, env-only setups): refused.
        let o: OidcClientSettings =
            serde_json::from_value(serde_json::json!({"issuer": "https://i", "clientId": "c"}))
                .unwrap();
        assert_eq!(o.default_role, None);
        assert_eq!(read(serde_json::Value::Null), None);
        assert_eq!(read("user".into()), Some(SystemRole::User));
        assert_eq!(read("viewer".into()), Some(SystemRole::Auditor));
        assert_eq!(read("editor".into()), Some(SystemRole::Auditor));
        // A default never yields system-admin: legacy `admin` is refused.
        assert_eq!(read("admin".into()), None);
        assert_eq!(read("system-admin".into()), None);
        assert_eq!(read("root".into()), None);
        // ... and the mapping clamps whatever it is handed.
        let m = RoleMapping::default();
        assert_eq!(m.resolve(&[], Some(SystemRole::SystemAdmin)), None);
        assert_eq!(
            m.resolve(&[], Some(SystemRole::Auditor)),
            Some(SystemRole::Auditor)
        );
    }

    #[test]
    fn claim_paths() {
        let c = serde_json::json!({
            "realm_access": {"roles": ["hfs-admin", "offline_access"]},
            "groups": "lab",
            "n": 1
        });
        assert_eq!(
            claim_values(&c, "realm_access.roles"),
            vec!["hfs-admin", "offline_access"]
        );
        assert_eq!(claim_values(&c, "groups"), vec!["lab"]);
        assert!(claim_values(&c, "n").is_empty());
        assert!(claim_values(&c, "missing.path").is_empty());
    }

    /// The effective-role rule of the two-axis model, for every system role
    /// × binding (none / viewer / editor / admin).
    #[test]
    fn principal_effective_roles() {
        use ConsoleRole::*;
        let principal = |role: SystemRole, bound: Option<ConsoleRole>| {
            let mut p = ConsolePrincipal {
                subject: "local:bob".into(),
                display_name: "Bob".into(),
                role,
                endpoint_roles: BTreeMap::new(),
                via: ConsoleVia::Local,
            };
            if let Some(b) = bound {
                p.endpoint_roles.insert("lab".into(), b);
            }
            p
        };
        let cases: &[(SystemRole, Option<ConsoleRole>, Option<ConsoleRole>)] = &[
            (SystemRole::User, None, None),
            (SystemRole::User, Some(Viewer), Some(Viewer)),
            (SystemRole::User, Some(Editor), Some(Editor)),
            (SystemRole::User, Some(Admin), Some(Admin)),
            (SystemRole::Auditor, None, Some(Viewer)),
            (SystemRole::Auditor, Some(Viewer), Some(Viewer)),
            (SystemRole::Auditor, Some(Editor), Some(Editor)),
            (SystemRole::Auditor, Some(Admin), Some(Admin)),
            (SystemRole::SystemAdmin, None, Some(Admin)),
            // A binding never lowers a system-admin.
            (SystemRole::SystemAdmin, Some(Viewer), Some(Admin)),
        ];
        for (role, bound, want) in cases {
            let p = principal(*role, *bound);
            assert_eq!(p.role_for("lab"), *want, "{role} bound {bound:?}");
            assert_eq!(p.can_see("lab"), want.is_some(), "{role} bound {bound:?}");
            // Another endpoint: only what the system role implies.
            assert_eq!(p.role_for("other"), role.implied_server_role());
        }
        let user = principal(SystemRole::User, Some(Admin));
        assert!(!user.is_system_admin() && !user.sees_every_endpoint());
        assert!(user.has_on("lab", Admin) && !user.has_on("other", Viewer));
        assert!(principal(SystemRole::Auditor, None).sees_every_endpoint());
        assert!(principal(SystemRole::SystemAdmin, None).is_system_admin());
    }

    #[test]
    fn user_hash_never_serialized() {
        let u = ConsoleUser {
            id: "1".into(),
            username: "alice".into(),
            display_name: None,
            email: None,
            role: SystemRole::SystemAdmin,
            disabled: false,
            must_change_password: false,
            password_hash: Some("$argon2id$v=19$secret".into()),
            revision: 1,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_login_at: None,
        };
        let s = serde_json::to_string(&u).unwrap();
        assert!(!s.contains("argon2id"), "{s}");
    }

    #[test]
    fn settings_defaults_are_todays_behaviour() {
        let s: ConsoleAuthSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.mode, ConsoleAuthMode::None);
        assert_eq!(s.anonymous_role, Some(SystemRole::Auditor));
        // Settings stored by older versions keep their meaning.
        let s: ConsoleAuthSettings = serde_json::from_str(r#"{"anonymousRole":"editor"}"#).unwrap();
        assert_eq!(s.anonymous_role, Some(SystemRole::Auditor));
        assert!(
            serde_json::from_str::<ConsoleAuthSettings>(r#"{"anonymousRole":"root"}"#).is_err()
        );
        assert!(s.break_glass);
    }
}
