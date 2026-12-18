//! Write-path validation of `$bulk-submit` ingestion.
//!
//! The submit worker lives in `helios-persistence`, which cannot depend on
//! the validator. Before this module it never validated anything: a resource
//! a direct `PUT` rejected with `422` under `HFS_VALIDATION_MODE=enforce` was
//! stored by an import and reported as a success.
//!
//! [`EndpointIngestValidator`] is the persistence crate's
//! [`IngestValidator`] over the server's [`ValidationService`]. For each
//! batch it finds the endpoint the submission's tenant is served at (FHIR
//! server manager; without one the server's own settings apply, as for a
//! REST write without one), and runs [`ValidationService::prepare_import_writes`]
//! scoped to it, so an imported resource is judged exactly like a REST write
//! to that endpoint: same mode, required profiles, terminology, stored
//! profiles and empty-element handling.
//!
//! | Mode | Imported resource |
//! |---|---|
//! | `enforce` | Not stored when it has error-severity issues; a `validation-error` receipt carries the OperationOutcome a REST write would have answered `422` with, plus the `operationoutcome-resource` extension naming the resource. The rest of the file is still ingested. |
//! | `log` | Stored; its issues go to the same rate-limited validation log as a REST write's. |
//! | `off` | Untouched — exactly what was ingested before. |
//!
//! The worker pool is spawned before the app (and its `ValidationService`)
//! exists, so the server hands the workers an [`IngestValidatorSlot`] and
//! `build_app` installs the validator into it. A batch that arrives before
//! that waits for it, and fails closed (every entry rejected) if it never
//! comes.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use helios_fhir::FhirVersion;
use helios_persistence::core::{IngestValidator, NdjsonEntry};
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::error::RestError;
use crate::validation::{PendingWrite, ValidationMode, ValidationService};

/// The extension the Bulk Data Submit IG asks a resource-level
/// OperationOutcome to reference its resource with.
const OPERATION_OUTCOME_RESOURCE_EXTENSION: &str =
    "http://hl7.org/fhir/StructureDefinition/operationoutcome-resource";

/// How long a batch waits for the validator to be installed before failing
/// closed. `build_app` installs it at startup, well within this.
const SLOT_WAIT: Duration = Duration::from_secs(120);

/// [`IngestValidator`] over the server's [`ValidationService`], scoped to the
/// endpoint the submission's tenant is served at.
pub struct EndpointIngestValidator {
    validation: Arc<ValidationService>,
    registry: Option<Arc<helios_endpoints::EndpointRegistry>>,
    default_version: FhirVersion,
    allow_subscriptions: bool,
}

impl EndpointIngestValidator {
    /// Over the server's validation service; `registry` is the endpoint
    /// registry when the FHIR server manager is on.
    pub fn new(
        validation: Arc<ValidationService>,
        registry: Option<Arc<helios_endpoints::EndpointRegistry>>,
        default_version: FhirVersion,
    ) -> Self {
        Self {
            validation,
            registry,
            default_version,
            allow_subscriptions: false,
        }
    }

    /// Whether `Subscription` entries are stored
    /// (`HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS`). Refused by default: no
    /// caller's scopes judge an ingested Subscription (the REST write path
    /// holds a Subscription write to the writer's read authority over the
    /// topic), and once rehydrated it delivers notification content to its
    /// endpoint.
    pub fn allow_subscriptions(mut self, allow: bool) -> Self {
        self.allow_subscriptions = allow;
        self
    }

    /// The endpoint a tenant is served at, resolved the way a request to its
    /// base would be.
    fn endpoint_for(&self, tenant: &str) -> Option<helios_endpoints::ResolvedEndpoint> {
        let snapshot = self.registry.as_ref()?.snapshot();
        let endpoint = Arc::clone(snapshot.by_tenant(tenant)?);
        let prefix = endpoint.prefix();
        Some(helios_endpoints::ResolvedEndpoint {
            original_path: format!("{prefix}/$bulk-submit"),
            remaining_path: "/$bulk-submit".to_string(),
            prefix,
            epoch: snapshot.epoch(),
            endpoint,
        })
    }

    async fn validate_scoped(
        &self,
        tenant: &str,
        version: FhirVersion,
        entries: &mut [NdjsonEntry],
    ) {
        if self.validation.effective_mode() == ValidationMode::Off {
            // Nothing a REST write would check; the engine cleans as before.
            return;
        }
        let writes: Vec<PendingWrite<'_>> = entries
            .iter_mut()
            .map(|entry| PendingWrite {
                resource_type: entry.resource_type.clone(),
                resource: &mut entry.resource,
                parse_issues: Vec::new(),
            })
            .collect();
        let outcomes = self
            .validation
            .prepare_import_writes(tenant, version, writes)
            .await;
        for (entry, outcome) in entries.iter_mut().zip(outcomes) {
            match outcome {
                Ok(()) => {}
                Err(RestError::ValidationFailed { outcome }) => {
                    entry.rejection = Some(with_resource_reference(outcome, entry));
                }
                Err(other) => {
                    entry.rejection = Some(with_resource_reference(
                        exception_outcome(&other.to_string()),
                        entry,
                    ));
                }
            }
        }
    }
}

