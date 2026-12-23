//! The console's OIDC user directory (user and permission phase 2): who
//! signed in through the identity provider, and the people a system-admin
//! pre-provisioned by e-mail before their first sign-in.
//!
//! # Sign-in ([`ConsoleAuth::admit_oidc`])
//!
//! 1. The entry linked to the token's `(iss, sub)` — the only key a sign-in
//!    is matched by once linked; never the e-mail — is used when there is
//!    one. A **disabled** entry is refused, whatever the identity provider
//!    says.
//! 2. Otherwise, a **pending** entry is linked (once) when *all* hold: the
//!    token's issuer is the configured console issuer, `email_verified` is
//!    `true`, the e-mail is ASCII and matches ignoring ASCII case after
//!    trimming, and exactly one enabled pending entry that has not expired
//!    matches. When pending entries match but one of these fails (wrong
//!    issuer, unverified e-mail, more than one match, all expired or
//!    disabled), or the e-mail has a non-ASCII character (lookalikes such
//!    as KELVIN SIGN fold onto ASCII addresses), nothing is linked: the
//!    refusal is audited and logged at `WARN`, and the sign-in continues as
//!    if there were no pending entry.
//! 3. Otherwise the role claim mapping (and the default role) decides; a
//!    person it admits gets an entry with no stored role.
//!
//! The effective system role is
//! [`effective_oidc_role`](helios_endpoints::console::effective_oidc_role):
//! the higher of the stored role and the claim mapping. Server assignments
//! come from stored role bindings only.

use std::time::Duration;

use chrono::Utc;
use helios_endpoints::console::{
    OidcIdentity, OidcUser, SystemRole, effective_oidc_role, email_is_non_ascii, normalize_email,
    pending_subject,
};

use super::{ConsoleAuditAction, ConsoleAuditEvent, ConsoleAuth, ConsoleError, clean, invalid};
use helios_endpoints::console::ConsoleStoreError;

/// Audit entity kind of directory entries.
const ENTITY: &str = "ConsoleOidcUser";

/// Outcome of [`ConsoleAuth::admit_oidc`].
#[derive(Debug, Clone, PartialEq)]
pub enum OidcAdmission {
    /// Signed in as `user` with `role`.
    Admitted {
        /// The directory entry (created or linked by this sign-in, or the
        /// existing one).
        user: OidcUser,
        /// Effective system role.
        role: SystemRole,
        /// Whether this sign-in linked a pending entry.
        linked: bool,
    },
    /// Refused: the entry is disabled.
    Disabled,
    /// Refused: no stored role and no role maps.
    NoRole,
}

/// A pending OIDC user a system-admin creates.
#[derive(Debug, Clone, Default)]
pub struct NewPendingOidcUser {
    /// E-mail the person's identity-provider account has (verified there).
    pub email: String,
    /// Display name.
    pub display_name: Option<String>,
    /// Stored system role (`None` = `user`: signed in, no endpoint until
    /// assigned to one).
    pub role: Option<SystemRole>,
    /// How long it stays linkable (`None` = `HFS_CONSOLE_OIDC_PENDING_DAYS`).
    pub expires_in: Option<Duration>,
}

/// Changes to a directory entry (fields left `None` keep their value).
#[derive(Debug, Clone, Default)]
pub struct OidcUserPatch {
    /// Stored system role (`Some(None)`: none stored, the identity
    /// provider's role mapping alone decides).
    pub role: Option<Option<SystemRole>>,
    /// Disabled.
    pub disabled: Option<bool>,
    /// Display name (`Some(None)` clears).
    pub display_name: Option<Option<String>>,
}

