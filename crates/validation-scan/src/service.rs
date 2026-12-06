//! The scan service: operator actions (start, pause, resume, cancel, read)
//! and the workers that run scans as `cluster_jobs` of kind
//! `validation-scan` (lease, heartbeat, fencing — the same discipline as
//! sync runs and bulk export).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use futures::StreamExt;
use helios_endpoints::{Endpoint, EndpointRegistry};
use helios_persistence::core::{
    ClusterJobId, ClusterJobLease, ClusterJobStore, ClusterLeaseError, JobKind, WorkerId,
};
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::ScanConfig;
use crate::engine::ScanEngine;
use crate::model::{
    FailingResource, FailureFilter, FailurePage, ScanCounters, ScanCursor, ScanRecord, ScanRequest,
    ScanSpec, ScanState,
};
use crate::store::{ScanStore, ScanStoreError};

/// Service errors, mapped to HTTP statuses by the admin API.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    /// Unknown endpoint or scan (`404`).
    #[error("{0} not found")]
    NotFound(String),
    /// A bad request (`422`).
    #[error("{0}")]
    Invalid(String),
    /// The request conflicts with the scan's state (`409`).
    #[error("{0}")]
    Conflict(String),
    /// Storage or the job queue failed, or the engine is not installed
    /// (`503`).
    #[error("{0}")]
    Unavailable(String),
}

impl From<ScanStoreError> for ScanError {
    fn from(e: ScanStoreError) -> Self {
        match e {
            ScanStoreError::NotFound => ScanError::NotFound("scan".into()),
            ScanStoreError::Active(id) => {
                ScanError::Conflict(format!("the endpoint already has an active scan ({id})"))
            }
            ScanStoreError::WrongState(s) => ScanError::Conflict(format!("the scan is {s}")),
            ScanStoreError::LeaseLost => ScanError::Conflict("the scan moved on".into()),
            ScanStoreError::Unavailable(m) => ScanError::Unavailable(m),
        }
    }
}

/// Why a worker stopped working a scan before it ended.
enum Stop {
    /// Graceful shutdown: give the lease back so another instance resumes.
    Shutdown,
    /// Another worker owns it now, or it was cancelled under us.
    LeaseLost,
    /// An error ends the scan.
    Failed(String),
}

/// The resource type `excludeAuditEvents` leaves out.
const AUDIT_EVENT: &str = "AuditEvent";

/// The tenant `cluster_jobs` rows of scans belong to.
fn queue_tenant() -> TenantContext {
    TenantContext::system()
}

/// The validation scan service of one instance.
pub struct ScanService {
    store: Arc<dyn ScanStore>,
    cluster: Arc<dyn ClusterJobStore>,
    registry: Arc<EndpointRegistry>,
    engine: OnceLock<Arc<dyn ScanEngine>>,
    config: ScanConfig,
    instance: String,
    shutdown: Arc<AtomicBool>,
    queued: tokio::sync::Notify,
    workers: std::sync::Mutex<Vec<JoinHandle<()>>>,
}

impl ScanService {
    /// A service; nothing runs until [`Self::set_engine`].
    pub fn new(
        store: Arc<dyn ScanStore>,
        cluster: Arc<dyn ClusterJobStore>,
        registry: Arc<EndpointRegistry>,
        config: ScanConfig,
        instance: impl Into<String>,
    ) -> Self {
        Self {
            store,
            cluster,
            registry,
            engine: OnceLock::new(),
            config,
            instance: instance.into(),
            shutdown: Arc::new(AtomicBool::new(false)),
            queued: tokio::sync::Notify::new(),
            workers: Default::default(),
        }
    }

    /// The configuration.
    pub fn config(&self) -> &ScanConfig {
        &self.config
    }

    /// The store.
    pub fn store(&self) -> &Arc<dyn ScanStore> {
        &self.store
    }

