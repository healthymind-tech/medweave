//! Glue between the REST layer's background work and the console: the
//! topbar activity chip's source (package installs and removals, search
//! index rebuilds) and, when no audit pipeline is configured, where the
//! rebuilds' `AuditEvent`s are kept (in the tenant, like package installs).

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use helios_audit::{AuditEvent, AuditSink};
use helios_observability::console_activity::{ActiveJob, ActivityKind, ActivitySource};
use helios_persistence::core::ResourceStorage;
use helios_persistence::search::ReindexOperation;
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};

use crate::packages::{JobKind, PackageManager};

/// The activity chip's view of package jobs and reindex jobs.
pub struct RestActivity {
    packages: Weak<PackageManager>,
    reindex: Option<Weak<ReindexOperation>>,
}

impl RestActivity {
    /// Over the process's package manager and reindex driver.
    pub fn new(packages: &Arc<PackageManager>, reindex: Option<&Arc<ReindexOperation>>) -> Self {
        Self {
            packages: Arc::downgrade(packages),
            reindex: reindex.map(Arc::downgrade),
        }
    }
}

impl ActivitySource for RestActivity {
    fn active_jobs(&self) -> Vec<ActiveJob> {
        let mut out = Vec::new();
        if let Some(manager) = self.packages.upgrade() {
            for job in manager.jobs().list() {
                if job.status.is_terminal() {
                    continue;
                }
                // A preview (plan) installs nothing: not counted.
                let kind = match job.kind {
                    JobKind::Install => ActivityKind::PackageInstall,
                    JobKind::Uninstall => ActivityKind::PackageRemove,
                    JobKind::Plan => continue,
                };
                out.push(ActiveJob {
                    tenant: job.tenant,
                    kind,
                    job_id: job.id,
                });
            }
        }
        if let Some(op) = self.reindex.as_ref().and_then(Weak::upgrade) {
            for job in op.list_jobs() {
                if !job.status.is_running() {
                    continue;
                }
                if let Some(tenant) = job.tenant_id {
                    out.push(ActiveJob {
                        tenant,
                        kind: ActivityKind::Reindex,
                        job_id: job.job_id,
                    });
                }
            }
        }
        out
    }
}

/// Keeps `AuditEvent`s in the tenant they describe (its
/// `http://heliossoftware.com/fhir/CodeSystem/tenant` tag), for deployments
/// without an audit sink: the endpoint's audit trail still shows who started
/// or cancelled a rebuild and how it ended.
pub struct TenantAuditStore {
    storage: Arc<dyn ResourceStorage>,
    packages: Weak<PackageManager>,
    default_fhir: helios_fhir::FhirVersion,
}

impl TenantAuditStore {
    /// Stores through `storage`, in the FHIR release the package manager
    /// resolves for the tenant (its endpoint's).
    pub fn new(
        storage: Arc<dyn ResourceStorage>,
        packages: &Arc<PackageManager>,
        default_fhir: helios_fhir::FhirVersion,
    ) -> Self {
        Self {
            storage,
            packages: Arc::downgrade(packages),
            default_fhir,
        }
    }
}

/// The tenant an event is tagged with.
fn event_tenant(value: &serde_json::Value) -> Option<String> {
    value
        .pointer("/meta/tag")?
        .as_array()?
        .iter()
        .find(|tag| {
            tag.get("system").and_then(|s| s.as_str())
                == Some(helios_audit::balp::code_systems::HFS_TENANT)
        })?
        .get("code")?
        .as_str()
        .map(str::to_string)
}

#[async_trait]
impl AuditSink for TenantAuditStore {
    async fn record(&self, event: AuditEvent) {
        let Ok(value) = serde_json::to_value(&event) else {
            return;
        };
        let Some(tenant) = event_tenant(&value) else {
            return;
        };
        let fhir = self
            .packages
            .upgrade()
            .map(|m| m.fhir_version_for(&tenant))
            .unwrap_or(self.default_fhir);
        let ctx = TenantContext::new(TenantId::new(&tenant), TenantPermissions::full_access());
        if let Err(e) = self.storage.create(&ctx, "AuditEvent", value, fhir).await {
            tracing::warn!(error = %e, "could not store the reindex AuditEvent");
        }
    }

    async fn flush(&self) {}

    fn name(&self) -> &str {
        "tenant-store"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tenant_comes_from_the_tenant_tag() {
        let value = serde_json::json!({"meta": {"tag": [
            {"system": "urn:other", "code": "x"},
            {"system": helios_audit::balp::code_systems::HFS_TENANT, "code": "sandbox"}
        ]}});
        assert_eq!(event_tenant(&value).as_deref(), Some("sandbox"));
        assert_eq!(event_tenant(&serde_json::json!({})), None);
    }
}
