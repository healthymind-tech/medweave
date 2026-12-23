//! PostgreSQL [`ConsoleStore`] (package P3, feature `postgres`).
//!
//! Tables come from fork migrations `hm-0009-console-auth`,
//! `hm-0070-console-system-roles` (system roles, endpoint group codes) and
//! `hm-0071-console-oidc-directory` (the OIDC user directory, binding
//! sources) (`crates/persistence/src/backends/postgres/schema.rs`):
//! `hfs_console_settings` (one row, id 1), `hfs_console_users`,
//! `hfs_console_oidc_users`, `hfs_console_role_bindings` (endpoint by id,
//! FK to `hfs_endpoints`; this store reads and writes the `manual` ones). Their
//! statement triggers bump `hfs_config_epochs('console')`, so every instance
//! learns of a change.
//!
//! Every write is a compare-and-set on `revision`; the "last enabled
//! system-admin"
//! rule is checked inside the writing transaction under a transaction-scoped
//! advisory lock, so two concurrent demotions cannot both succeed.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::console::{
    ConsoleAuthSettings, ConsoleRole, ConsoleStore, ConsoleStoreError, ConsoleUser, OidcIdentity,
    OidcUser, RoleBinding, SystemRole, email_is_non_ascii, normalize_email, oidc_subject,
    pending_subject,
};

/// Serializes last-admin checks across instances ("HMCONADM").
const ADMIN_LOCK: i64 = 0x484d_434f_4e41_444du64 as i64;

const USER_COLUMNS: &str = "id, username, display_name, email, role, password_hash, disabled, \
     must_change_password, revision, created_at, updated_at, last_login_at";

fn unavailable(e: impl std::fmt::Display) -> ConsoleStoreError {
    ConsoleStoreError::Unavailable(e.to_string())
}

fn user_from_row(row: &tokio_postgres::Row) -> Result<ConsoleUser, ConsoleStoreError> {
    let role: String = row.get(4);
    Ok(ConsoleUser {
        id: row.get(0),
        username: row.get(1),
        display_name: row.get(2),
        email: row.get(3),
        // Unknown roles deny: the account is unreadable, so it cannot sign in.
        role: SystemRole::parse(&role)
            .ok_or_else(|| unavailable(format!("stored role {role:?} is unknown")))?,
        password_hash: row.get(5),
        disabled: row.get(6),
        must_change_password: row.get(7),
        revision: row.get::<_, i64>(8) as u64,
        created_at: row.get(9),
        updated_at: row.get(10),
        last_login_at: row.get(11),
    })
}

const OIDC_COLUMNS: &str = "id, issuer, sub, email, email_verified, display_name, role, disabled, \
     pending_expires_at, first_login_at, last_login_at, created_by, revision, created_at, updated_at";

/// Serializes pending-entry creation against linking ("HMCONOID"), so a
/// pending entry is never created for an e-mail a concurrent link claims.
const OIDC_LOCK: i64 = 0x484d_434f_4e4f_4944u64 as i64;

fn oidc_user_from_row(row: &tokio_postgres::Row) -> Result<OidcUser, ConsoleStoreError> {
    let role: Option<String> = row.get(6);
    let role = match role {
        None => None,
        // Unknown roles deny: the entry is unreadable, so it cannot sign in.
        Some(r) => Some(
            SystemRole::parse(&r)
                .ok_or_else(|| unavailable(format!("stored role {r:?} is unknown")))?,
        ),
    };
    Ok(OidcUser {
        id: row.get(0),
        issuer: row.get(1),
        sub: row.get(2),
        email: row.get(3),
        email_verified: row.get(4),
        display_name: row.get(5),
        role,
        disabled: row.get(7),
        pending_expires_at: row.get(8),
        first_login_at: row.get(9),
        last_login_at: row.get(10),
        created_by: row.get(11),
        revision: row.get::<_, i64>(12) as u64,
        created_at: row.get(13),
        updated_at: row.get(14),
    })
}

