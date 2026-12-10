//! Fluent builder for FHIR `AuditEvent` resources.
//!
//! Uses the typed `crate::fhir_model::AuditEvent` struct with convenience
//! helpers from [`crate::helpers`] and BALP profile selection from
//! [`crate::balp`].

use crate::fhir_model::{AuditEvent, AuditEventAgent, AuditEventEntity, AuditEventSource, Meta};

use crate::agent::AuditAgent;
use crate::balp::{self, AuditAction, code_systems};
use crate::helpers::*;
use crate::limits;

/// Builder for constructing BALP-compliant `AuditEvent` resources.
///
/// # Example
///
/// ```rust,ignore
/// let event = AuditEventBuilder::new("Device/hfs")
///     .action(AuditAction::Read)
///     .outcome("0")
///     .resource("Patient", "123")
///     .patient("Patient/123")
///     .agent("Practitioner/dr-smith", None, true)
///     .build();
/// ```
pub struct AuditEventBuilder {
    action: Option<AuditAction>,
    outcome: Option<String>,
    outcome_desc: Option<String>,
    resource_type: Option<String>,
    resource_id: Option<String>,
    patient_reference: Option<String>,
    agent: Option<AuditAgent>,
    agent_name: Option<String>,
    agent_requestor: bool,
    source_observer: String,
    query_string: Option<String>,
    entity_details: Vec<(String, String)>,
    extra_entities: Vec<AuditEventEntity>,
    event_type_system: Option<String>,
    event_type_code: Option<String>,
    event_type_display: Option<String>,
    subtype_override: Option<(String, String, Option<String>)>,
    agent_display: Option<String>,
    secondary_agents: Vec<(AuditAgent, Option<String>)>,
    agent_address: Option<String>,
    tenant: Option<String>,
}

impl AuditEventBuilder {
    /// Create a new builder with the given source observer reference.
    pub fn new(source_observer: impl Into<String>) -> Self {
        Self {
            action: None,
            outcome: None,
            outcome_desc: None,
            resource_type: None,
            resource_id: None,
            patient_reference: None,
            agent: None,
            agent_name: None,
            agent_requestor: true,
            source_observer: source_observer.into(),
            query_string: None,
            entity_details: Vec::new(),
            extra_entities: Vec::new(),
            event_type_system: None,
            event_type_code: None,
            event_type_display: None,
            subtype_override: None,
            agent_display: None,
            secondary_agents: Vec::new(),
            agent_address: None,
            tenant: None,
        }
    }

