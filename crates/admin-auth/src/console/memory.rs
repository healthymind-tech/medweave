//! In-process [`ConsoleStore`]: the reference model for tests and the store
//! of non-PostgreSQL deployments (settings and accounts then live until
//! restart; the console says so).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use helios_endpoints::console::{
    ConsoleAuthSettings, ConsoleRole, ConsoleStore, ConsoleStoreError, ConsoleUser, OidcIdentity,
    OidcUser, RoleBinding, SystemRole, email_is_non_ascii, normalize_email, oidc_subject,
    pending_subject,
};

#[derive(Default)]
struct Inner {
    settings: Option<(ConsoleAuthSettings, u64)>,
    users: Vec<ConsoleUser>,
    /// (subject, endpoint key) → role. The key is the endpoint's **id** when
    /// a [`EndpointDirectory`] is attached (as the PostgreSQL store keys
    /// bindings), its name otherwise.
    bindings: BTreeMap<(String, String), ConsoleRole>,
    /// The OIDC user directory.
    oidc: Vec<OidcUser>,
}

impl Inner {
    /// Moves (`to` `Some`) or drops every binding of subject `from`; a
    /// binding the target already holds is kept.
    fn move_bindings(&mut self, from: &str, to: Option<&str>) {
        let moved: Vec<((String, String), ConsoleRole)> = self
            .bindings
            .iter()
            .filter(|((s, _), _)| s == from)
            .map(|(k, r)| (k.clone(), *r))
            .collect();
        for ((_, endpoint), role) in moved {
            self.bindings.remove(&(from.to_string(), endpoint.clone()));
            if let Some(to) = to {
                self.bindings
                    .entry((to.to_string(), endpoint))
                    .or_insert(role);
            }
        }
    }
}

/// The live endpoints, as the memory store sees them: name ↔ id of every
/// endpoint that is not deleted. With one attached the memory store keys
/// bindings by endpoint id, refuses bindings on unknown or deleted
/// endpoints, and drops a deleted endpoint's bindings, exactly like the
/// PostgreSQL store (whose bindings reference `hfs_endpoints.id`).
pub trait EndpointDirectory: Send + Sync {
    /// The id of the live endpoint named `name`.
    fn id_of(&self, name: &str) -> Option<String>;
    /// The name of the live endpoint with id `id`.
    fn name_of(&self, id: &str) -> Option<String>;
}

/// [`EndpointDirectory`] over the endpoint registry's current snapshot.
pub struct RegistryDirectory(pub Arc<helios_endpoints::EndpointRegistry>);

impl EndpointDirectory for RegistryDirectory {
    fn id_of(&self, name: &str) -> Option<String> {
        self.0.snapshot().by_name(name).map(|e| e.id.clone())
    }

    fn name_of(&self, id: &str) -> Option<String> {
        self.0
            .snapshot()
            .endpoints()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.name().to_string())
    }
}

/// See the module docs. Bindings are checked against an attached
/// [`EndpointDirectory`] (deployments: the endpoint registry), else against
/// `endpoints` (a fixed list of names, tests), else not at all.
#[derive(Default)]
pub struct MemoryConsoleStore {
    inner: Mutex<Inner>,
    endpoints: Option<Vec<String>>,
    directory: OnceLock<Arc<dyn EndpointDirectory>>,
}

impl MemoryConsoleStore {
    /// An empty store accepting bindings on any endpoint name.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty store accepting bindings only on `endpoints`.
    pub fn with_endpoints(endpoints: Vec<String>) -> Self {
        Self {
            endpoints: Some(endpoints),
            ..Self::default()
        }
    }

    /// An empty store whose bindings follow `directory` (see
    /// [`EndpointDirectory`]).
    pub fn with_directory(directory: Arc<dyn EndpointDirectory>) -> Self {
        let s = Self::default();
        let _ = s.directory.set(directory);
        s
    }