/// Moves (or, with `to` `None`, deletes) every binding of subject `from`:
/// endpoint bindings and, when the table exists in this schema, the
/// terminology-scope ones (`hfs_console_scope_bindings`, hm-0012). A
/// binding the target subject already holds is kept as it is.
async fn move_bindings(
    tx: &deadpool_postgres::Transaction<'_>,
    from: &str,
    to: Option<&str>,
) -> Result<(), ConsoleStoreError> {
    if let Some(to) = to {
        tx.execute(
            "INSERT INTO hfs_console_role_bindings
                    (subject, endpoint_id, role, source, created_at, created_by)
             SELECT $2, endpoint_id, role, source, created_at, created_by
               FROM hfs_console_role_bindings WHERE subject = $1
             ON CONFLICT DO NOTHING",
            &[&from, &to],
        )
        .await
        .map_err(unavailable)?;
    }
    tx.execute(
        "DELETE FROM hfs_console_role_bindings WHERE subject = $1",
        &[&from],
    )
    .await
    .map_err(unavailable)?;
    let scoped: bool = tx
        .query_one(
            "SELECT to_regclass(format('%I.%I', current_schema(), 'hfs_console_scope_bindings')) \
             IS NOT NULL",
            &[],
        )
        .await
        .map_err(unavailable)?
        .get(0);
    if scoped {
        if let Some(to) = to {
            tx.execute(
                "INSERT INTO hfs_console_scope_bindings
                        (subject, scope, role, created_at, created_by)
                 SELECT $2, scope, role, created_at, created_by
                   FROM hfs_console_scope_bindings WHERE subject = $1
                 ON CONFLICT DO NOTHING",
                &[&from, &to],
            )
            .await
            .map_err(unavailable)?;
        }
        tx.execute(
            "DELETE FROM hfs_console_scope_bindings WHERE subject = $1",
            &[&from],
        )
        .await
        .map_err(unavailable)?;
    }
    Ok(())
}

fn unique_violation(e: &tokio_postgres::Error) -> bool {
    e.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION)
}

/// [`ConsoleStore`] over the shared `deadpool_postgres::Pool`.
#[derive(Clone)]
pub struct PgConsoleStore {
    pool: deadpool_postgres::Pool,
}

impl std::fmt::Debug for PgConsoleStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgConsoleStore").finish_non_exhaustive()
    }
}

impl PgConsoleStore {
    /// Wraps `pool`. The tables must exist (fork migrations ran).
    pub fn new(pool: deadpool_postgres::Pool) -> Self {
        Self { pool }
    }

    async fn client(&self) -> Result<deadpool_postgres::Client, ConsoleStoreError> {
        self.pool.get().await.map_err(unavailable)
    }
}

/// Refuses a change that leaves no enabled system-admin. `excluding` is the
/// user being changed; `still_admin` whether it stays an enabled
/// system-admin.
async fn check_last_admin(
    tx: &deadpool_postgres::Transaction<'_>,
    excluding: &str,
    still_admin: bool,
) -> Result<(), ConsoleStoreError> {
    if still_admin {
        return Ok(());
    }
    tx.execute("SELECT pg_advisory_xact_lock($1)", &[&ADMIN_LOCK])
        .await
        .map_err(unavailable)?;
    let row = tx
        .query_one(
            "SELECT
               (SELECT COUNT(*) FROM hfs_console_users
                 WHERE role = 'system-admin' AND NOT disabled AND id <> $1),
               (SELECT COUNT(*) FROM hfs_console_users
                 WHERE id = $1 AND role = 'system-admin' AND NOT disabled)",
            &[&excluding],
        )
        .await
        .map_err(unavailable)?;
    let others: i64 = row.get(0);
    let was_admin: i64 = row.get(1);
    if was_admin > 0 && others == 0 {
        return Err(ConsoleStoreError::Forbidden(
            "the last enabled system-admin account cannot be disabled, demoted or deleted".into(),
        ));
    }
    Ok(())
}