    /// Set the FHIR audit action.
    pub fn action(mut self, action: AuditAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Set the outcome code (`"0"` = success, `"4"` = minor failure,
    /// `"8"` = serious failure, `"12"` = major failure).
    pub fn outcome(mut self, outcome: &str) -> Self {
        self.outcome = Some(outcome.to_string());
        self
    }

    /// Set a human-readable outcome description.
    ///
    /// A description over [`limits::MAX_VALUE_BYTES`] is truncated.
    pub fn outcome_desc(mut self, desc: impl Into<String>) -> Self {
        self.outcome_desc = Some(limits::cap_value(desc.into()));
        self
    }

    /// Set the FHIR resource being acted on.
    pub fn resource(mut self, resource_type: &str, resource_id: &str) -> Self {
        self.resource_type = Some(resource_type.to_string());
        self.resource_id = Some(resource_id.to_string());
        self
    }

    /// Set the patient reference (e.g. `"Patient/123"`).
    pub fn patient(mut self, patient_ref: impl Into<String>) -> Self {
        self.patient_reference = Some(patient_ref.into());
        self
    }

    /// Set the agent (who performed the action) from a single string.
    ///
    /// A literal reference (`Practitioner/123`, an absolute URL) is recorded
    /// as `who.reference`; anything else, such as a bare token `sub`, as
    /// `who.identifier`. See [`AuditAgent::from_who`].
    pub fn agent(self, who: &str, name: Option<String>, requestor: bool) -> Self {
        let mut builder = self.agent_identity(AuditAgent::from_who(who));
        builder.agent_name = name;
        builder.agent_requestor = requestor;
        builder
    }

    /// Set the requesting agent from a full identity (#1515).
    pub fn agent_identity(mut self, agent: AuditAgent) -> Self {
        self.agent = Some(agent);
        self.agent_requestor = true;
        self
    }

    /// Tag the event with the tenant it describes (#1515).
    ///
    /// The database sink stores every event in the reserved system tenant, so
    /// the originating tenant is carried as a `meta.tag` in the
    /// [`code_systems::HFS_TENANT`] system, searchable with `_tag`. An empty id
    /// leaves the event untagged.
    pub fn tenant(mut self, tenant_id: impl Into<String>) -> Self {
        let tenant_id = tenant_id.into();
        self.tenant = (!tenant_id.is_empty()).then_some(tenant_id);
        self
    }

    /// Set the query string for search operations.
    pub fn query(mut self, query_string: impl Into<String>) -> Self {
        self.query_string = Some(query_string.into());
        self
    }

    /// Add a key-value detail to the primary resource entity.
    ///
    /// Details are serialized as `AuditEventEntityDetail` items. If no
    /// resource entity is set, a standalone entity is created to carry them.
    /// A name or value over [`limits::MAX_VALUE_BYTES`] is truncated.
    pub fn detail(mut self, name: &str, value: impl Into<String>) -> Self {
        self.entity_details.push((
            limits::cap_value(name.to_string()),
            limits::cap_value(value.into()),
        ));
        self
    }

    /// Add a pre-built entity beyond the standard resource and patient pair.
    pub fn entity(mut self, entity: AuditEventEntity) -> Self {
        self.extra_entities.push(entity);
        self
    }

    /// Override the event type coding (default: `audit-event-type` / `rest`).
    pub fn event_type(mut self, system: &str, code: &str) -> Self {
        self.event_type_system = Some(system.to_string());
        self.event_type_code = Some(code.to_string());
        self.event_type_display = None;
        self
    }

    /// Set the event type to one of the [`balp::event_codes`], with its
    /// display.
    pub fn event_code(mut self, c: balp::EventCode) -> Self {
        self.event_type_system = Some(c.system.to_string());
        self.event_type_code = Some(c.code.to_string());
        self.event_type_display = Some(c.display.to_string());
        self
    }

    /// Set the subtype to one of the [`balp::event_codes`], with its display.
    pub fn subtype_code(mut self, c: balp::EventCode) -> Self {
        self.subtype_override = Some((
            c.system.to_string(),
            c.code.to_string(),
            Some(c.display.to_string()),
        ));
        self
    }

    /// Add a participating agent besides the requestor (`requestor =
    /// false`), such as the server component that carried the action out
    /// for a user (`Device/hfs-package-manager`). `who` is classified like
    /// [`Self::agent`]: only a literal reference becomes `who.reference`.
    pub fn secondary_agent(mut self, who: &str, name: Option<String>) -> Self {
        self.secondary_agents
            .push((AuditAgent::from_who(who), name));
        self
    }

    /// Override the subtype coding (default: the restful-interaction code of
    /// the action).
    pub fn subtype(mut self, system: &str, code: &str) -> Self {
        self.subtype_override = Some((system.to_string(), code.to_string(), None));
        self
    }

    /// Name the agent by display text (an actor without a FHIR reference,
    /// such as `admin` or a client address) and, optionally, its network
    /// address.
    pub fn agent_display(mut self, display: impl Into<String>, address: Option<String>) -> Self {
        self.agent_display = Some(display.into());
        self.agent_address = address;
        self
    }

    /// Build the typed `AuditEvent`.
    pub fn build(self) -> AuditEvent {
        let has_patient = self.patient_reference.is_some();
        let audit_action = self.action.unwrap_or(AuditAction::Read);
        // The BALP REST profiles fix `type` to `audit-event-type#rest`: an
        // application-activity, export or purge event must not claim one.
        let is_rest = match (&self.event_type_system, &self.event_type_code) {
            (None, None) => true,
            (system, code) => {
                system.as_deref().unwrap_or(code_systems::AUDIT_EVENT_TYPE)
                    == code_systems::AUDIT_EVENT_TYPE
                    && code.as_deref().unwrap_or("rest") == "rest"
            }
        };
        let profile_url = if is_rest {
            balp::select_profile(audit_action, has_patient)
        } else {
            None
        };

        // Build entity details from accumulated (name, value) pairs
        let details = if self.entity_details.is_empty() {
            None
        } else {
            Some(
                self.entity_details
                    .iter()
                    .map(|(n, v)| entity_detail(n, v))
                    .collect(),
            )
        };

        // Entities
        let mut entities = Vec::new();

        // Entity: the FHIR resource being acted on
        if let (Some(rt), Some(rid)) = (&self.resource_type, &self.resource_id)
            && !rid.is_empty()
        {
            entities.push(AuditEventEntity {
                what: Some(reference(&format!("{rt}/{rid}"))),
                r#type: Some(coding(code_systems::AUDIT_ENTITY_TYPE, "2")),
                detail: details.clone(),
                ..Default::default()
            });
        }

        // If there are details but no resource entity, create a standalone entity
        if entities.is_empty() && details.is_some() {
            entities.push(AuditEventEntity {
                detail: details,
                ..Default::default()
            });
        }

        // Entity: patient (if resolved)
        if let Some(ref patient_ref) = self.patient_reference {
            entities.push(AuditEventEntity {
                what: Some(reference(patient_ref)),
                r#type: Some(coding(code_systems::AUDIT_ENTITY_TYPE, "1")),
                role: Some(coding(code_systems::OBJECT_ROLE, "1")),
                ..Default::default()
            });
        }

        // Extra entities added via entity()
        entities.extend(self.extra_entities);

        // Build the subtype coding (maps action code to restful-interaction)
        let subtype_override = self.subtype_override.clone();
        let subtype = self.action.map(|a| {
            let interaction = match a {
                AuditAction::Create => "create",
                AuditAction::Read => "read",
                AuditAction::Update => "update",
                AuditAction::Delete => "delete",
                AuditAction::Query => "search",
                // FHIR restful-interaction does not define "execute"; use "operation"
                // for non-CRUD execution semantics.
                AuditAction::Execute => "operation",
            };
            vec![coding(code_systems::RESTFUL_INTERACTION, interaction)]
        });
        let subtype = match subtype_override {
            Some((system, code, None)) => Some(vec![coding(&system, &code)]),
            Some((system, code, Some(display))) => {
                Some(vec![coding_display(&system, &code, &display)])
            }
            None => subtype,
        };

        // Event type: use override if set, otherwise default to "rest"
        let type_system = self
            .event_type_system
            .as_deref()
            .unwrap_or(code_systems::AUDIT_EVENT_TYPE);
        let type_code = self.event_type_code.as_deref().unwrap_or("rest");
        let event_type = match &self.event_type_display {
            Some(display) => coding_display(type_system, type_code, display),
            None => coding(type_system, type_code),
        };
        // `source.observer` is a Reference too: a configured observer that is
        // not a literal reference (`HFS_AUDIT_SOURCE_OBSERVER=hfs-prod`) is
        // recorded as an identifier, never as `observer.reference`.
        let observer = crate::agent::who_reference(&self.source_observer);
        let secondary: Vec<AuditEventAgent> = self
            .secondary_agents
            .into_iter()
            .map(|(agent, name)| AuditEventAgent {
                who: agent.to_reference(),
                name: name.map(fhir_string),
                requestor: boolean(false),
                ..Default::default()
            })
            .collect();

        AuditEvent {
            // UUIDv7: time-ordered, so the table store can find an event by id
            // in the one monthly partition it was written to.
            id: Some(fhir_string(uuid::Uuid::now_v7().to_string())),
            // A profile is claimed only when the event conforms (fork, BALP);
            // the tenant tag is upstream's #1515.
            meta: {
                let tag = self
                    .tenant
                    .as_deref()
                    .map(|t| vec![coding(code_systems::HFS_TENANT, t)]);
                (profile_url.is_some() || tag.is_some()).then(|| Meta {
                    profile: profile_url.map(|url| vec![canonical(url)]),
                    tag,
                    ..Default::default()
                })
            },
            r#type: event_type,
            subtype,
            action: self.action.map(|a| code(a.to_code())),
            recorded: instant_now(),
            outcome: self.outcome.map(code),
            outcome_desc: self.outcome_desc.map(fhir_string),
            agent: Some(
                std::iter::once(AuditEventAgent {
                    who: match (
                        self.agent.as_ref().and_then(AuditAgent::to_reference),
                        self.agent_display.as_deref(),
                    ) {
                        (Some(mut who), Some(display)) => {
                            if who.display.is_none() {
                                who.display = Some(fhir_string(display));
                            }
                            Some(who)
                        }
                        (Some(who), None) => Some(who),
                        (None, Some(display)) => Some(crate::fhir_model::Reference {
                            display: Some(fhir_string(display)),
                            ..Default::default()
                        }),
                        (None, None) => None,
                    },
                    network: self.agent_address.as_deref().map(|a| {
                        crate::fhir_model::AuditEventAgentNetwork {
                            address: Some(fhir_string(a)),
                            r#type: Some(code("2")),
                            ..Default::default()
                        }
                    }),
                    name: self.agent_name.map(fhir_string),
                    requestor: boolean(self.agent_requestor),
                    ..Default::default()
                })
                .chain(secondary)
                .collect(),
            ),
            source: AuditEventSource {
                observer,
                ..Default::default()
            },
            entity: if entities.is_empty() {
                None
            } else {
                Some(entities)
            },
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_subtype_and_display_agent() {
        let e = AuditEventBuilder::new("Device/hts")
            .action(AuditAction::Delete)
            .subtype("urn:helios:hts:admin-action", "delete-code-system")
            .agent_display("admin", Some("10.0.0.9".into()))
            .build();
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["subtype"][0]["code"], "delete-code-system");
        assert_eq!(v["agent"][0]["who"]["display"], "admin");
        assert!(v["agent"][0]["who"].get("reference").is_none());
        assert_eq!(v["agent"][0]["network"]["address"], "10.0.0.9");
    }

    #[test]
    fn test_minimal_build() {
        let event = AuditEventBuilder::new("Device/hfs").build();
        assert!(event.id.is_some());
        assert!(event.recorded.value.is_some());
        assert_eq!(
            event
                .source
                .observer
                .reference
                .as_ref()
                .and_then(|s| s.value.as_deref()),
            Some("Device/hfs")
        );
    }

    #[test]
    fn test_read_with_patient_selects_patient_read_profile() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Read)
            .patient("Patient/123")
            .build();
        let profiles = event.meta.as_ref().unwrap().profile.as_ref().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            profiles[0].value.as_deref(),
            Some(balp::profiles::PATIENT_READ)
        );
    }