/// Whether the claims say the e-mail is verified: the boolean `true`, or
/// the string `"true"` some providers send. Anything else (absent
/// included) is unverified.
pub fn email_verified(claims: &serde_json::Value) -> bool {
    match claims.get("email_verified") {
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// Issuers compare without a trailing slash.
pub(crate) fn same_issuer(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

fn audit_subject(identity: &OidcIdentity) -> String {
    helios_endpoints::console::oidc_subject(&identity.issuer, &identity.sub)
}

/// The name the trail shows next to the subject (`Name (oidc:…)`): the
/// identity provider's display name, else the e-mail, else the subject
/// (which the trail then shows alone).
fn audit_display(identity: &OidcIdentity) -> String {
    identity
        .display_name
        .clone()
        .or_else(|| identity.email.clone())
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| audit_subject(identity))
}

impl ConsoleAuth {
    /// Decides an OIDC sign-in against the directory (module docs).
    /// `mapped` is what the role claim mapping gives the token
    /// ([`super::oidc::map_role`]); `configured_issuer` the console's OIDC
    /// issuer. A store failure is returned as is: the caller refuses (fail
    /// closed).
    pub async fn admit_oidc(
        &self,
        identity: &OidcIdentity,
        mapped: Option<SystemRole>,
        configured_issuer: &str,
    ) -> Result<OidcAdmission, ConsoleStoreError> {
        let now = Utc::now();
        if let Some(existing) = self
            .store
            .oidc_user_by_subject(&identity.issuer, &identity.sub)
            .await?
        {
            return self.admit_existing(identity, existing, mapped, false).await;
        }
        if let Some(pending) = self.linkable(identity, configured_issuer).await? {
            match self
                .store
                .link_pending_oidc_user(&pending.id, identity, now)
                .await?
            {
                Some(linked) => {
                    tracing::info!(
                        subject = %audit_subject(identity),
                        entry = %linked.id,
                        "console OIDC sign-in linked a pre-provisioned user"
                    );
                    self.audit(
                        ConsoleAuditEvent::new(
                            audit_subject(identity),
                            ConsoleAuditAction::Update,
                            "console OIDC user linked",
                        )
                        .display(audit_display(identity))
                        .via("oidc")
                        .entity(ENTITY, linked.id.clone())
                        .detail("email", linked.email.clone().unwrap_or_default())
                        .detail("from", pending_subject(&linked.id)),
                    )
                    .await;
                    return self.admit_existing(identity, linked, mapped, true).await;
                }
                None => {
                    // Linked, expired or deleted meanwhile: a concurrent
                    // sign-in of the same identity may have recorded it.
                    if let Some(existing) = self
                        .store
                        .oidc_user_by_subject(&identity.issuer, &identity.sub)
                        .await?
                    {
                        return self.admit_existing(identity, existing, mapped, false).await;
                    }
                }
            }
        }
        // The role claim mapping alone decides.
        if mapped.is_none() {
            return Ok(OidcAdmission::NoRole);
        }
        let user = self.store.record_oidc_sign_in(identity, now).await?;
        // `record` returns an existing entry when a concurrent sign-in or
        // an admin created one meanwhile: its flags count.
        if user.disabled {
            return Ok(OidcAdmission::Disabled);
        }
        match effective_oidc_role(user.role, mapped) {
            Some(role) => Ok(OidcAdmission::Admitted {
                user,
                role,
                linked: false,
            }),
            None => Ok(OidcAdmission::NoRole),
        }
    }

    async fn admit_existing(
        &self,
        identity: &OidcIdentity,
        existing: OidcUser,
        mapped: Option<SystemRole>,
        linked: bool,
    ) -> Result<OidcAdmission, ConsoleStoreError> {
        if existing.disabled {
            return Ok(OidcAdmission::Disabled);
        }
        let Some(role) = effective_oidc_role(existing.role, mapped) else {
            return Ok(OidcAdmission::NoRole);
        };
        let user = if linked {
            existing
        } else {
            self.store.record_oidc_sign_in(identity, Utc::now()).await?
        };
        if user.disabled {
            return Ok(OidcAdmission::Disabled);
        }
        Ok(OidcAdmission::Admitted { user, role, linked })
    }

    /// The one pending entry this identity may link, else `None`. When
    /// pending entries match the e-mail but a rule fails, the refusal is
    /// audited and logged (module docs).
    async fn linkable(
        &self,
        identity: &OidcIdentity,
        configured_issuer: &str,
    ) -> Result<Option<OidcUser>, ConsoleStoreError> {
        if let Some(raw) = identity.email.as_deref().filter(|e| email_is_non_ascii(e)) {
            // Never matched (lookalikes fold onto ASCII addresses): refused
            // whatever is pre-provisioned, and said so.
            let reason = "the e-mail contains non-ASCII characters";
            tracing::warn!(
                subject = %audit_subject(identity),
                email = %raw,
                reason,
                "console OIDC sign-in: pre-provisioned user not linked; the role mapping decides"
            );
            self.audit(
                ConsoleAuditEvent::new(
                    audit_subject(identity),
                    ConsoleAuditAction::Execute,
                    "console OIDC user not linked",
                )
                .display(audit_display(identity))
                .via("oidc")
                .failed()
                .detail("reason", reason)
                .detail("email", raw.trim())
                .detail("matches", "0"),
            )
            .await;
            return Ok(None);
        }
        let Some(email) = identity.email.as_deref().and_then(normalize_email) else {
            return Ok(None);
        };
        let now = Utc::now();
        let pending: Vec<OidcUser> = self
            .store
            .oidc_users_by_email(&email)
            .await?
            .into_iter()
            .filter(OidcUser::is_pending)
            .collect();
        if pending.is_empty() {
            return Ok(None);
        }
        let unexpired: Vec<&OidcUser> = pending.iter().filter(|u| !u.is_expired(now)).collect();
        // A disabled pending entry is never linked.
        let live: Vec<&OidcUser> = unexpired.iter().copied().filter(|u| !u.disabled).collect();
        let refusal = if !same_issuer(&identity.issuer, configured_issuer) {
            Some("the token's issuer is not the configured console issuer")
        } else if !identity.email_verified {
            Some("the identity provider did not verify the e-mail")
        } else if unexpired.is_empty() {
            Some("the pre-provisioned entry expired")
        } else if live.is_empty() {
            Some("the pre-provisioned entry is disabled")
        } else if live.len() > 1 {
            Some("more than one pre-provisioned entry matches the e-mail")
        } else {
            None
        };
        let Some(reason) = refusal else {
            return Ok(live.first().map(|u| (*u).clone()));
        };
        tracing::warn!(
            subject = %audit_subject(identity),
            email = %email,
            matches = pending.len(),
            reason,
            "console OIDC sign-in: pre-provisioned user not linked; the role mapping decides"
        );
        let mut event = ConsoleAuditEvent::new(
            audit_subject(identity),
            ConsoleAuditAction::Execute,
            "console OIDC user not linked",
        )
        .display(audit_display(identity))
        .via("oidc")
        .failed()
        .detail("reason", reason)
        .detail("email", email)
        .detail("matches", pending.len().to_string());
        if let [only] = pending.as_slice() {
            event = event.entity(ENTITY, only.id.clone());
        }
        self.audit(event).await;
        Ok(None)
    }

    // ------------------------------------------------------- management

    /// Every directory entry (linked and pending).
    pub async fn list_oidc_users(&self) -> Result<Vec<OidcUser>, ConsoleError> {
        Ok(self.store.list_oidc_users().await?)
    }

    /// Creates a pending OIDC user. `409` when the e-mail already belongs
    /// to a linked entry, or to a pending one that has not expired.
    pub async fn create_pending_oidc_user(
        &self,
        actor: &str,
        new: NewPendingOidcUser,
    ) -> Result<OidcUser, ConsoleError> {
        let email = new.email.trim().to_string();
        if email_is_non_ascii(&email) {
            // Lookalike characters fold onto other addresses: refused, and
            // audited as a refusal.
            tracing::warn!(actor, email = %email, "console OIDC pre-provisioning refused: non-ASCII e-mail");
            self.audit(
                ConsoleAuditEvent::new(
                    actor,
                    ConsoleAuditAction::Create,
                    "console OIDC user pre-provisioning refused",
                )
                .failed()
                .detail("reason", "the e-mail contains non-ASCII characters")
                .detail("email", email.clone()),
            )
            .await;
            return Err(invalid(
                "email",
                "the e-mail must contain ASCII characters only",
            ));
        }
        let Some(_norm) = normalize_email(&email) else {
            return Err(invalid("email", "an e-mail address is required"));
        };
        let valid = email.len() <= 254
            && !email.chars().any(char::is_whitespace)
            && email
                .split_once('@')
                .is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.contains('@'));
        if !valid {
            return Err(invalid("email", "not an e-mail address"));
        }
        let now = Utc::now();
        // A verified linked e-mail or a live pending entry → the store
        // refuses (DuplicateEmail), atomically with the insert.
        let ttl = new.expires_in.unwrap_or(self.options.oidc_pending_ttl);
        let expires =
            now + chrono::Duration::from_std(ttl).unwrap_or_else(|_| chrono::Duration::days(30));
        let created = self
            .store
            .create_pending_oidc_user(OidcUser {
                id: String::new(),
                issuer: None,
                sub: None,
                email: Some(email),
                email_verified: false,
                display_name: clean(new.display_name),
                role: Some(new.role.unwrap_or(SystemRole::User)),
                disabled: false,
                pending_expires_at: Some(expires),
                first_login_at: None,
                last_login_at: None,
                created_by: Some(actor.to_string()),
                revision: 0,
                created_at: now,
                updated_at: now,
            })
            .await?;
        tracing::info!(
            actor,
            entry = %created.id,
            role = created.role.map(SystemRole::as_str),
            "console OIDC user pre-provisioned"
        );
        self.audit(
            ConsoleAuditEvent::new(
                actor,
                ConsoleAuditAction::Create,
                "console OIDC user pre-provisioned",
            )
            .entity(ENTITY, created.id.clone())
            .detail("email", created.email.clone().unwrap_or_default())
            .detail("role", created.role.map(SystemRole::as_str).unwrap_or(""))
            .detail(
                "expires",
                created
                    .pending_expires_at
                    .map(|t| t.to_rfc3339())
                    .unwrap_or_default(),
            ),
        )
        .await;
        Ok(created)
    }

    /// Changes an entry's stored role, disabled flag or display name (CAS).
    /// Disabling ends its sessions now; a role change reaches them within
    /// the recheck interval.
    pub async fn update_oidc_user(
        &self,
        actor: &str,
        id: &str,
        patch: OidcUserPatch,
        expected_revision: u64,
    ) -> Result<OidcUser, ConsoleError> {
        let mut user = self
            .store
            .oidc_user_by_id(id)
            .await?
            .ok_or(ConsoleError::NotFound)?;
        let was_disabled = user.disabled;
        if let Some(r) = patch.role {
            user.role = r;
        }
        if let Some(d) = patch.disabled {
            user.disabled = d;
        }
        if let Some(n) = patch.display_name {
            user.display_name = clean(n);
        }
        let updated = self.store.update_oidc_user(user, expected_revision).await?;
        let subject = updated.subject();
        if updated.disabled {
            self.end_sessions_of(&subject).await;
        } else {
            self.invalidate_subject(&subject);
        }
        let what = match (was_disabled, updated.disabled) {
            (false, true) => "console OIDC user disabled",
            (true, false) => "console OIDC user enabled",
            _ => "console OIDC user updated",
        };
        tracing::info!(actor, %subject, role = updated.role.map(SystemRole::as_str), disabled = updated.disabled, "{what}");
        self.audit(
            ConsoleAuditEvent::new(actor, ConsoleAuditAction::Update, what)
                .entity(ENTITY, updated.id.clone())
                .detail("subject", subject)
                .detail("role", updated.role.map(SystemRole::as_str).unwrap_or(""))
                .detail("disabled", updated.disabled.to_string())
                .detail("revision", updated.revision.to_string()),
        )
        .await;
        Ok(updated)
    }

    /// Hard-deletes an entry and its role bindings, and ends its sessions.
    /// A person deleted while linked who signs in again starts over as a
    /// new entry (no stored role, no assignments).
    pub async fn delete_oidc_user(&self, actor: &str, id: &str) -> Result<OidcUser, ConsoleError> {
        let deleted = self.store.delete_oidc_user(id).await?;
        let subject = deleted.subject();
        self.end_sessions_of(&subject).await;
        tracing::info!(actor, %subject, "console OIDC user deleted");
        self.audit(
            ConsoleAuditEvent::new(
                actor,
                ConsoleAuditAction::Delete,
                "console OIDC user deleted",
            )
            .entity(ENTITY, deleted.id.clone())
            .detail("subject", subject)
            .detail("email", deleted.email.clone().unwrap_or_default()),
        )
        .await;
        Ok(deleted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_verified_reads_booleans_and_the_string_form_only() {
        let v = |x: serde_json::Value| email_verified(&serde_json::json!({ "email_verified": x }));
        assert!(v(true.into()));
        assert!(v("true".into()));
        assert!(v("TRUE".into()));
        assert!(!v(false.into()));
        assert!(!v("false".into()));
        assert!(!v("yes".into()));
        assert!(!v(1.into()));
        assert!(!email_verified(&serde_json::json!({})));
        assert!(!email_verified(&serde_json::Value::Null));
    }

    #[test]
    fn issuers_compare_without_a_trailing_slash() {
        assert!(same_issuer("https://idp/realms/r/", "https://idp/realms/r"));
        assert!(!same_issuer("https://idp/realms/r", "https://idp/realms/s"));
    }
}