    /// Installs the server's engine and, when enabled, starts this
    /// instance's workers (inside a Tokio runtime). `false` when an engine
    /// was installed already.
    pub fn set_engine(self: &Arc<Self>, engine: Arc<dyn ScanEngine>) -> bool {
        if self.engine.set(engine).is_err() {
            return false;
        }
        if self.config.enabled && tokio::runtime::Handle::try_current().is_ok() {
            let mut handles = self.workers.lock().unwrap_or_else(|p| p.into_inner());
            for i in 0..self.config.workers.max(1) {
                let me = Arc::clone(self);
                let worker = WorkerId::new(format!("{}-vscan-{i}", me.instance));
                handles.push(tokio::spawn(async move { me.worker_loop(worker).await }));
            }
        }
        true
    }

    fn engine(&self) -> Result<&Arc<dyn ScanEngine>, ScanError> {
        self.engine
            .get()
            .ok_or_else(|| ScanError::Unavailable("validation scans are not available".into()))
    }

    /// Stops claiming; running scans give their lease back at the next
    /// page boundary.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
    }

    /// An endpoint by name, from the live routing snapshot.
    pub fn endpoint(&self, name: &str) -> Result<Arc<Endpoint>, ScanError> {
        self.registry
            .snapshot()
            .by_name(name)
            .cloned()
            .ok_or_else(|| ScanError::NotFound(format!("endpoint {name}")))
    }

    fn endpoint_by_id(&self, id: &str) -> Option<Arc<Endpoint>> {
        self.registry
            .snapshot()
            .endpoints()
            .iter()
            .find(|e| e.id == id)
            .cloned()
    }

    /// The validator settings a scan of `name` would use.
    pub fn settings_preview(&self, name: &str) -> Result<Value, ScanError> {
        let e = self.endpoint(name)?;
        Ok(self.engine()?.settings(&e))
    }

    /// The resource types endpoint `name` holds now and how many current
    /// resources each has (the console's type filter).
    pub async fn preview_types(&self, name: &str) -> Result<Vec<(String, u64)>, ScanError> {
        let e = self.endpoint(name)?;
        self.engine()?
            .plan(&e, &[], Utc::now())
            .await
            .map_err(ScanError::Unavailable)
    }

    /// Starts a scan of endpoint `name`.
    pub async fn start(
        &self,
        name: &str,
        spec: ScanSpec,
        actor: Option<&str>,
    ) -> Result<ScanRecord, ScanError> {
        let engine = self.engine()?;
        let endpoint = self.endpoint(name)?;
        let mut spec = spec;
        spec.resource_types = normalise_types(&spec.resource_types)?;
        // Naming AuditEvent is an explicit request to scan them.
        if spec.resource_types.iter().any(|t| t == AUDIT_EVENT) {
            spec.exclude_audit_events = false;
        }
        let now = Utc::now();
        let record = ScanRecord {
            id: uuid::Uuid::new_v4().to_string(),
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name().to_string(),
            tenant_id: endpoint.tenant_id().to_string(),
            state: ScanState::Queued,
            requested: None,
            limits: self.config.limits(&spec),
            spec,
            settings: engine.settings(&endpoint),
            cursor: ScanCursor::default(),
            counters: ScanCounters::default(),
            error: None,
            cluster_job_id: None,
            fencing_token: 0,
            created_by: actor.map(str::to_string),
            created_at: now,
            started_at: None,
            updated_at: now,
            finished_at: None,
        };
        self.store.insert(&record).await?;
        if let Err(e) = self.enqueue(&record.id).await {
            let _ = self
                .store
                .transition(&record.id, &[ScanState::Queued], ScanState::Failed)
                .await;
            return Err(e);
        }
        let _ = self.store.prune(&endpoint.id, self.config.keep).await;
        self.get(&record.id).await
    }

    async fn enqueue(&self, scan_id: &str) -> Result<(), ScanError> {
        let id = self
            .cluster
            .enqueue(
                &queue_tenant(),
                JobKind::ValidationScan,
                json!({ "scanId": scan_id }),
            )
            .await
            .map_err(|e| ScanError::Unavailable(format!("job queue: {e}")))?;
        self.store.attach_job(scan_id, id.as_str()).await?;
        self.queued.notify_one();
        Ok(())
    }

    async fn cancel_job(&self, scan: &ScanRecord) {
        if let Some(cj) = &scan.cluster_job_id {
            let _ = self
                .cluster
                .cancel(&queue_tenant(), &ClusterJobId::from_string(cj.clone()))
                .await;
        }
    }

    /// One scan.
    pub async fn get(&self, id: &str) -> Result<ScanRecord, ScanError> {
        self.store
            .get(id)
            .await?
            .ok_or_else(|| ScanError::NotFound(format!("scan {id}")))
    }

    /// One scan of endpoint `name` (a scan of another endpoint is not
    /// found).
    pub async fn get_for(&self, name: &str, id: &str) -> Result<ScanRecord, ScanError> {
        let e = self.endpoint(name)?;
        match self.store.get(id).await? {
            Some(s) if s.endpoint_id == e.id => Ok(s),
            _ => Err(ScanError::NotFound(format!("scan {id}"))),
        }
    }

    /// Endpoint `name`'s scans, newest first.
    pub async fn list(&self, name: &str, limit: usize) -> Result<Vec<ScanRecord>, ScanError> {
        let e = self.endpoint(name)?;
        Ok(self.store.list(&e.id, limit).await?)
    }

    /// The newest completed scan of endpoint `name`.
    pub async fn last_completed(&self, name: &str) -> Result<Option<ScanRecord>, ScanError> {
        Ok(self
            .list(name, self.config.keep.max(1))
            .await?
            .into_iter()
            .find(|s| s.state == ScanState::Completed))
    }

    /// Scans queued or running on any endpoint (the console's activity
    /// chip).
    pub async fn live_count(&self) -> usize {
        self.store.live().await.map_or(0, |v| v.len())
    }

    /// Pauses: a queued scan at once, a running one at its next page.
    pub async fn pause(&self, name: &str, id: &str) -> Result<ScanRecord, ScanError> {
        let scan = self.get_for(name, id).await?;
        match self
            .store
            .transition(id, &[ScanState::Queued], ScanState::Paused)
            .await
        {
            Ok(s) => {
                self.cancel_job(&scan).await;
                Ok(s)
            }
            Err(ScanStoreError::WrongState(ScanState::Running)) => {
                Ok(self.store.request(id, ScanRequest::Pause).await?)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Resumes a paused scan from its cursor.
    pub async fn resume(&self, name: &str, id: &str) -> Result<ScanRecord, ScanError> {
        self.get_for(name, id).await?;
        self.store
            .transition(id, &[ScanState::Paused], ScanState::Queued)
            .await?;
        self.enqueue(id).await?;
        self.get(id).await
    }

    /// Cancels: a queued or paused scan at once, a running one at its next
    /// page. The counts so far stay readable.
    pub async fn cancel(&self, name: &str, id: &str) -> Result<ScanRecord, ScanError> {
        let scan = self.get_for(name, id).await?;
        match self
            .store
            .transition(
                id,
                &[ScanState::Queued, ScanState::Paused],
                ScanState::Cancelled,
            )
            .await
        {
            Ok(s) => {
                self.cancel_job(&scan).await;
                Ok(s)
            }
            Err(ScanStoreError::WrongState(ScanState::Running)) => {
                Ok(self.store.request(id, ScanRequest::Cancel).await?)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// A page of a scan's failing resources.
    pub async fn failures(
        &self,
        name: &str,
        id: &str,
        filter: &FailureFilter,
        offset: u64,
        limit: u64,
    ) -> Result<FailurePage, ScanError> {
        self.get_for(name, id).await?;
        Ok(self
            .store
            .failures(id, filter, offset, limit.clamp(1, 1000))
            .await?)
    }

    /// Every failing resource matching `filter` (exports).
    pub async fn all_failures(
        &self,
        name: &str,
        id: &str,
        filter: &FailureFilter,
    ) -> Result<Vec<FailingResource>, ScanError> {
        self.get_for(name, id).await?;
        let mut out = Vec::new();
        loop {
            let page = self
                .store
                .failures(id, filter, out.len() as u64, 1000)
                .await?;
            let n = page.items.len();
            out.extend(page.items);
            if n < 1000 {
                return Ok(out);
            }
        }
    }

    // ---------------------------------------------------------------
    // Workers
    // ---------------------------------------------------------------

    async fn worker_loop(self: Arc<Self>, worker: WorkerId) {
        let mut last_sweep = Instant::now();
        while !self.shutdown.load(Ordering::Relaxed) {
            match self.work_next(&worker).await {
                Ok(true) => {}
                Ok(false) => {
                    if last_sweep.elapsed() >= self.config.lease {
                        last_sweep = Instant::now();
                        self.sweep_orphans().await;
                    }
                    let _ =
                        tokio::time::timeout(self.config.idle_poll, self.queued.notified()).await;
                }
                Err(e) => {
                    tracing::warn!(error = %e, "validation scan worker: claim failed");
                    tokio::time::sleep(self.config.idle_poll).await;
                }
            }
        }
    }

    /// Claims and works one scan; `Ok(false)` when nothing was claimable.
    /// Public for tests, which drive workers by hand.
    pub async fn work_next(&self, worker: &WorkerId) -> Result<bool, ScanError> {
        let Some((lease, payload)) = self
            .cluster
            .claim_next(JobKind::ValidationScan, worker, self.config.lease)
            .await
            .map_err(|e| ScanError::Unavailable(e.to_string()))?
        else {
            return Ok(false);
        };
        let scan_id = payload
            .get("scanId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.work(lease, &scan_id).await;
        Ok(true)
    }

    /// A queued scan whose cluster job is gone (a crash between recording
    /// and enqueueing, or a cancelled job) gets a new one; a running scan
    /// whose job ended without it is re-queued.
    async fn sweep_orphans(&self) {
        let Ok(live) = self.store.live().await else {
            return;
        };
        let stale =
            Utc::now() - chrono::Duration::from_std(self.config.lease * 2).unwrap_or_default();
        for scan in live.into_iter().filter(|s| s.updated_at < stale) {
            let alive = match &scan.cluster_job_id {
                None => false,
                Some(cj) => matches!(
                    self.cluster
                        .get_status(&queue_tenant(), &ClusterJobId::from_string(cj.clone()))
                        .await,
                    Ok(Some(rec)) if !rec.state.is_terminal()
                ),
            };
            if alive {
                continue;
            }
            if scan.state == ScanState::Running
                && self
                    .store
                    .transition(&scan.id, &[ScanState::Running], ScanState::Queued)
                    .await
                    .is_err()
            {
                continue;
            }
            tracing::info!(scan = %scan.id, "re-enqueueing an orphaned validation scan");
            if let Err(e) = self.enqueue(&scan.id).await {
                tracing::warn!(scan = %scan.id, error = %e, "re-enqueueing failed");
            }
        }
    }

    async fn work(&self, lease: ClusterJobLease, scan_id: &str) {
        let token = lease.fencing_token as i64;
        let cj = lease.job_id.as_str().to_string();
        let scan = match self.store.begin(scan_id, &cj, token).await {
            Ok(s) => s,
            Err(ScanStoreError::LeaseLost) | Err(ScanStoreError::NotFound) => {
                // Paused, cancelled or superseded before we got here.
                let _ = self
                    .cluster
                    .complete(&lease, json!({"superseded": true}))
                    .await;
                return;
            }
            Err(e) => {
                tracing::warn!(scan = scan_id, error = %e, "validation scan: begin failed");
                let _ = self.cluster.release(lease).await;
                return;
            }
        };
        let Some(endpoint) = self.endpoint_by_id(&scan.endpoint_id) else {
            let why = "the endpoint no longer exists";
            let _ = self
                .store
                .finish(scan_id, &cj, token, ScanState::Failed, Some(why))
                .await;
            let _ = self.cluster.fail(&lease, why).await;
            return;
        };
        let Some(engine) = self.engine.get().cloned() else {
            let _ = self.cluster.release(lease).await;
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let beat = {
            let cluster = Arc::clone(&self.cluster);
            let lease = lease.clone();
            let stop = stop.clone();
            let period = self.config.heartbeat;
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(period).await;
                    match cluster.heartbeat(&lease).await {
                        Err(ClusterLeaseError::LeaseLost { .. }) => {
                            stop.store(true, Ordering::Relaxed);
                            break;
                        }
                        Err(e) => tracing::warn!(error = %e, "validation scan heartbeat failed"),
                        Ok(_) => {}
                    }
                }
            })
        };
        let result = self
            .execute(&scan, &endpoint, engine.as_ref(), &cj, token, &stop)
            .await;
        beat.abort();
        match result {
            Ok(state) => {
                match self.store.finish(scan_id, &cj, token, state, None).await {
                    Ok(()) => {
                        let _ = self.cluster.complete(&lease, json!({"state": state})).await;
                    }
                    Err(e) => {
                        tracing::info!(scan = scan_id, error = %e, "validation scan: finish refused");
                    }
                }
                tracing::info!(scan = scan_id, state = %state, "validation scan stopped");
            }
            Err(Stop::Shutdown) => {
                let _ = self.cluster.release(lease).await;
            }
            Err(Stop::LeaseLost) => {
                tracing::info!(scan = scan_id, "validation scan: lease lost, stopping");
            }
            Err(Stop::Failed(msg)) => {
                tracing::warn!(scan = scan_id, error = %msg, "validation scan failed");
                let _ = self
                    .store
                    .finish(scan_id, &cj, token, ScanState::Failed, Some(&msg))
                    .await;
                let _ = self.cluster.fail(&lease, &msg).await;
            }
        }
    }

    /// Works a scan from its cursor to the end or to a pause / cancel;
    /// returns the state to finish it in.
    async fn execute(
        &self,
        scan: &ScanRecord,
        endpoint: &Arc<Endpoint>,
        engine: &dyn ScanEngine,
        cj: &str,
        token: i64,
        stop: &AtomicBool,
    ) -> Result<ScanState, Stop> {
        let limits = scan.limits;
        let mut cursor = scan.cursor.clone();
        let mut counters = scan.counters.clone();
        let checkpoint = |cursor: ScanCursor,
                          counters: ScanCounters,
                          failures: Vec<FailingResource>| async move {
            self.store
                .checkpoint(
                    &scan.id,
                    cj,
                    token,
                    &cursor,
                    &counters,
                    &failures,
                    limits.max_failures,
                )
                .await
        };
        let acted = |requested: Option<ScanRequest>| match requested {
            Some(ScanRequest::Pause) => Some(ScanState::Paused),
            Some(ScanRequest::Cancel) => Some(ScanState::Cancelled),
            None => None,
        };
        let store_err = |e: ScanStoreError| match e {
            ScanStoreError::LeaseLost | ScanStoreError::NotFound => Stop::LeaseLost,
            other => Stop::Failed(other.to_string()),
        };

        if !cursor.planned {
            let until = Utc::now();
            let plan = engine
                .plan(endpoint, &scan.spec.resource_types, until)
                .await
                .map_err(Stop::Failed)?;
            let (skipped, plan): (Vec<_>, Vec<_>) = plan
                .into_iter()
                .partition(|(t, _)| scan.spec.exclude_audit_events && t == AUDIT_EVENT);
            counters.skipped_audit_events = skipped.iter().map(|(_, n)| n).sum();
            cursor = ScanCursor {
                planned: true,
                types: plan.iter().map(|(t, _)| t.clone()).collect(),
                type_index: 0,
                after: None,
                until: Some(until),
            };
            counters.planned = plan.iter().map(|(_, n)| n).sum();
            for (t, n) in &plan {
                counters.by_type.entry(t.clone()).or_default().planned = *n;
            }
            let ack = checkpoint(cursor.clone(), counters.clone(), Vec::new())
                .await
                .map_err(store_err)?;
            if let Some(s) = acted(ack.requested) {
                return Ok(s);
            }
        }
        let until = cursor.until.unwrap_or_else(Utc::now);
        // Loaded once per run (a resumed or reclaimed scan reloads it).
        let packaged = if scan.spec.exclude_package_resources {
            engine
                .package_resources(endpoint)
                .await
                .map_err(|e| Stop::Failed(format!("listing package resources: {e}")))?
        } else {
            HashSet::new()
        };

        loop {
            if self.shutdown.load(Ordering::Relaxed) {
                return Err(Stop::Shutdown);
            }
            if stop.load(Ordering::Relaxed) {
                return Err(Stop::LeaseLost);
            }
            let Some(rt) = cursor.current_type().map(str::to_string) else {
                return Ok(ScanState::Completed);
            };
            let started = Instant::now();
            // The endpoint's current configuration: a settings change while
            // the scan runs applies from the next page on.
            let current = self
                .endpoint_by_id(&endpoint.id)
                .unwrap_or_else(|| Arc::clone(endpoint));
            let page = engine
                .page(
                    &current,
                    &rt,
                    cursor.after.as_deref(),
                    until,
                    limits.page_size,
                )
                .await
                .map_err(|e| Stop::Failed(format!("reading {rt}: {e}")))?;
            let n = page.items.len();
            let exclude = scan.spec.exclude_package_resources;
            let (skip, items): (Vec<_>, Vec<_>) = page.items.into_iter().partition(|item| {
                (!packaged.is_empty() && packaged.contains(&(rt.clone(), item.id.clone())))
                    || (exclude && crate::model::is_builtin_definition(&rt, item.resource.as_ref()))
            });
            for _ in &skip {
                counters.add_skipped_package(&rt);
            }
            let results: Vec<_> = futures::stream::iter(items.into_iter().map(|item| {
                let ep = Arc::clone(&current);
                let rt = rt.clone();
                async move {
                    let issues = match item.resource {
                        Some(r) => Some(engine.validate(ep, &rt, r).await),
                        None => None,
                    };
                    (item.id, item.version_id, issues)
                }
            }))
            .buffered(limits.concurrency.max(1) as usize)
            .collect()
            .await;
            let mut failures = Vec::new();
            for (id, version, issues) in results {
                match issues {
                    None => counters.add_unreadable(&rt),
                    Some(issues) => {
                        counters.add(&rt, &issues);
                        if issues.iter().any(|i| i.is_error()) {
                            failures.push(FailingResource::from_issues(
                                &rt,
                                &id,
                                version,
                                &issues,
                                limits.issues_per_resource as usize,
                            ));
                        }
                    }
                }
            }
            match page.next {
                Some(next) if n > 0 => cursor.after = Some(next),
                _ => {
                    cursor.type_index += 1;
                    cursor.after = None;
                }
            }
            let ack = checkpoint(cursor.clone(), counters.clone(), failures)
                .await
                .map_err(store_err)?;
            if let Some(s) = acted(ack.requested) {
                return Ok(s);
            }
            if limits.max_per_second > 0 && n > 0 {
                let budget = Duration::from_secs_f64(n as f64 / f64::from(limits.max_per_second));
                if let Some(rest) = budget.checked_sub(started.elapsed()) {
                    tokio::time::sleep(rest).await;
                }
            }
        }
    }
}

/// Checks and de-duplicates requested resource type names.
fn normalise_types(types: &[String]) -> Result<Vec<String>, ScanError> {
    let mut out: Vec<String> = Vec::new();
    for t in types.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        let ok = t.len() <= 64
            && t.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && t.chars().all(|c| c.is_ascii_alphanumeric());
        if !ok {
            return Err(ScanError::Invalid(format!("'{t}' is not a resource type")));
        }
        if !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_checked() {
        assert_eq!(
            normalise_types(&["Patient".into(), " Patient ".into(), "".into()]).unwrap(),
            vec!["Patient"]
        );
        assert!(normalise_types(&["patient".into()]).is_err());
        assert!(normalise_types(&["Pat ient".into()]).is_err());
    }
}