    #[test]
    fn test_create_without_patient_selects_create_profile() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Create)
            .build();
        let profiles = event.meta.as_ref().unwrap().profile.as_ref().unwrap();
        assert_eq!(profiles[0].value.as_deref(), Some(balp::profiles::CREATE));
    }

    #[test]
    fn test_action_and_outcome_set() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Read)
            .outcome("0")
            .build();
        assert_eq!(
            event.action.as_ref().and_then(|a| a.value.as_deref()),
            Some("R")
        );
        assert_eq!(
            event.outcome.as_ref().and_then(|o| o.value.as_deref()),
            Some("0")
        );
    }

    #[test]
    fn test_outcome_desc() {
        let event = AuditEventBuilder::new("Device/hfs")
            .outcome_desc("Something went wrong")
            .build();
        assert_eq!(
            event.outcome_desc.as_ref().and_then(|s| s.value.as_deref()),
            Some("Something went wrong")
        );
    }

    #[test]
    fn test_agent_populated() {
        let event = AuditEventBuilder::new("Device/hfs")
            .agent("Practitioner/dr-smith", Some("Dr. Smith".to_string()), true)
            .build();
        let agent = &event.agent.as_ref().unwrap()[0];
        assert_eq!(
            agent
                .who
                .as_ref()
                .and_then(|w| w.reference.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("Practitioner/dr-smith")
        );
        assert_eq!(
            agent.name.as_ref().and_then(|s| s.value.as_deref()),
            Some("Dr. Smith")
        );
        assert_eq!(agent.requestor.value, Some(true));
    }

    #[test]
    fn test_agent_identity_populates_identifier_reference_and_display() {
        let event = AuditEventBuilder::new("Device/hfs")
            .agent_identity(AuditAgent {
                subject: "937f5c4f".into(),
                issuer: Some("https://idp.example.org/realms/fhir".into()),
                reference: Some("Practitioner/123".into()),
                display: Some("demo".into()),
            })
            .build();
        let agent = &event.agent.as_ref().unwrap()[0];
        let who = agent.who.as_ref().unwrap();
        assert_eq!(
            who.reference.as_ref().and_then(|s| s.value.as_deref()),
            Some("Practitioner/123")
        );
        assert_eq!(
            who.display.as_ref().and_then(|s| s.value.as_deref()),
            Some("demo")
        );
        let identifier = who.identifier.as_ref().unwrap();
        assert_eq!(
            identifier.value.as_ref().and_then(|s| s.value.as_deref()),
            Some("937f5c4f")
        );
        assert_eq!(agent.requestor.value, Some(true));
    }

    #[test]
    fn test_bare_subject_agent_is_not_a_reference() {
        let event = AuditEventBuilder::new("Device/hfs")
            .agent("937f5c4f-1b2c", None, true)
            .build();
        let who = event.agent.as_ref().unwrap()[0].who.as_ref().unwrap();
        assert!(who.reference.is_none());
        assert_eq!(
            who.identifier
                .as_ref()
                .and_then(|i| i.value.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("937f5c4f-1b2c")
        );
    }

    #[test]
    fn test_tenant_tag() {
        let event = AuditEventBuilder::new("Device/hfs").tenant("acme").build();
        let tags = event.meta.as_ref().unwrap().tag.as_ref().unwrap();
        assert_eq!(tags.len(), 1);
        assert_eq!(
            tags[0].system.as_ref().and_then(|s| s.value.as_deref()),
            Some(code_systems::HFS_TENANT)
        );
        assert_eq!(
            tags[0].code.as_ref().and_then(|c| c.value.as_deref()),
            Some("acme")
        );
    }

    #[test]
    fn test_no_tenant_no_tag() {
        let event = AuditEventBuilder::new("Device/hfs").tenant("").build();
        assert!(event.meta.as_ref().unwrap().tag.is_none());
    }

    #[test]
    fn test_resource_entity() {
        let event = AuditEventBuilder::new("Device/hfs")
            .resource("Patient", "123")
            .build();
        let entities = event.entity.as_ref().unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(
            entities[0]
                .what
                .as_ref()
                .and_then(|w| w.reference.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("Patient/123")
        );
    }

    #[test]
    fn test_resource_and_patient_entities() {
        let event = AuditEventBuilder::new("Device/hfs")
            .resource("Observation", "obs-1")
            .patient("Patient/456")
            .build();
        let entities = event.entity.as_ref().unwrap();
        assert_eq!(entities.len(), 2);
        // First entity is the resource
        assert_eq!(
            entities[0]
                .what
                .as_ref()
                .and_then(|w| w.reference.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("Observation/obs-1")
        );
        // Second entity is the patient
        assert_eq!(
            entities[1]
                .what
                .as_ref()
                .and_then(|w| w.reference.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("Patient/456")
        );
    }

    #[test]
    fn test_no_entities_when_none_set() {
        let event = AuditEventBuilder::new("Device/hfs").build();
        assert!(event.entity.is_none());
    }

    #[test]
    fn test_subtype_for_read() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Read)
            .build();
        let subtypes = event.subtype.as_ref().unwrap();
        assert_eq!(
            subtypes[0].code.as_ref().and_then(|c| c.value.as_deref()),
            Some("read")
        );
    }

    #[test]
    fn test_subtype_for_create() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Create)
            .build();
        let subtypes = event.subtype.as_ref().unwrap();
        assert_eq!(
            subtypes[0].code.as_ref().and_then(|c| c.value.as_deref()),
            Some("create")
        );
    }

    #[test]
    fn test_subtype_for_query() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Query)
            .build();
        let subtypes = event.subtype.as_ref().unwrap();
        assert_eq!(
            subtypes[0].code.as_ref().and_then(|c| c.value.as_deref()),
            Some("search")
        );
        assert_eq!(
            event.action.as_ref().and_then(|a| a.value.as_deref()),
            Some("E")
        );
        let profiles = event.meta.as_ref().unwrap().profile.as_ref().unwrap();
        assert_eq!(profiles[0].value.as_deref(), Some(balp::profiles::QUERY));
    }

    #[test]
    fn test_uuid_generated() {
        let event = AuditEventBuilder::new("Device/hfs").build();
        let id = event.id.as_ref().and_then(|s| s.value.as_deref()).unwrap();
        // UUID format: 8-4-4-4-12
        assert_eq!(id.len(), 36);
        assert_eq!(&id[8..9], "-");
    }

    #[test]
    fn test_empty_resource_id_skips_entity() {
        let event = AuditEventBuilder::new("Device/hfs")
            .resource("Patient", "")
            .build();
        assert!(event.entity.is_none());
    }

    #[test]
    fn test_detail_attached_to_resource_entity() {
        let event = AuditEventBuilder::new("Device/hfs")
            .resource("Patient", "123")
            .detail("job-id", "abc-def")
            .detail("count", "42")
            .build();
        let entities = event.entity.as_ref().unwrap();
        let details = entities[0].detail.as_ref().unwrap();
        assert_eq!(details.len(), 2);
        assert_eq!(details[0].r#type.value.as_deref(), Some("job-id"));
        assert_eq!(details[1].r#type.value.as_deref(), Some("count"));
    }

    #[test]
    fn test_detail_without_resource_creates_standalone_entity() {
        let event = AuditEventBuilder::new("Device/hfs")
            .detail("phase", "start")
            .build();
        let entities = event.entity.as_ref().unwrap();
        assert_eq!(entities.len(), 1);
        assert!(entities[0].what.is_none());
        let details = entities[0].detail.as_ref().unwrap();
        assert_eq!(details[0].r#type.value.as_deref(), Some("phase"));
    }

    #[test]
    fn test_oversized_detail_value_is_truncated() {
        use crate::fhir_model::AuditEventEntityDetailValue;

        let event = AuditEventBuilder::new("Device/hfs")
            .detail("url", "x".repeat(16 * 1024 * 1024))
            .detail("count", "42")
            .build();
        let details = event.entity.as_ref().unwrap()[0].detail.as_ref().unwrap();
        let value = |i: usize| match details[i].value.as_ref() {
            Some(AuditEventEntityDetailValue::String(s)) => s.value.clone().unwrap(),
            other => panic!("unexpected detail value: {other:?}"),
        };
        assert_eq!(value(0).len(), limits::MAX_VALUE_BYTES);
        assert!(value(0).ends_with(limits::TRUNCATION_MARKER));
        assert_eq!(value(1), "42");
    }

    #[test]
    fn test_oversized_detail_name_is_truncated() {
        let event = AuditEventBuilder::new("Device/hfs")
            .detail(&"n".repeat(limits::MAX_VALUE_BYTES + 1), "v")
            .build();
        let details = event.entity.as_ref().unwrap()[0].detail.as_ref().unwrap();
        let name = details[0].r#type.value.as_deref().unwrap();
        assert_eq!(name.len(), limits::MAX_VALUE_BYTES);
        assert!(name.ends_with(limits::TRUNCATION_MARKER));
    }

    #[test]
    fn test_oversized_outcome_desc_is_truncated() {
        let event = AuditEventBuilder::new("Device/hfs")
            .outcome_desc("d".repeat(limits::MAX_VALUE_BYTES * 2))
            .build();
        let desc = event
            .outcome_desc
            .as_ref()
            .and_then(|s| s.value.as_deref())
            .unwrap();
        assert_eq!(desc.len(), limits::MAX_VALUE_BYTES);
        assert!(desc.ends_with(limits::TRUNCATION_MARKER));
    }

    #[test]
    fn test_custom_entity_appended() {
        use crate::fhir_model::AuditEventEntity;

        let custom = AuditEventEntity {
            what: Some(reference("Job/export-1")),
            ..Default::default()
        };
        let event = AuditEventBuilder::new("Device/hfs")
            .resource("Patient", "123")
            .entity(custom)
            .build();
        let entities = event.entity.as_ref().unwrap();
        assert_eq!(entities.len(), 2);
        assert_eq!(
            entities[1]
                .what
                .as_ref()
                .and_then(|w| w.reference.as_ref())
                .and_then(|s| s.value.as_deref()),
            Some("Job/export-1")
        );
    }

    #[test]
    fn test_event_type_override() {
        let event = AuditEventBuilder::new("Device/hfs")
            .event_type(code_systems::DICOM, "110100")
            .build();
        assert_eq!(
            event.r#type.code.as_ref().and_then(|c| c.value.as_deref()),
            Some("110100")
        );
        assert!(event.r#type.display.is_none());
    }

    #[test]
    fn test_event_code_and_subtype_code_carry_display() {
        use crate::balp::event_codes;
        let v = serde_json::to_value(
            AuditEventBuilder::new("Device/hfs")
                .action(AuditAction::Execute)
                .event_code(event_codes::APPLICATION_ACTIVITY)
                .subtype_code(event_codes::APPLICATION_START)
                .build(),
        )
        .unwrap();
        assert_eq!(
            v["type"],
            serde_json::json!({"system": code_systems::DICOM, "code": "110100", "display": "Application Activity"})
        );
        assert_eq!(
            v["subtype"],
            serde_json::json!([{"system": code_systems::DICOM, "code": "110120", "display": "Application Start"}])
        );
    }

    #[test]
    fn test_non_rest_event_claims_no_balp_profile() {
        // BALP Create fixes type = rest; a package install (DCM 110100,
        // action C) must not claim it.
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Create)
            .event_code(crate::balp::event_codes::APPLICATION_ACTIVITY)
            .build();
        assert!(event.meta.is_none());
        let rest = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Create)
            .event_type(code_systems::AUDIT_EVENT_TYPE, "rest")
            .build();
        assert!(rest.meta.is_some());
    }

    #[test]
    fn test_secondary_agent_is_appended_not_requestor() {
        let v = serde_json::to_value(
            AuditEventBuilder::new("Device/hfs")
                .agent("admin", None, true)
                .secondary_agent(
                    "Device/hfs-package-manager",
                    Some("HFS package manager".into()),
                )
                .build(),
        )
        .unwrap();
        let agents = v["agent"].as_array().unwrap();
        assert_eq!(agents.len(), 2);
        assert_eq!(
            agents[0]["who"],
            serde_json::json!({"identifier": {"value": "admin"}})
        );
        assert_eq!(agents[0]["requestor"], true);
        assert_eq!(
            agents[1]["who"],
            serde_json::json!({"reference": "Device/hfs-package-manager"})
        );
        assert_eq!(agents[1]["name"], "HFS package manager");
        assert_eq!(agents[1]["requestor"], false);
    }

    #[test]
    fn test_bare_source_observer_is_not_a_reference() {
        let v = serde_json::to_value(AuditEventBuilder::new("hfs-prod").build()).unwrap();
        assert_eq!(
            v["source"]["observer"],
            serde_json::json!({"identifier": {"value": "hfs-prod"}})
        );
    }

    #[test]
    fn test_subtype_for_execute_is_operation() {
        let event = AuditEventBuilder::new("Device/hfs")
            .action(AuditAction::Execute)
            .build();
        let subtypes = event.subtype.as_ref().unwrap();
        assert_eq!(
            subtypes[0].code.as_ref().and_then(|c| c.value.as_deref()),
            Some("operation")
        );
    }

    #[test]
    fn test_event_type_default_is_rest() {
        let event = AuditEventBuilder::new("Device/hfs").build();
        assert_eq!(
            event.r#type.code.as_ref().and_then(|c| c.value.as_deref()),
            Some("rest")
        );
    }
}
