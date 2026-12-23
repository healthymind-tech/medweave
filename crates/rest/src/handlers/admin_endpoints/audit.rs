//! Audit of endpoint administration.
//!
//! Every write of the endpoint admin API is recorded as an `AuditEvent` in
//! the administration trail's own tenant, [`helios_audit::ADMIN_AUDIT_TENANT`]
//! (no endpoint serves it, so endpoint viewers cannot read hidden endpoints'
//! names, ids or accounts from it): `entity.what` = `Endpoint/{name}`,
//! the agent is the [`Actor`] (subject, display, how it authenticated), and
//! details carry the revision and change. Successful writes are recorded by
//! the handlers (they know the revision); refused writes (`4xx`/`5xx`) are
//! recorded by the authorization middleware with the method and path.
//!
//! Without an audit sink the event is logged at `info` instead.

use std::sync::Arc;

use helios_audit::{AuditAction, AuditEventBuilder, AuditSink};
use helios_endpoints::Actor;

/// Where admin events go.
#[derive(Clone)]
pub struct AdminAudit {
    sink: Option<Arc<dyn AuditSink>>,
    source: String,
    tenant: String,
}

impl std::fmt::Debug for AdminAudit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminAudit")
            .field("sink", &self.sink.as_ref().map(|s| s.name().to_string()))
            .field("source", &self.source)
            .field("tenant", &self.tenant)
            .finish()
    }
}

/// One admin event.
#[derive(Debug, Clone)]
pub struct AdminEvent<'a> {
    /// FHIR audit action.
    pub action: AuditAction,
    /// `0` success, `4` minor failure (refused), `8` serious failure.
    pub outcome: &'static str,
    /// Endpoint name, when the event is about one.
    pub endpoint: Option<&'a str>,
    /// Description (`outcomeDesc`).
    pub description: String,
    /// Extra `entity.detail` pairs.
    pub details: Vec<(&'static str, String)>,
}

/// The "Who" an administration-trail event shows: the display `name`, which
/// the actor (or its identity provider) controls, always followed by the
/// stable `subject` — `Name (local:alice)`, `Name (oidc:{iss}|{sub})` —
/// so nobody can pass for another account by picking its name. The subject
/// alone when there is no name (or the name is the subject); never empty.
pub fn who_label(name: Option<&str>, subject: &str) -> String {
    let subject = subject.trim();
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    match (name, subject.is_empty()) {
        (Some(n), false) if n != subject => format!("{n} ({subject})"),
        (Some(n), _) => n.to_string(),
        (None, false) => subject.to_string(),
        (None, true) => "unknown".to_string(),
    }
}

/// [`who_label`] of an [`Actor`] (`agent.name` and `agent.who.display`).
pub fn actor_name(actor: &Actor) -> String {
    who_label(actor.display.as_deref(), &actor.subject)
}

/// The `via` of a bearer caller acting through OAuth client `client`:
/// `bearer;client={client}`. [`AdminAudit`] records the client as its own
/// `client` detail (the actor is the token's user, never the client, which
/// many users may share).
pub fn bearer_via(client: Option<&str>) -> String {
    match client.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!("bearer;client={c}"),
        None => "bearer".to_string(),
    }
}

/// `(via, client)` of an actor's `via` (see [`bearer_via`]).
fn split_via(via: &str) -> (&str, Option<&str>) {
    match via.split_once(";client=") {
        Some((v, c)) => (v, Some(c)),
        None => (via, None),
    }
}

impl AdminAudit {
    /// Events into `sink` (or the log), stamped with `source` as observer, in
    /// [`helios_audit::ADMIN_AUDIT_TENANT`]. `_default_tenant` is no longer
    /// used: admin events used to land in the default tenant, where every
    /// viewer of the default endpoint could read them.
    pub fn new(
        sink: Option<Arc<dyn AuditSink>>,
        source: impl Into<String>,
        _default_tenant: impl Into<String>,
    ) -> Self {
        Self {
            sink,
            source: source.into(),
            tenant: helios_audit::ADMIN_AUDIT_TENANT.to_string(),
        }
    }