    /// Attaches the endpoint directory once (later calls are ignored). Do it
    /// before the first binding is written.
    pub fn attach_directory(&self, directory: Arc<dyn EndpointDirectory>) {
        let _ = self.directory.set(directory);
    }

    /// Inserts a directory entry as is, bypassing every check: only for
    /// tests that need a state the store refuses to create (two live
    /// pending entries for one e-mail, left by an older build).
    #[cfg(test)]
    pub(crate) fn insert_oidc_user_unchecked(&self, user: OidcUser) {
        self.lock().oidc.push(user);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The live bindings as (subject, endpoint name, role). Bindings on an
    /// endpoint the directory no longer knows (deleted) are dropped for good,
    /// so a later endpoint never inherits them.
    fn live_bindings(&self) -> Vec<(String, String, ConsoleRole)> {
        let mut inner = self.lock();
        let Some(dir) = self.directory.get() else {
            return inner
                .bindings
                .iter()
                .map(|((s, e), r)| (s.clone(), e.clone(), *r))
                .collect();
        };
        let mut out = Vec::new();
        inner.bindings.retain(|(s, id), r| match dir.name_of(id) {
            Some(name) => {
                out.push((s.clone(), name, *r));
                true
            }
            None => false,
        });
        out.sort();
        out
    }

    /// The binding key of endpoint `name`, `None` when bindings may not name
    /// it (unknown or deleted).
    fn key_of(&self, name: &str) -> Option<String> {
        match (self.directory.get(), &self.endpoints) {
            (Some(dir), _) => dir.id_of(name),
            (None, Some(known)) => known.iter().any(|e| e == name).then(|| name.to_string()),
            (None, None) => Some(name.to_string()),
        }
    }
}

fn would_leave_no_admin(users: &[ConsoleUser], id: &str, still_admin: bool) -> bool {
    if still_admin {
        return false;
    }
    let enabled_admin = |u: &ConsoleUser| u.role == SystemRole::SystemAdmin && !u.disabled;
    let was = users.iter().any(|u| u.id == id && enabled_admin(u));
    let others = users
        .iter()
        .filter(|u| u.id != id && enabled_admin(u))
        .count();
    was && others == 0
}

const LAST_ADMIN: &str =
    "the last enabled system-admin account cannot be disabled, demoted or deleted";

#[async_trait]
impl ConsoleStore for MemoryConsoleStore {
    async fn settings(&self) -> Result<Option<(ConsoleAuthSettings, u64)>, ConsoleStoreError> {
        Ok(self.lock().settings.clone())
    }

    async fn save_settings(
        &self,
        settings: &ConsoleAuthSettings,
        expected_revision: u64,
        _actor: &str,
    ) -> Result<u64, ConsoleStoreError> {
        let mut inner = self.lock();
        let current = inner.settings.as_ref().map(|(_, r)| *r).unwrap_or(0);
        if current != expected_revision {
            return Err(ConsoleStoreError::Conflict { current });
        }
        inner.settings = Some((settings.clone(), current + 1));
        Ok(current + 1)
    }

    async fn list_users(&self) -> Result<Vec<ConsoleUser>, ConsoleStoreError> {
        let mut users = self.lock().users.clone();
        users.sort_by_key(|u| u.username.to_lowercase());
        Ok(users)
    }