#[async_trait]
impl IngestValidator for EndpointIngestValidator {
    async fn validate_batch(&self, tenant: &TenantContext, entries: &mut [NdjsonEntry]) {
        if !self.allow_subscriptions {
            refuse_subscriptions(entries);
        }
        let tenant = tenant.tenant_id().as_str();
        match self.endpoint_for(tenant) {
            Some(endpoint) => {
                let version = crate::endpoint::fhir_version_of(endpoint.endpoint.spec.fhir_version)
                    .unwrap_or(self.default_version);
                crate::endpoint::scope(endpoint, self.validate_scoped(tenant, version, entries))
                    .await
            }
            None => {
                self.validate_scoped(tenant, self.default_version, entries)
                    .await
            }
        }
    }
}

/// Refuses every `Subscription` entry (see
/// [`EndpointIngestValidator::allow_subscriptions`]).
fn refuse_subscriptions(entries: &mut [NdjsonEntry]) {
    for entry in entries
        .iter_mut()
        .filter(|e| e.rejection.is_none() && e.resource_type == "Subscription")
    {
        let outcome = serde_json::json!({
            "resourceType": "OperationOutcome",
            "issue": [{
                "severity": "error",
                "code": "forbidden",
                "diagnostics": "Subscription resources are not accepted through $bulk-submit on this server (HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS); create them through the REST API, where the writer's scopes are checked"
            }]
        });
        entry.rejection = Some(with_resource_reference(outcome, entry));
    }
}

/// Adds the `operationoutcome-resource` extension naming the refused
/// resource (when it carries an id; a resource without one is identified by
/// the input file and line the worker attaches).
fn with_resource_reference(mut outcome: Value, entry: &NdjsonEntry) -> Value {
    let Some(id) = entry.resource_id.as_deref() else {
        return outcome;
    };
    let Some(object) = outcome.as_object_mut() else {
        return outcome;
    };
    let reference = json!({
        "url": OPERATION_OUTCOME_RESOURCE_EXTENSION,
        "valueReference": {"reference": format!("{}/{}", entry.resource_type, id)}
    });
    match object.get_mut("extension") {
        Some(Value::Array(extensions)) => extensions.push(reference),
        _ => {
            object.insert("extension".to_string(), json!([reference]));
        }
    }
    outcome
}

fn exception_outcome(message: &str) -> Value {
    json!({
        "resourceType": "OperationOutcome",
        "issue": [{
            "severity": "error",
            "code": "exception",
            "diagnostics": format!("the resource could not be validated, so it was not stored: {message}")
        }]
    })
}

/// The validator the submit workers are handed before the app exists;
/// `build_app` [installs](Self::install) the real one.
pub struct IngestValidatorSlot {
    inner: tokio::sync::watch::Sender<Option<Arc<dyn IngestValidator>>>,
    wait: Duration,
}

impl Default for IngestValidatorSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl IngestValidatorSlot {
    /// An empty slot.
    pub fn new() -> Self {
        Self {
            inner: tokio::sync::watch::Sender::new(None),
            wait: SLOT_WAIT,
        }
    }

    /// An empty slot whose batches fail closed after `wait` (tests).
    pub fn with_wait(wait: Duration) -> Self {
        Self {
            wait,
            ..Self::new()
        }
    }

    /// Installs the validator; batches waiting for it proceed.
    pub fn install(&self, validator: Arc<dyn IngestValidator>) {
        self.inner.send_replace(Some(validator));
    }

    /// Whether a validator is installed.
    pub fn is_installed(&self) -> bool {
        self.inner.borrow().is_some()
    }
}

#[async_trait]
impl IngestValidator for IngestValidatorSlot {
    async fn validate_batch(&self, tenant: &TenantContext, entries: &mut [NdjsonEntry]) {
        let installed = self.inner.borrow().clone();
        let validator = match installed {
            Some(validator) => validator,
            None => {
                let mut rx = self.inner.subscribe();
                match tokio::time::timeout(self.wait, rx.wait_for(Option::is_some)).await {
                    Ok(Ok(validator)) => validator.clone().expect("checked by wait_for"),
                    _ => {
                        tracing::error!(
                            tenant = %tenant.tenant_id().as_str(),
                            entries = entries.len(),
                            "bulk-submit write-path validation is not available; refusing the batch"
                        );
                        for entry in entries.iter_mut() {
                            entry.rejection = Some(exception_outcome(
                                "write-path validation is not available on this server",
                            ));
                        }
                        return;
                    }
                }
            }
        };
        validator.validate_batch(tenant, entries).await;
    }
}