#[async_trait]
impl ConsoleStore for PgConsoleStore {
    async fn settings(&self) -> Result<Option<(ConsoleAuthSettings, u64)>, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                "SELECT settings, revision FROM hfs_console_settings WHERE id = 1",
                &[],
            )
            .await
            .map_err(unavailable)?;
        match row {
            None => Ok(None),
            Some(row) => {
                let json: serde_json::Value = row.get(0);
                let settings = serde_json::from_value(json)
                    .map_err(|e| unavailable(format!("stored console settings: {e}")))?;
                Ok(Some((settings, row.get::<_, i64>(1) as u64)))
            }
        }
    }

    async fn save_settings(
        &self,
        settings: &ConsoleAuthSettings,
        expected_revision: u64,
        actor: &str,
    ) -> Result<u64, ConsoleStoreError> {
        let json = serde_json::to_value(settings).map_err(unavailable)?;
        let client = self.client().await?;
        if expected_revision == 0 {
            let row = client
                .query_opt(
                    "INSERT INTO hfs_console_settings (id, settings, revision, updated_by)
                     VALUES (1, $1, 1, $2)
                     ON CONFLICT (id) DO NOTHING
                     RETURNING revision",
                    &[&json, &actor],
                )
                .await
                .map_err(unavailable)?;
            if let Some(row) = row {
                return Ok(row.get::<_, i64>(0) as u64);
            }
        } else {
            let row = client
                .query_opt(
                    "UPDATE hfs_console_settings
                        SET settings = $1, revision = revision + 1, updated_at = NOW(),
                            updated_by = $2
                      WHERE id = 1 AND revision = $3
                      RETURNING revision",
                    &[&json, &actor, &(expected_revision as i64)],
                )
                .await
                .map_err(unavailable)?;
            if let Some(row) = row {
                return Ok(row.get::<_, i64>(0) as u64);
            }
        }
        let current = client
            .query_opt(
                "SELECT revision FROM hfs_console_settings WHERE id = 1",
                &[],
            )
            .await
            .map_err(unavailable)?
            .map(|r| r.get::<_, i64>(0) as u64)
            .unwrap_or(0);
        Err(ConsoleStoreError::Conflict { current })
    }

    async fn list_users(&self) -> Result<Vec<ConsoleUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let rows = client
            .query(
                &format!("SELECT {USER_COLUMNS} FROM hfs_console_users ORDER BY lower(username)"),
                &[],
            )
            .await
            .map_err(unavailable)?;
        rows.iter().map(user_from_row).collect()
    }

    async fn user_by_name(&self, username: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {USER_COLUMNS} FROM hfs_console_users WHERE lower(username) = lower($1)"
                ),
                &[&username],
            )
            .await
            .map_err(unavailable)?;
        row.as_ref().map(user_from_row).transpose()
    }

    async fn user_by_id(&self, id: &str) -> Result<Option<ConsoleUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                &format!("SELECT {USER_COLUMNS} FROM hfs_console_users WHERE id = $1"),
                &[&id],
            )
            .await
            .map_err(unavailable)?;
        row.as_ref().map(user_from_row).transpose()
    }

    async fn create_user(&self, user: ConsoleUser) -> Result<ConsoleUser, ConsoleStoreError> {
        let id = if user.id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            user.id.clone()
        };
        let client = self.client().await?;
        let row = client
            .query_one(
                &format!(
                    "INSERT INTO hfs_console_users
                       (id, username, display_name, email, role, password_hash, disabled,
                        must_change_password, revision)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1)
                     RETURNING {USER_COLUMNS}"
                ),
                &[
                    &id,
                    &user.username,
                    &user.display_name,
                    &user.email,
                    &user.role.as_str(),
                    &user.password_hash,
                    &user.disabled,
                    &user.must_change_password,
                ],
            )
            .await
            .map_err(|e| {
                if unique_violation(&e) {
                    ConsoleStoreError::DuplicateUsername(user.username.clone())
                } else {
                    unavailable(e)
                }
            })?;
        user_from_row(&row)
    }

    async fn update_user(
        &self,
        user: ConsoleUser,
        expected_revision: u64,
    ) -> Result<ConsoleUser, ConsoleStoreError> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(unavailable)?;
        let current = tx
            .query_opt(
                "SELECT revision FROM hfs_console_users WHERE id = $1 FOR UPDATE",
                &[&user.id],
            )
            .await
            .map_err(unavailable)?
            .map(|r| r.get::<_, i64>(0) as u64)
            .ok_or(ConsoleStoreError::NotFound)?;
        if current != expected_revision {
            return Err(ConsoleStoreError::Conflict { current });
        }
        check_last_admin(
            &tx,
            &user.id,
            user.role == SystemRole::SystemAdmin && !user.disabled,
        )
        .await?;
        let row = tx
            .query_one(
                &format!(
                    "UPDATE hfs_console_users SET
                        username = $2, display_name = $3, email = $4, role = $5,
                        password_hash = COALESCE($6, password_hash), disabled = $7,
                        must_change_password = $8, revision = revision + 1, updated_at = NOW()
                      WHERE id = $1
                      RETURNING {USER_COLUMNS}"
                ),
                &[
                    &user.id,
                    &user.username,
                    &user.display_name,
                    &user.email,
                    &user.role.as_str(),
                    &user.password_hash,
                    &user.disabled,
                    &user.must_change_password,
                ],
            )
            .await
            .map_err(|e| {
                if unique_violation(&e) {
                    ConsoleStoreError::DuplicateUsername(user.username.clone())
                } else {
                    unavailable(e)
                }
            })?;
        let updated = user_from_row(&row)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(updated)
    }

    async fn delete_user(&self, id: &str) -> Result<(), ConsoleStoreError> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(unavailable)?;
        let found = tx
            .query_opt(
                "SELECT username FROM hfs_console_users WHERE id = $1 FOR UPDATE",
                &[&id],
            )
            .await
            .map_err(unavailable)?;
        let Some(found) = found else {
            return Err(ConsoleStoreError::NotFound);
        };
        let username: String = found.get(0);
        check_last_admin(&tx, id, false).await?;
        tx.execute("DELETE FROM hfs_console_users WHERE id = $1", &[&id])
            .await
            .map_err(unavailable)?;
        // Bindings are keyed by subject, not user id: drop the account's.
        tx.execute(
            "DELETE FROM hfs_console_role_bindings WHERE subject = $1",
            &[&format!("local:{}", username.to_lowercase())],
        )
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }

    async fn record_login(&self, id: &str, at: DateTime<Utc>) -> Result<(), ConsoleStoreError> {
        let client = self.client().await?;
        // Not a revision bump: signing in is not an edit, and must not make
        // an admin's open edit form conflict.
        client
            .execute(
                "UPDATE hfs_console_users SET last_login_at = $2 WHERE id = $1",
                &[&id, &at],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn endpoint_roles(
        &self,
        subject: &str,
    ) -> Result<BTreeMap<String, ConsoleRole>, ConsoleStoreError> {
        let client = self.client().await?;
        let rows = client
            .query(
                "SELECT e.name, b.role FROM hfs_console_role_bindings b
                   JOIN hfs_endpoints e ON e.id = b.endpoint_id
                  WHERE b.subject = $1 AND b.source = 'manual' AND e.status <> 'deleted'",
                &[&subject],
            )
            .await
            .map_err(unavailable)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let role: String = r.get(1);
                ConsoleRole::parse(&role).map(|role| (r.get::<_, String>(0), role))
            })
            .collect())
    }

    async fn list_role_bindings(&self) -> Result<Vec<RoleBinding>, ConsoleStoreError> {
        let client = self.client().await?;
        let rows = client
            .query(
                "SELECT b.subject, e.name, b.role FROM hfs_console_role_bindings b
                   JOIN hfs_endpoints e ON e.id = b.endpoint_id
                  WHERE e.status <> 'deleted' AND b.source = 'manual'
                  ORDER BY b.subject, e.name",
                &[],
            )
            .await
            .map_err(unavailable)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                let role: String = r.get(2);
                ConsoleRole::parse(&role).map(|role| RoleBinding {
                    subject: r.get(0),
                    endpoint: r.get(1),
                    role,
                })
            })
            .collect())
    }

    async fn set_role_binding(
        &self,
        subject: &str,
        endpoint: &str,
        role: ConsoleRole,
        actor: &str,
    ) -> Result<(), ConsoleStoreError> {
        let client = self.client().await?;
        let n = client
            .execute(
                "INSERT INTO hfs_console_role_bindings
                        (subject, endpoint_id, role, source, created_by)
                 SELECT $1, id, $3, 'manual', $4 FROM hfs_endpoints
                  WHERE name = $2 AND status <> 'deleted'
                 ON CONFLICT (subject, endpoint_id, source) DO UPDATE SET role = EXCLUDED.role",
                &[&subject, &endpoint, &role.as_str(), &actor],
            )
            .await
            .map_err(unavailable)?;
        if n == 0 {
            return Err(ConsoleStoreError::NotFound);
        }
        Ok(())
    }

    async fn delete_role_binding(
        &self,
        subject: &str,
        endpoint: &str,
    ) -> Result<(), ConsoleStoreError> {
        let client = self.client().await?;
        let n = client
            .execute(
                "DELETE FROM hfs_console_role_bindings
                  WHERE subject = $1 AND source = 'manual'
                    AND endpoint_id IN (SELECT id FROM hfs_endpoints WHERE name = $2)",
                &[&subject, &endpoint],
            )
            .await
            .map_err(unavailable)?;
        if n == 0 {
            return Err(ConsoleStoreError::NotFound);
        }
        Ok(())
    }

    async fn list_oidc_users(&self) -> Result<Vec<OidcUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {OIDC_COLUMNS} FROM hfs_console_oidc_users
                      ORDER BY email_norm NULLS LAST, id"
                ),
                &[],
            )
            .await
            .map_err(unavailable)?;
        rows.iter().map(oidc_user_from_row).collect()
    }

    async fn oidc_user_by_id(&self, id: &str) -> Result<Option<OidcUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                &format!("SELECT {OIDC_COLUMNS} FROM hfs_console_oidc_users WHERE id = $1"),
                &[&id],
            )
            .await
            .map_err(unavailable)?;
        row.as_ref().map(oidc_user_from_row).transpose()
    }

    async fn oidc_user_by_subject(
        &self,
        issuer: &str,
        sub: &str,
    ) -> Result<Option<OidcUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {OIDC_COLUMNS} FROM hfs_console_oidc_users
                      WHERE issuer = $1 AND sub = $2"
                ),
                &[&issuer, &sub],
            )
            .await
            .map_err(unavailable)?;
        row.as_ref().map(oidc_user_from_row).transpose()
    }

    async fn oidc_users_by_email(
        &self,
        email_norm: &str,
    ) -> Result<Vec<OidcUser>, ConsoleStoreError> {
        let client = self.client().await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {OIDC_COLUMNS} FROM hfs_console_oidc_users
                      WHERE email_norm = $1 ORDER BY id"
                ),
                &[&email_norm],
            )
            .await
            .map_err(unavailable)?;
        rows.iter().map(oidc_user_from_row).collect()
    }

    async fn create_pending_oidc_user(
        &self,
        user: OidcUser,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let email = user.email.as_deref().map(str::trim).unwrap_or_default();
        if email_is_non_ascii(email) {
            return Err(ConsoleStoreError::Forbidden(
                "a pre-provisioned e-mail must be ASCII".into(),
            ));
        }
        let Some(norm) = normalize_email(email) else {
            return Err(ConsoleStoreError::Forbidden(
                "a pending OIDC user needs an e-mail".into(),
            ));
        };
        let Some(expires) = user.pending_expires_at else {
            return Err(ConsoleStoreError::Forbidden(
                "a pending OIDC user needs an expiry".into(),
            ));
        };
        let id = if user.id.is_empty() {
            uuid::Uuid::new_v4().to_string()
        } else {
            user.id.clone()
        };
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(unavailable)?;
        tx.execute("SELECT pg_advisory_xact_lock($1)", &[&OIDC_LOCK])
            .await
            .map_err(unavailable)?;
        // Under the lock: a verified linked entry, or a live pending one,
        // with this e-mail (two concurrent creates cannot both pass).
        let taken = tx
            .query_opt(
                "SELECT 1 FROM hfs_console_oidc_users
                  WHERE email_norm = $1
                    AND ((sub IS NOT NULL AND email_verified)
                         OR (sub IS NULL AND pending_expires_at > NOW()))
                  LIMIT 1",
                &[&norm],
            )
            .await
            .map_err(unavailable)?;
        if taken.is_some() {
            return Err(ConsoleStoreError::DuplicateEmail(email.to_string()));
        }
        let row = tx
            .query_one(
                &format!(
                    "INSERT INTO hfs_console_oidc_users
                       (id, email, email_norm, display_name, role, disabled,
                        pending_expires_at, created_by, revision)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1)
                     RETURNING {OIDC_COLUMNS}"
                ),
                &[
                    &id,
                    &email,
                    &norm,
                    &user.display_name,
                    &user.role.map(SystemRole::as_str),
                    &user.disabled,
                    &expires,
                    &user.created_by,
                ],
            )
            .await
            .map_err(unavailable)?;
        let created = oidc_user_from_row(&row)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(created)
    }

    async fn link_pending_oidc_user(
        &self,
        id: &str,
        identity: &OidcIdentity,
        at: DateTime<Utc>,
    ) -> Result<Option<OidcUser>, ConsoleStoreError> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(unavailable)?;
        tx.execute("SELECT pg_advisory_xact_lock($1)", &[&OIDC_LOCK])
            .await
            .map_err(unavailable)?;
        let taken = tx
            .query_opt(
                "SELECT 1 FROM hfs_console_oidc_users WHERE issuer = $1 AND sub = $2",
                &[&identity.issuer, &identity.sub],
            )
            .await
            .map_err(unavailable)?;
        if taken.is_some() {
            return Ok(None);
        }
        let email = identity.email.as_deref().map(str::trim);
        let norm = email.and_then(normalize_email);
        let row = tx
            .query_opt(
                &format!(
                    "UPDATE hfs_console_oidc_users SET
                        issuer = $2, sub = $3, email = $4, email_norm = $5,
                        email_verified = $6, display_name = COALESCE(display_name, $7),
                        pending_expires_at = NULL, first_login_at = $8, last_login_at = $8,
                        revision = revision + 1, updated_at = NOW()
                      WHERE id = $1 AND sub IS NULL AND NOT disabled AND pending_expires_at > $8
                      RETURNING {OIDC_COLUMNS}"
                ),
                &[
                    &id,
                    &identity.issuer,
                    &identity.sub,
                    &email,
                    &norm,
                    &identity.email_verified,
                    &identity.display_name,
                    &at,
                ],
            )
            .await;
        let row = match row {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(None),
            // A first sign-in of the same identity recorded it meanwhile.
            Err(e) if unique_violation(&e) => return Ok(None),
            Err(e) => return Err(unavailable(e)),
        };
        let linked = oidc_user_from_row(&row)?;
        move_bindings(
            &tx,
            &pending_subject(id),
            Some(&oidc_subject(&identity.issuer, &identity.sub)),
        )
        .await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(Some(linked))
    }

    async fn record_oidc_sign_in(
        &self,
        identity: &OidcIdentity,
        at: DateTime<Utc>,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let email = identity.email.as_deref().map(str::trim);
        let norm = email.and_then(normalize_email);
        let client = self.client().await?;
        let row = client
            .query_one(
                &format!(
                    "INSERT INTO hfs_console_oidc_users
                       (id, issuer, sub, email, email_norm, email_verified, display_name,
                        first_login_at, last_login_at, revision)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8, 1)
                     ON CONFLICT (issuer, sub) DO UPDATE SET
                        email = EXCLUDED.email, email_norm = EXCLUDED.email_norm,
                        email_verified = EXCLUDED.email_verified,
                        display_name = COALESCE(hfs_console_oidc_users.display_name,
                                                EXCLUDED.display_name),
                        last_login_at = EXCLUDED.last_login_at
                     RETURNING {OIDC_COLUMNS}"
                ),
                &[
                    &uuid::Uuid::new_v4().to_string(),
                    &identity.issuer,
                    &identity.sub,
                    &email,
                    &norm,
                    &identity.email_verified,
                    &identity.display_name,
                    &at,
                ],
            )
            .await
            .map_err(unavailable)?;
        oidc_user_from_row(&row)
    }

    async fn update_oidc_user(
        &self,
        user: OidcUser,
        expected_revision: u64,
    ) -> Result<OidcUser, ConsoleStoreError> {
        let client = self.client().await?;
        let row = client
            .query_opt(
                &format!(
                    "UPDATE hfs_console_oidc_users SET
                        role = $2, disabled = $3, display_name = $4,
                        revision = revision + 1, updated_at = NOW()
                      WHERE id = $1 AND revision = $5
                      RETURNING {OIDC_COLUMNS}"
                ),
                &[
                    &user.id,
                    &user.role.map(SystemRole::as_str),
                    &user.disabled,
                    &user.display_name,
                    &(expected_revision as i64),
                ],
            )
            .await
            .map_err(unavailable)?;
        if let Some(row) = row {
            return oidc_user_from_row(&row);
        }
        let current = client
            .query_opt(
                "SELECT revision FROM hfs_console_oidc_users WHERE id = $1",
                &[&user.id],
            )
            .await
            .map_err(unavailable)?
            .ok_or(ConsoleStoreError::NotFound)?;
        Err(ConsoleStoreError::Conflict {
            current: current.get::<_, i64>(0) as u64,
        })
    }

    async fn delete_oidc_user(&self, id: &str) -> Result<OidcUser, ConsoleStoreError> {
        let mut client = self.client().await?;
        let tx = client.transaction().await.map_err(unavailable)?;
        let row = tx
            .query_opt(
                &format!(
                    "DELETE FROM hfs_console_oidc_users WHERE id = $1 RETURNING {OIDC_COLUMNS}"
                ),
                &[&id],
            )
            .await
            .map_err(unavailable)?
            .ok_or(ConsoleStoreError::NotFound)?;
        let deleted = oidc_user_from_row(&row)?;
        move_bindings(&tx, &deleted.subject(), None).await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(deleted)
    }
}