    async fn user_by_name(&self, username: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError> {
        let lower = username.to_lowercase();
        Ok(self
            .lock()
            .users
            .iter()
            .find(|u| u.username.to_lowercase() == lower)
            .cloned())
    }

    async fn user_by_id(&self, id: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError> {
        Ok(self.lock().users.iter().find(|u| u.id == id).cloned())
    }

    async fn create_user(&self, mut user: ConsoleUser) -> Result<ConsoleUser, ConsoleStoreError> {
        let mut inner = self.lock();
        let lower = user.username.to_lowercase();
        if inner
            .users
            .iter()
            .any(|u| u.username.to_lowercase() == lower)
        {
            return Err(ConsoleStoreError::DuplicateUsername(user.username));
        }
        if user.id.is_empty() {
            user.id = uuid::Uuid::new_v4().to_string();
        }
        let now = Utc::now();
        user.revision = 1;
        user.created_at = now;
        user.updated_at = now;
        user.last_login_at = None;
        inner.users.push(user.clone());
        Ok(user)
    }

    async fn update_user(
        &self,
        mut user: ConsoleUser,
        expected_revision: u64,
    ) -> Result<ConsoleUser, ConsoleStoreError> {
        let mut inner = self.lock();
        let lower = user.username.to_lowercase();
        if inner
            .users
            .iter()
            .any(|u| u.id != user.id && u.username.to_lowercase() == lower)
        {
            return Err(ConsoleStoreError::DuplicateUsername(user.username));
        }
        let still_admin = user.role == SystemRole::SystemAdmin && !user.disabled;
        if would_leave_no_admin(&inner.users, &user.id, still_admin) {
            // Checked after the existence/revision checks below in PG; keep
            // the same precedence here.
            let current = inner.users.iter().find(|u| u.id == user.id);
            match current {
                None => return Err(ConsoleStoreError::NotFound),
                Some(c) if c.revision != expected_revision => {
                    return Err(ConsoleStoreError::Conflict {
                        current: c.revision,
                    });
                }
                _ => return Err(ConsoleStoreError::Forbidden(LAST_ADMIN.into())),
            }
        }
        let existing = inner
            .users
            .iter_mut()
            .find(|u| u.id == user.id)
            .ok_or(ConsoleStoreError::NotFound)?;
        if existing.revision != expected_revision {
            return Err(ConsoleStoreError::Conflict {
                current: existing.revision,
            });
        }
        if user.password_hash.is_none() {
            user.password_hash = existing.password_hash.clone();
        }
        user.revision = existing.revision + 1;
        user.created_at = existing.created_at;
        user.last_login_at = existing.last_login_at;
        user.updated_at = Utc::now();
        *existing = user.clone();
        Ok(user)
    }

    async fn delete_user(&self, id: &str) -> Result<(), ConsoleStoreError> {
        let mut inner = self.lock();
        let Some(user) = inner.users.iter().find(|u| u.id == id).cloned() else {
            return Err(ConsoleStoreError::NotFound);
        };
        if would_leave_no_admin(&inner.users, id, false) {
            return Err(ConsoleStoreError::Forbidden(LAST_ADMIN.into()));
        }
        inner.users.retain(|u| u.id != id);
        let subject = format!("local:{}", user.username.to_lowercase());
        inner.bindings.retain(|(s, _), _| *s != subject);
        Ok(())
    }

    async fn record_login(&self, id: &str, at: DateTime<Utc>) -> Result<(), ConsoleStoreError> {
        if let Some(u) = self.lock().users.iter_mut().find(|u| u.id == id) {
            u.last_login_at = Some(at);
        }
        Ok(())
    }

    async fn endpoint_roles(
        &self,
        subject: &str,
    ) -> Result<BTreeMap<String, ConsoleRole>, ConsoleStoreError> {
        Ok(self
            .live_bindings()
            .into_iter()
            .filter(|(s, _, _)| s == subject)
            .map(|(_, e, r)| (e, r))
            .collect())
    }

    async fn list_role_bindings(&self) -> Result<Vec<RoleBinding>, ConsoleStoreError> {
        Ok(self
            .live_bindings()
            .into_iter()
            .map(|(subject, endpoint, role)| RoleBinding {
                subject,
                endpoint,
                role,
            })
            .collect())
    }

    async fn set_role_binding(
        &self,
        subject: &str,
        endpoint: &str,
        role: ConsoleRole,
        _actor: &str,
    ) -> Result<(), ConsoleStoreError> {
        let key = self.key_of(endpoint).ok_or(ConsoleStoreError::NotFound)?;
        self.lock().bindings.insert((subject.into(), key), role);
        Ok(())
    }

    async fn delete_role_binding(
        &self,
        subject: &str,
        endpoint: &str,
    ) -> Result<(), ConsoleStoreError> {
        let key = self.key_of(endpoint).ok_or(ConsoleStoreError::NotFound)?;
        self.lock()
            .bindings
            .remove(&(subject.to_string(), key))
            .map(|_| ())
            .ok_or(ConsoleStoreError::NotFound)
    }

    async fn list_oidc_users(&self) -> Result<Vec<OidcUser>, ConsoleStoreError> {
        let mut users = self.lock().oidc.clone();
        users.sort_by(|a, b| {
            (a.email_norm().is_none(), a.email_norm(), &a.id).cmp(&(
                b.email_norm().is_none(),
                b.email_norm(),
                &b.id,
            ))
        });
        Ok(users)
    }

    async fn oidc_user_by_id(&self, id: &str) -> Result<Option<OidcUser>, ConsoleStoreError> {
        Ok(self.lock().oidc.iter().find(|u| u.id == id).cloned())
    }

    async fn oidc_user_by_subject(
        &self,
        issuer: &str,
        sub: &str,
    ) -> Result<Option<OidcUser>, ConsoleStoreError> {
        Ok(self
            .lock()
            .oidc
            .iter()
            .find(|u| u.issuer.as_deref() == Some(issuer) && u.sub.as_deref() == Some(sub))
            .cloned())
    }

    async fn oidc_users_by_email(
        &self,
        email_norm: &str,
    ) -> Result<Vec<OidcUser>, ConsoleStoreError> {
        let mut v: Vec<OidcUser> = self
            .lock()
            .oidc
            .iter()
            .filter(|u| u.email_norm().as_deref() == Some(email_norm))
            .cloned()
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(v)
    }

    async fn create_pending_oidc_user(
        &self,
        mut user: OidcUser,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let email = user
            .email
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        if email_is_non_ascii(&email) {
            return Err(ConsoleStoreError::Forbidden(
                "a pre-provisioned e-mail must be ASCII".into(),
            ));
        }
        let Some(norm) = normalize_email(&email) else {
            return Err(ConsoleStoreError::Forbidden(
                "a pending OIDC user needs an e-mail".into(),
            ));
        };
        if user.pending_expires_at.is_none() {
            return Err(ConsoleStoreError::Forbidden(
                "a pending OIDC user needs an expiry".into(),
            ));
        }
        let mut inner = self.lock();
        // Under the lock: a verified linked entry, or a live pending one,
        // with this e-mail (two concurrent creates cannot both pass).
        let now = Utc::now();
        if inner.oidc.iter().any(|u| {
            u.email_norm().as_deref() == Some(norm.as_str())
                && if u.is_pending() {
                    !u.is_expired(now)
                } else {
                    u.email_verified
                }
        }) {
            return Err(ConsoleStoreError::DuplicateEmail(email));
        }
        if user.id.is_empty() {
            user.id = uuid::Uuid::new_v4().to_string();
        }
        user.issuer = None;
        user.sub = None;
        user.email = Some(email);
        user.email_verified = false;
        user.first_login_at = None;
        user.last_login_at = None;
        user.revision = 1;
        user.created_at = now;
        user.updated_at = now;
        inner.oidc.push(user.clone());
        Ok(user)
    }

    async fn link_pending_oidc_user(
        &self,
        id: &str,
        identity: &OidcIdentity,
        at: DateTime<Utc>,
    ) -> Result<Option<OidcUser>, ConsoleStoreError> {
        let mut inner = self.lock();
        if inner.oidc.iter().any(|u| {
            u.issuer.as_deref() == Some(identity.issuer.as_str())
                && u.sub.as_deref() == Some(identity.sub.as_str())
        }) {
            return Ok(None);
        }
        let Some(u) = inner
            .oidc
            .iter_mut()
            .find(|u| u.id == id && u.is_pending() && !u.disabled && !u.is_expired(at))
        else {
            return Ok(None);
        };
        u.issuer = Some(identity.issuer.clone());
        u.sub = Some(identity.sub.clone());
        u.email = identity.email.as_deref().map(|e| e.trim().to_string());
        u.email_verified = identity.email_verified;
        if u.display_name.is_none() {
            u.display_name = identity.display_name.clone();
        }
        u.pending_expires_at = None;
        u.first_login_at = Some(at);
        u.last_login_at = Some(at);
        u.revision += 1;
        u.updated_at = Utc::now();
        let linked = u.clone();
        inner.move_bindings(
            &pending_subject(id),
            Some(&oidc_subject(&identity.issuer, &identity.sub)),
        );
        Ok(Some(linked))
    }

    async fn record_oidc_sign_in(
        &self,
        identity: &OidcIdentity,
        at: DateTime<Utc>,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let mut inner = self.lock();
        let email = identity.email.as_deref().map(|e| e.trim().to_string());
        if let Some(u) = inner.oidc.iter_mut().find(|u| {
            u.issuer.as_deref() == Some(identity.issuer.as_str())
                && u.sub.as_deref() == Some(identity.sub.as_str())
        }) {
            u.email = email;
            u.email_verified = identity.email_verified;
            if u.display_name.is_none() {
                u.display_name = identity.display_name.clone();
            }
            u.last_login_at = Some(at);
            return Ok(u.clone());
        }
        let now = Utc::now();
        let user = OidcUser {
            id: uuid::Uuid::new_v4().to_string(),
            issuer: Some(identity.issuer.clone()),
            sub: Some(identity.sub.clone()),
            email,
            email_verified: identity.email_verified,
            display_name: identity.display_name.clone(),
            role: None,
            disabled: false,
            pending_expires_at: None,
            first_login_at: Some(at),
            last_login_at: Some(at),
            created_by: None,
            revision: 1,
            created_at: now,
            updated_at: now,
        };
        inner.oidc.push(user.clone());
        Ok(user)
    }

    async fn update_oidc_user(
        &self,
        user: OidcUser,
        expected_revision: u64,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let mut inner = self.lock();
        let u = inner
            .oidc
            .iter_mut()
            .find(|u| u.id == user.id)
            .ok_or(ConsoleStoreError::NotFound)?;
        if u.revision != expected_revision {
            return Err(ConsoleStoreError::Conflict {
                current: u.revision,
            });
        }
        u.role = user.role;
        u.disabled = user.disabled;
        u.display_name = user.display_name;
        u.revision += 1;
        u.updated_at = Utc::now();
        Ok(u.clone())
    }

    async fn delete_oidc_user(&self, id: &str) -> Result<OidcUser, ConsoleStoreError> {
        let mut inner = self.lock();
        let pos = inner
            .oidc
            .iter()
            .position(|u| u.id == id)
            .ok_or(ConsoleStoreError::NotFound)?;
        let deleted = inner.oidc.remove(pos);
        inner.move_bindings(&deleted.subject(), None);
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The memory store's bindings follow the endpoint registry exactly as
    /// the PostgreSQL store's follow `hfs_endpoints` (the same conformance
    /// runs against PostgreSQL in helios-rest's `endpoints_postgres`).
    #[tokio::test]
    async fn bindings_follow_the_registry_like_postgres() {
        use helios_endpoints::store::conformance::{Refresh, bindings_follow_endpoints};
        use helios_endpoints::{
            EndpointRegistry, EndpointSnapshot, EndpointStore, MemoryEndpointStore,
        };
        struct Reload(Arc<MemoryEndpointStore>, Arc<EndpointRegistry>);
        #[async_trait]
        impl Refresh for Reload {
            async fn refresh(&self) {
                self.1.reload_if_stale(self.0.as_ref()).await.unwrap();
            }
        }
        let endpoints = Arc::new(MemoryEndpointStore::new());
        let registry = Arc::new(EndpointRegistry::new(EndpointSnapshot::default()));
        let console =
            MemoryConsoleStore::with_directory(Arc::new(RegistryDirectory(Arc::clone(&registry))));
        let reload = Reload(Arc::clone(&endpoints), registry);
        bindings_follow_endpoints(endpoints.as_ref() as &dyn EndpointStore, &console, &reload)
            .await;
    }

    fn user(name: &str, role: SystemRole) -> ConsoleUser {
        ConsoleUser {
            id: String::new(),
            username: name.into(),
            display_name: None,
            email: None,
            role,
            disabled: false,
            must_change_password: false,
            password_hash: Some("h".into()),
            revision: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            last_login_at: None,
        }
    }

    /// The OIDC user directory behaves as the PostgreSQL store's does (the
    /// same conformance runs in `helios-endpoints`' `pg_console` tests).
    #[tokio::test]
    async fn oidc_directory_conformance() {
        let s = MemoryConsoleStore::with_endpoints(vec!["lab".into()]);
        helios_endpoints::console::conformance::oidc_directory(&s, "lab").await;
    }

    #[tokio::test]
    async fn crud_cas_and_last_admin_rule() {
        let s = MemoryConsoleStore::with_endpoints(vec!["lab".into()]);
        assert_eq!(s.settings().await.unwrap(), None);
        let r = s
            .save_settings(&ConsoleAuthSettings::default(), 0, "a")
            .await
            .unwrap();
        assert_eq!(r, 1);
        assert_eq!(
            s.save_settings(&ConsoleAuthSettings::default(), 0, "a")
                .await,
            Err(ConsoleStoreError::Conflict { current: 1 })
        );

        let alice = s
            .create_user(user("Alice", SystemRole::SystemAdmin))
            .await
            .unwrap();
        assert_eq!(
            s.create_user(user("ALICE", SystemRole::Auditor)).await,
            Err(ConsoleStoreError::DuplicateUsername("ALICE".into()))
        );
        let mut demote = alice.clone();
        demote.role = SystemRole::Auditor;
        demote.password_hash = None;
        assert!(matches!(
            s.update_user(demote.clone(), 1).await,
            Err(ConsoleStoreError::Forbidden(_))
        ));
        assert!(matches!(
            s.delete_user(&alice.id).await,
            Err(ConsoleStoreError::Forbidden(_))
        ));
        let bob = s
            .create_user(user("bob", SystemRole::SystemAdmin))
            .await
            .unwrap();
        let u = s.update_user(demote.clone(), 1).await.unwrap();
        assert_eq!((u.role, u.revision), (SystemRole::Auditor, 2));
        assert_eq!(u.password_hash.as_deref(), Some("h"), "None keeps the hash");
        assert_eq!(
            s.update_user(demote, 1).await,
            Err(ConsoleStoreError::Conflict { current: 2 })
        );
        let mut rename = bob.clone();
        rename.username = "alice".into();
        assert!(matches!(
            s.update_user(rename, 1).await,
            Err(ConsoleStoreError::DuplicateUsername(_))
        ));

        s.set_role_binding("local:alice", "lab", ConsoleRole::Admin, "a")
            .await
            .unwrap();
        assert_eq!(
            s.set_role_binding("local:alice", "x", ConsoleRole::Admin, "a")
                .await,
            Err(ConsoleStoreError::NotFound)
        );
        assert_eq!(s.list_role_bindings().await.unwrap().len(), 1);
        assert_eq!(
            s.endpoint_roles("local:alice").await.unwrap().get("lab"),
            Some(&ConsoleRole::Admin)
        );
        s.delete_user(&alice.id).await.unwrap();
        assert!(s.list_role_bindings().await.unwrap().is_empty());
        assert_eq!(
            s.delete_role_binding("local:alice", "lab").await,
            Err(ConsoleStoreError::NotFound)
        );
        s.record_login(&bob.id, Utc::now()).await.unwrap();
        assert!(
            s.user_by_id(&bob.id)
                .await
                .unwrap()
                .unwrap()
                .last_login_at
                .is_some()
        );
        assert!(s.user_by_name("BOB").await.unwrap().is_some());
    }
}