    /// Records `event` by `actor`.
    pub async fn record(&self, actor: &Actor, event: AdminEvent<'_>) {
        let mut b = AuditEventBuilder::new(self.source.clone())
            .action(event.action)
            .outcome(event.outcome)
            .outcome_desc(event.description.clone())
            // DICOM "Application Activity" (the package manager's admin
            // events use it too).
            .event_code(helios_audit::balp::event_codes::APPLICATION_ACTIVITY)
            .agent(&actor.subject, Some(actor_name(actor)), true)
            .agent_display(actor_name(actor), None);
        let (via, client) = split_via(&actor.via);
        b = b.detail("via", via.to_string());
        if let Some(c) = client {
            b = b.detail("client", c.to_string());
        }
        if let Some(name) = event.endpoint {
            b = b.resource("Endpoint", name);
        }
        for (k, v) in &event.details {
            b = b.detail(k, v.clone());
        }
        let built = b.tenant(self.tenant.clone()).build();
        match &self.sink {
            Some(sink) => sink.record_in(Some(&self.tenant), built).await,
            None => tracing::info!(
                actor = %actor.subject,
                endpoint = event.endpoint.unwrap_or(""),
                outcome = event.outcome,
                "endpoint admin: {}",
                event.description
            ),
        }
    }
}

/// A purge of an endpoint's tenant data (endpoint delete with data, or
/// leftover data of a deleted endpoint).
#[derive(Debug, Clone)]
pub struct PurgeEvent<'a> {
    /// `0` success, `8` failed.
    pub outcome: &'static str,
    /// The endpoint the data belonged to.
    pub endpoint: Option<&'a str>,
    /// The tenant purged.
    pub tenant: &'a str,
    /// Current resources removed (`0` when the purge failed).
    pub removed: u64,
    /// Description (`outcomeDesc`).
    pub description: String,
}

