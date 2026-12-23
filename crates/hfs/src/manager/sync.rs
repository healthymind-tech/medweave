//! FHIR server manager P6 wiring: builds the sync service (store, run
//! queue, workers, scheduler) and registers it for the admin API
//! (`/admin/sync/**`, `/sync/notify/{job}`) and the console pages
//! (`/ui/sync/**`).
//!
//! Inert unless `HFS_MANAGER=on` (design D-18); workers run unless
//! `HFS_SYNC_ENABLED=false`. On PostgreSQL the jobs live in the shared
//! `hfs_sync_*` tables and runs in `cluster_jobs`, so any instance works
//! any run; on other backends the store and the queue are in memory
//! (single instance).
//!
//! Called from each storage start function right after `manager::init`
//! (P1): it takes the endpoint registry, store and key ring from the
//! [`ManagerContext`] and the storage handles the context does not carry.

use std::sync::Arc;

use async_trait::async_trait;
use helios_audit::{AuditAction, AuditEventBuilder, AuditMiddlewareState};
use helios_endpoints::sync::SyncStore;
use helios_persistence::core::{ClusterJobStore, WriteObserver};
use helios_sync::copier::TenantCopier;
use helios_sync::local::LocalStore;
use helios_sync::{SyncAuditor, SyncConfig, SyncDeps, SyncService};
use tracing::{info, warn};

use super::ManagerContext;

/// Sync events as AuditEvents through the server's audit sink.
pub struct AuditSinkAuditor {
    state: Arc<AuditMiddlewareState>,
}

impl AuditSinkAuditor {
    /// Over the server's audit pipeline.
    pub fn new(state: Arc<AuditMiddlewareState>) -> Self {
        Self { state }
    }
}

/// The sync service's own agent identity.
const SYNC_DEVICE: &str = "Device/hfs-sync";

/// The `AuditEvent` of one sync action (DCM 110100 Application Activity).
pub(crate) fn sync_event(
    observer: &str,
    action: &str,
    job_id: &str,
    job_name: &str,
    actor: &str,
    success: bool,
    description: &str,
) -> helios_audit::AuditEvent {
    let audit_action = match action {
        "create" => AuditAction::Create,
        "update" => AuditAction::Update,
        "delete" => AuditAction::Delete,
        _ => AuditAction::Execute,
    };
    // The requestor is the user who acted; a scheduled run has none and
    // the sync service itself (a Device) is the only agent. Calling
    // `.agent()` twice used to drop the user.
    let mut builder = AuditEventBuilder::new(observer)
        .action(audit_action)
        .outcome(if success { "0" } else { "8" })
        .outcome_desc(description.to_string())
        .event_code(helios_audit::balp::event_codes::APPLICATION_ACTIVITY)
        .detail("sync-action", action.to_string())
        .detail("sync-job", format!("{job_name} ({job_id})"));
    builder = if actor.is_empty() || actor == SYNC_DEVICE {
        builder.agent(SYNC_DEVICE, Some("HFS sync".into()), false)
    } else {
        // The subject as the trail's "Who" too (`who.display`).
        builder
            .agent(actor, Some(actor.to_string()), true)
            .agent_display(actor, None)
            .secondary_agent(SYNC_DEVICE, Some("HFS sync".into()))
    };
    builder.build()
}

#[async_trait]
impl SyncAuditor for AuditSinkAuditor {
    async fn record(
        &self,
        action: &str,
        job_id: &str,
        job_name: &str,
        actor: &str,
        success: bool,
        description: &str,
    ) {
        let event = sync_event(
            &self.state.config.source_observer,
            action,
            job_id,
            job_name,
            actor,
            success,
            description,
        );
        // Sync jobs name both of their endpoints: the administration trail.
        self.state
            .sink
            .record_in(Some(helios_audit::ADMIN_AUDIT_TENANT), event)
            .await;
    }
}

/// What the server provides.
pub struct SyncInstall {
    /// Local endpoints' storage.
    pub local: Arc<dyn LocalStore>,
    /// Shared run queue, when the backend has one.
    pub cluster: Option<Arc<dyn ClusterJobStore>>,
    /// PostgreSQL job store.
    pub pg_store: Option<Arc<dyn SyncStore>>,
    /// PostgreSQL tenant copy.
    pub copier: Option<Arc<dyn TenantCopier>>,
    /// Write observers of the server.
    pub observer: Option<Arc<dyn WriteObserver>>,
    /// Audit pipeline.
    pub audit: Option<Arc<AuditMiddlewareState>>,
    /// PostgreSQL primary (pool + dedicated `LISTEN` connection settings):
    /// cross-instance wake-ups of continuous / subscription runs.
    pub pg: Option<super::PgHandle>,
}

/// Builds, starts and registers the sync service. `Ok(None)` when the
/// manager is off.
pub async fn install_sync(
    manager: Option<&ManagerContext>,
    i: SyncInstall,
) -> anyhow::Result<Option<Arc<SyncService>>> {
    let Some(ctx) = manager else {
        return Ok(None);
    };
    let cfg = SyncConfig::from_env();
    let key_ring = ctx.key_ring.clone();
    if key_ring.is_none() {
        warn!("HFS_SECRET_KEYS is not set: sync jobs with credentials cannot be created");
    }
    let (registry, endpoints) = (ctx.registry.clone(), ctx.store.clone());
    let shared = i.pg_store.is_some() && i.cluster.is_some();
    let store: Arc<dyn SyncStore> = i
        .pg_store
        .unwrap_or_else(|| Arc::new(helios_sync::memory::MemorySyncStore::new()));
    let cluster: Arc<dyn ClusterJobStore> = i.cluster.unwrap_or_else(|| {
        Arc::new(
            helios_persistence::core::cluster_job_store::testing::InMemoryClusterJobStore::new(),
        )
    });
    let (service, _handles) = helios_sync::build(
        &cfg,
        SyncDeps {
            store,
            cluster,
            registry,
            endpoints: Some(endpoints),
            local: Some(i.local),
            copier: i.copier,
            key_ring,
            observer: i.observer.clone(),
            audit: i
                .audit
                .map(|a| Arc::new(AuditSinkAuditor::new(a)) as Arc<dyn SyncAuditor>),
            instance: helios_rest::cluster_sync::instance_id().to_string(),
        },
    );
    // Local writes wake the continuous jobs reading that endpoint at once.
    if let Some(fan_out) = i.observer.as_deref().and_then(|o| o.fan_out()) {
        fan_out.subscribe(Arc::new(helios_sync::runtime::SyncWriteWaker(
            Arc::downgrade(service.runtime()),
        )));
    }
    #[cfg(feature = "postgres")]
    if let Some(pg) = i.pg {
        let _listener =
            helios_sync::pg_wake::install(service.runtime(), pg.pool, pg.listen, pg.tls);
    }
    #[cfg(not(feature = "postgres"))]
    let _ = i.pg;
    if !helios_sync::install_global(service.clone()) {
        warn!("sync service already installed; keeping the first one");
    }
    info!(
        cluster_shared = shared,
        workers = if cfg.enabled { cfg.runtime.workers } else { 0 },
        external_peers = cfg.engine.external_allowed,
        "FHIR server manager sync installed (/admin/sync, /ui/sync)"
    );
    Ok(Some(service))
}