impl AdminAudit {
    /// Records a tenant purge by `actor`: ISO 21089 `destroy` (the code the
    /// storage purge events use), action `D`, entity `Endpoint/{name}`, the
    /// tenant and count as details. In the administration trail like every
    /// admin event: the purged tenant's own audit trail is gone with it.
    pub async fn record_purge(&self, actor: &Actor, event: PurgeEvent<'_>) {
        let mut b = AuditEventBuilder::new(self.source.clone())
            .event_code(helios_audit::balp::event_codes::DESTROY)
            .action(AuditAction::Delete)
            .outcome(event.outcome)
            .outcome_desc(event.description.clone())
            .agent(&actor.subject, Some(actor_name(actor)), true)
            .agent_display(actor_name(actor), None)
            .detail("via", split_via(&actor.via).0.to_string())
            .detail("audit-operation", "purge")
            .detail("tenant", event.tenant.to_string())
            .detail("count", event.removed.to_string());
        if let Some(name) = event.endpoint {
            b = b.resource("Endpoint", name);
        }
        if let Some(c) = split_via(&actor.via).1 {
            b = b.detail("client", c.to_string());
        }
        let built = b.tenant(self.tenant.clone()).build();
        match &self.sink {
            Some(sink) => sink.record_in(Some(&self.tenant), built).await,
            None => tracing::info!(
                actor = %actor.subject,
                endpoint = event.endpoint.unwrap_or(""),
                tenant = event.tenant,
                outcome = event.outcome,
                "endpoint admin: {}",
                event.description
            ),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use async_trait::async_trait;
    use helios_audit::AuditEvent;
    use std::sync::Mutex;

    /// Keeps every event with its tenant.
    #[derive(Default)]
    pub struct CaptureSink(pub Mutex<Vec<(Option<String>, serde_json::Value)>>);

    #[async_trait]
    impl AuditSink for CaptureSink {
        async fn record(&self, event: AuditEvent) {
            self.record_in(None, event).await;
        }
        async fn record_in(&self, tenant: Option<&str>, event: AuditEvent) {
            self.0.lock().unwrap().push((
                tenant.map(str::to_string),
                serde_json::to_value(&event).unwrap(),
            ));
        }
        async fn flush(&self) {}
        fn name(&self) -> &str {
            "capture"
        }
    }

    /// The trail's "Who" always carries the stable subject next to the
    /// name the actor controls, and a bearer caller's OAuth client is a
    /// detail of its own, not the actor.
    #[tokio::test]
    async fn who_carries_the_subject_and_the_client_is_a_detail() {
        assert_eq!(
            who_label(Some("Alice"), "local:alice"),
            "Alice (local:alice)"
        );
        assert_eq!(
            who_label(Some("admin"), "oidc:https://idp|42"),
            "admin (oidc:https://idp|42)"
        );
        assert_eq!(who_label(Some("local:bob"), "local:bob"), "local:bob");
        assert_eq!(who_label(None, "admin"), "admin");
        assert_eq!(who_label(Some("  "), ""), "unknown");

        let sink = Arc::new(CaptureSink::default());
        let audit = AdminAudit::new(Some(sink.clone()), "Device/hfs", "default");
        let actor = Actor {
            subject: "token:https://idp|svc".into(),
            display: Some("alice".into()),
            via: bearer_via(Some("ops-client")),
        };
        audit
            .record(
                &actor,
                AdminEvent {
                    action: AuditAction::Update,
                    outcome: "0",
                    endpoint: Some("lab"),
                    description: "updated".into(),
                    details: vec![],
                },
            )
            .await;
        let events = sink.0.lock().unwrap();
        let v = &events[0].1;
        assert_eq!(
            v["agent"][0]["who"]["display"], "alice (token:https://idp|svc)",
            "{v}"
        );
        let details = v["entity"][0]["detail"].as_array().unwrap();
        let detail = |k: &str| {
            details
                .iter()
                .find(|d| d["type"] == k)
                .and_then(|d| d["valueString"].as_str())
                .map(str::to_string)
        };
        assert_eq!(detail("via").as_deref(), Some("bearer"), "{v}");
        assert_eq!(detail("client").as_deref(), Some("ops-client"), "{v}");
    }

    #[tokio::test]
    async fn events_go_to_the_admin_audit_tenant_with_the_endpoint_entity() {
        let sink = Arc::new(CaptureSink::default());
        let audit = AdminAudit::new(Some(sink.clone()), "Device/hfs", "default");
        assert!(format!("{audit:?}").contains("capture"));
        let actor = Actor {
            subject: "admin".into(),
            display: Some("root".into()),
            via: "admin-password".into(),
        };
        audit
            .record(
                &actor,
                AdminEvent {
                    action: AuditAction::Update,
                    outcome: "0",
                    endpoint: Some("twcore"),
                    description: "updated".into(),
                    details: vec![("revision", "2".into())],
                },
            )
            .await;
        {
            let events = sink.0.lock().unwrap();
            assert_eq!(events.len(), 1);
            // Never the default tenant: its viewers must not read it.
            assert_eq!(
                events[0].0.as_deref(),
                Some(helios_audit::ADMIN_AUDIT_TENANT)
            );
            let text = events[0].1.to_string();
            assert!(text.contains("Endpoint/twcore"), "{text}");
            assert!(text.contains("revision"));
            assert!(text.contains("admin-password"));
        }
        // No sink: logged, no panic.
        AdminAudit::new(None, "Device/hfs", "default")
            .record(
                &actor,
                AdminEvent {
                    action: AuditAction::Delete,
                    outcome: "4",
                    endpoint: None,
                    description: "x".into(),
                    details: vec![],
                },
            )
            .await;
    }
}
