//! Background package jobs: plan (dry run), install and uninstall.
//!
//! Jobs live in memory (the last [`MAX_JOBS`] are kept); what a job did is
//! durable in the package registry, so a restart loses only the progress
//! view. Install and uninstall jobs run one at a time — they share storage
//! and the terminology server — while plan jobs run freely. Cancellation is
//! cooperative: the running job checks the flag between resources and
//! stops, leaving whatever it had already written recorded against the
//! package (status `cancelled`) so an uninstall can clean it up.
//!
//! A finished plan job (a preview: nothing was installed) can be
//! *discarded*: it is marked `discardedAt`, kept in the list, and can no
//! longer be continued into an install or retried. Install and uninstall
//! jobs cannot be discarded — what they did is in the registry.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, Utc};
use helios_persistence::core::package_jobs::{PackageJobCoordinator, PackageJobRecord};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::explain::{ErrorCode, Explained};

/// Jobs remembered.
pub const MAX_JOBS: usize = 50;
/// Log lines kept per job.
const MAX_LOG: usize = 400;
/// Error details kept per job.
const MAX_ERRORS: usize = 1000;

/// Job kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobKind {
    /// Dry run: resolve and count.
    Plan,
    /// Install a plan.
    Install,
    /// Remove a package.
    Uninstall,
}

/// Job lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobStatus {
    /// Waiting for the install lock.
    Queued,
    /// Running.
    Running,
    /// Finished without errors.
    Succeeded,
    /// Finished, some resources failed.
    CompletedWithErrors,
    /// Stopped by an error.
    Failed,
    /// Stopped on request.
    Cancelled,
}

impl JobStatus {
    /// Whether the job is over.
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }
}

/// Per-type counters for one package.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeCount {
    /// Written (HFS) or imported (HTS).
    pub written: u64,
    /// Failed.
    pub failed: u64,
    /// Not written (examples off, unchanged owner, …).
    pub skipped: u64,
}

/// One failure (or, in `warnings`, one non-fatal problem).
///
/// `code`, `details` and `retryable` explain it ([`crate::explain`]); they
/// are absent on entries recorded before they existed and on the few
/// problems nothing classifies, so readers treat them as optional.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobError {
    /// `name#version`.
    pub package: String,
    /// `Type/id` (or a description of the batch).
    pub resource: String,
    /// Why (the raw message).
    pub message: String,
    /// The stable cause code (`resource_type_not_in_version`, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<ErrorCode>,
    /// The facts an explanation needs: resource type, FHIR releases, the
    /// file inside the package (`path`), whether it is an example, ….
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    /// Trying again can succeed without changing anything (an outage).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retryable: bool,
}

impl JobError {
    fn new(package: &str, resource: String, message: String, explained: Option<Explained>) -> Self {
        let (code, details) = match explained {
            Some(e) => {
                let details = (!e.details.is_empty()).then(|| e.details_json());
                (Some(e.code), details)
            }
            None => (None, None),
        };
        Self {
            package: package.to_string(),
            resource,
            message,
            retryable: code.is_some_and(ErrorCode::retryable),
            code,
            details,
        }
    }
}

/// The observable state of a job.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    /// Job id.
    pub id: String,
    /// Kind.
    pub kind: JobKind,
    /// The requested package (`name#version`).
    pub package: String,
    /// Tenant.
    pub tenant: String,
    /// Status.
    pub status: JobStatus,
    /// Human-readable phase ("downloading", "writing", …).
    pub phase: String,
    /// The package being processed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// Packages in the job.
    pub packages_total: u64,
    /// Packages finished.
    pub packages_done: u64,
    /// Resources in the job (known once the packages are read).
    pub resources_total: u64,
    /// Resources processed.
    pub resources_done: u64,
    /// `name#version` → resource type → counts.
    pub counts: BTreeMap<String, BTreeMap<String, TypeCount>>,
    /// Failures (capped).
    pub errors: Vec<JobError>,
    /// Errors beyond the cap.
    pub errors_dropped: u64,
    /// Non-fatal problems: a dependency that could not be installed, a
    /// terminology resource the terminology server kept its own copy of, …
    /// (capped like `errors`).
    pub warnings: Vec<JobError>,
    /// Recent log lines.
    pub log: VecDeque<String>,
    /// Who asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    /// Created.
    pub created_at: DateTime<Utc>,
    /// Started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    /// Finished.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    /// Kind-specific result (the plan, or the install/uninstall report).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// The request that created the job.
    pub request: Value,
    /// The FHIR release the job installs into (`R4`, `R4B`, …): the
    /// release of the endpoint that owns the tenant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fhir_version: Option<String>,
    /// The job this one retries (`POST /admin/packages/jobs/{id}/retry`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    /// When the preview was discarded (plan jobs only,
    /// `POST /admin/packages/jobs/{id}/discard`): nothing can be installed
    /// from it any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded_at: Option<DateTime<Utc>>,
    /// Who discarded it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discarded_by: Option<String>,
    /// The preview (plan job) an install continues (`planJob` of its
    /// request), or the earlier preview a re-plan replaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_job: Option<String>,
    /// Plan jobs: the install job started from this preview. A consumed
    /// preview is over — it cannot be continued again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_by: Option<String>,
    /// When the install started from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_at: Option<DateTime<Utc>>,
    /// Plan jobs: the newer preview (a re-plan with other options or
    /// another version) or install that replaced this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// When it was replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_at: Option<DateTime<Utc>>,
}

impl JobView {
    /// A preview that is over: discarded, installed from (consumed) or
    /// replaced by a newer one (superseded). Never continued, never offered.
    pub fn preview_closed(&self) -> bool {
        self.discarded_at.is_some() || self.consumed_at.is_some() || self.superseded_at.is_some()
    }
}

/// How a preview ended without being discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewEnd {
    /// An install was started from it (`by` = the install job).
    Consumed,
    /// A newer preview or install replaced it (`by` = that job).
    Superseded,
}

/// Marks the finished, still open preview `view` as ended by job `by`.
/// `true` when it changed.
fn end_view(view: &mut JobView, end: PreviewEnd, by: &str) -> bool {
    if view.kind != JobKind::Plan || view.preview_closed() || view.id == by {
        return false;
    }
    let now = Utc::now();
    match end {
        PreviewEnd::Consumed => {
            view.consumed_by = Some(by.to_string());
            view.consumed_at = Some(now);
        }
        PreviewEnd::Superseded => {
            view.superseded_by = Some(by.to_string());
            view.superseded_at = Some(now);
        }
    }
    view.log.push_back(format!(
        "{} preview {} by job {by}",
        now.format("%H:%M:%S"),
        if end == PreviewEnd::Consumed {
            "installed"
        } else {
            "replaced"
        }
    ));
    while view.log.len() > MAX_LOG {
        view.log.pop_front();
    }
    true
}

/// Why a job cannot be discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardRefusal {
    /// Only plan jobs (previews) can be discarded; this one is an install or
    /// an uninstall.
    NotAPreview(JobKind),
    /// The plan is still running (cancel it instead).
    Running,
}

/// Marks `view` discarded. `Ok(true)` when it was not already.
fn discard_view(view: &mut JobView, by: Option<&str>) -> Result<bool, DiscardRefusal> {
    if view.kind != JobKind::Plan {
        return Err(DiscardRefusal::NotAPreview(view.kind));
    }
    if !view.status.is_terminal() {
        return Err(DiscardRefusal::Running);
    }
    if view.preview_closed() {
        return Ok(false);
    }
    view.discarded_at = Some(Utc::now());
    view.discarded_by = by.map(str::to_string);
    view.log.push_back(format!(
        "{} preview discarded{}",
        Utc::now().format("%H:%M:%S"),
        by.map(|b| format!(" by {b}")).unwrap_or_default()
    ));
    while view.log.len() > MAX_LOG {
        view.log.pop_front();
    }
    Ok(true)
}

/// A job handle shared between the runner and readers.
pub struct Job {
    state: Mutex<JobView>,
    cancel: AtomicBool,
    /// Bumped on every state change; the cluster mirror writes a job only
    /// when it moved since the last write.
    version: AtomicU64,
}

impl Job {
    /// A snapshot of the state.
    pub fn view(&self) -> JobView {
        self.state.lock().expect("job state").clone()
    }

    /// Requests cancellation. Returns `false` when the job is already over.
    pub fn cancel(&self) -> bool {
        let state = self.state.lock().expect("job state");
        if state.status.is_terminal() {
            return false;
        }
        self.cancel.store(true, Ordering::SeqCst);
        true
    }

    /// Discards a finished preview (plan job). Returns the new state and
    /// whether it was discarded now (`false`: it already was).
    pub fn discard(&self, by: Option<&str>) -> Result<(JobView, bool), DiscardRefusal> {
        let mut state = self.state.lock().expect("job state");
        let now = discard_view(&mut state, by)?;
        let view = state.clone();
        drop(state);
        if now {
            self.version.fetch_add(1, Ordering::SeqCst);
        }
        Ok((view, now))
    }

    /// Ends a preview (plan job) as consumed or superseded by job `by`.
    /// `true` when it changed (it was an open preview).
    pub fn end_preview(&self, end: PreviewEnd, by: &str) -> bool {
        let mut state = self.state.lock().expect("job state");
        let now = end_view(&mut state, end, by);
        drop(state);
        if now {
            self.version.fetch_add(1, Ordering::SeqCst);
        }
        now
    }

    /// Whether cancellation was requested.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Mutates the state.
    pub fn update(&self, f: impl FnOnce(&mut JobView)) {
        f(&mut self.state.lock().expect("job state"));
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    /// Appends a log line (timestamped).
    pub fn log(&self, line: impl Into<String>) {
        let line = format!("{} {}", Utc::now().format("%H:%M:%S"), line.into());
        self.update(|s| {
            s.log.push_back(line);
            while s.log.len() > MAX_LOG {
                s.log.pop_front();
            }
        });
    }

    /// Sets the phase (and logs it).
    pub fn phase(&self, phase: impl Into<String>) {
        let phase = phase.into();
        self.log(phase.clone());
        self.update(|s| s.phase = phase);
    }

    /// Records a failure.
    pub fn error(&self, package: &str, resource: impl Into<String>, message: impl Into<String>) {
        self.push_error(JobError::new(
            package,
            resource.into(),
            message.into(),
            None,
        ));
    }

    /// Records a failure with its cause code and details.
    pub fn error_explained(
        &self,
        package: &str,
        resource: impl Into<String>,
        message: impl Into<String>,
        explained: Explained,
    ) {
        self.push_error(JobError::new(
            package,
            resource.into(),
            message.into(),
            Some(explained),
        ));
    }

    fn push_error(&self, error: JobError) {
        self.update(|s| {
            if s.errors.len() < MAX_ERRORS {
                s.errors.push(error);
            } else {
                s.errors_dropped += 1;
            }
        });
    }

    /// Records a warning: kept in `warnings`, logged on the job and in the
    /// server log.
    pub fn warn(&self, package: &str, resource: impl Into<String>, message: impl Into<String>) {
        self.push_warning(JobError::new(
            package,
            resource.into(),
            message.into(),
            None,
        ));
    }

    /// Records a warning with its cause code and details (a skipped item:
    /// an example of another FHIR release, a dependency that is missing).
    pub fn warn_explained(
        &self,
        package: &str,
        resource: impl Into<String>,
        message: impl Into<String>,
        explained: Explained,
    ) {
        self.push_warning(JobError::new(
            package,
            resource.into(),
            message.into(),
            Some(explained),
        ));
    }

    fn push_warning(&self, warning: JobError) {
        let (package, resource, message) = (&warning.package, &warning.resource, &warning.message);
        tracing::warn!(package = %package, resource = %resource, "package job warning: {message}");
        self.log(format!("warning: {package} {resource}: {message}"));
        self.update(|s| {
            if s.warnings.len() < MAX_ERRORS {
                s.warnings.push(warning);
            }
        });
    }

    /// Bumps one counter.
    pub fn count(&self, package: &str, resource_type: &str, f: impl FnOnce(&mut TypeCount)) {
        self.update(|s| {
            f(s.counts
                .entry(package.to_string())
                .or_default()
                .entry(resource_type.to_string())
                .or_default())
        });
    }

    /// Marks the job running.
    pub fn start(&self) {
        self.update(|s| {
            s.status = JobStatus::Running;
            s.started_at = Some(Utc::now());
        });
    }

    /// Ends the job.
    pub fn finish(&self, status: JobStatus, result: Option<Value>) {
        self.update(|s| {
            s.status = status;
            s.finished_at = Some(Utc::now());
            s.phase = match status {
                JobStatus::Succeeded => "done".into(),
                JobStatus::CompletedWithErrors => "done with errors".into(),
                JobStatus::Failed => "failed".into(),
                JobStatus::Cancelled => "cancelled".into(),
                _ => s.phase.clone(),
            };
            if result.is_some() {
                s.result = result;
            }
        });
    }
}

/// The in-memory job table, optionally mirrored to the shared database so
/// any instance of a cluster can report and cancel any job.
#[derive(Default)]
pub struct JobTable {
    jobs: Mutex<VecDeque<Arc<Job>>>,
    /// Cluster mirror and this instance's id.
    mirror: OnceLock<(Arc<dyn PackageJobCoordinator>, String)>,
}

/// How often the owner writes its jobs' progress to the shared mirror and
/// reads their cancel flags.
const MIRROR_INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);

fn record_of(view: &JobView, owner: &str) -> PackageJobRecord {
    let kind = serde_json::to_value(view.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let status = serde_json::to_value(view.status)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    PackageJobRecord {
        id: view.id.clone(),
        tenant: view.tenant.clone(),
        kind,
        status,
        terminal: view.status.is_terminal(),
        view: serde_json::to_value(view).unwrap_or(Value::Null),
        cancel_requested: false,
        owner: owner.to_string(),
        updated_at: Utc::now(),
    }
}

impl JobTable {
    /// Registers a new queued job.
    pub fn create(
        &self,
        kind: JobKind,
        package: &str,
        tenant: &str,
        request: Value,
        requested_by: Option<String>,
    ) -> Arc<Job> {
        let job = Arc::new(Job {
            state: Mutex::new(JobView {
                id: uuid::Uuid::new_v4().to_string(),
                kind,
                package: package.to_string(),
                tenant: tenant.to_string(),
                status: JobStatus::Queued,
                phase: "queued".into(),
                current: None,
                packages_total: 0,
                packages_done: 0,
                resources_total: 0,
                resources_done: 0,
                counts: BTreeMap::new(),
                errors: Vec::new(),
                errors_dropped: 0,
                warnings: Vec::new(),
                log: VecDeque::new(),
                requested_by,
                created_at: Utc::now(),
                started_at: None,
                finished_at: None,
                result: None,
                request,
                fhir_version: None,
                retry_of: None,
                discarded_at: None,
                discarded_by: None,
                plan_job: None,
                consumed_by: None,
                consumed_at: None,
                superseded_by: None,
                superseded_at: None,
            }),
            cancel: AtomicBool::new(false),
            version: AtomicU64::new(1),
        });
        let mut jobs = self.jobs.lock().expect("job table");
        jobs.push_front(Arc::clone(&job));
        // Drop the oldest finished jobs beyond the cap; never a running one.
        while jobs.len() > MAX_JOBS {
            match jobs.iter().rposition(|j| j.view().status.is_terminal()) {
                Some(i) => {
                    jobs.remove(i);
                }
                None => break,
            }
        }
        job
    }

    /// One job.
    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs
            .lock()
            .expect("job table")
            .iter()
            .find(|j| j.view().id == id)
            .cloned()
    }

    /// Every job, newest first.
    pub fn list(&self) -> Vec<JobView> {
        self.jobs
            .lock()
            .expect("job table")
            .iter()
            .map(|j| j.view())
            .collect()
    }

    /// Mirrors every job to the shared database from now on, and starts the
    /// task that writes progress and picks up cancels requested through other
    /// instances. Only the first call takes effect.
    pub fn attach_mirror(
        self: &Arc<Self>,
        coordinator: Arc<dyn PackageJobCoordinator>,
        owner: String,
    ) {
        if self.mirror.set((coordinator, owner)).is_err() {
            return;
        }
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let table = Arc::clone(self);
        tokio::spawn(async move {
            let mut written: HashMap<String, u64> = HashMap::new();
            loop {
                tokio::time::sleep(MIRROR_INTERVAL).await;
                table.flush_mirror(&mut written).await;
            }
        });
    }

    /// One mirror pass: write jobs that changed, adopt remote cancels.
    async fn flush_mirror(&self, written: &mut HashMap<String, u64>) {
        let Some((coordinator, owner)) = self.mirror.get() else {
            return;
        };
        let jobs: Vec<Arc<Job>> = self
            .jobs
            .lock()
            .expect("job table")
            .iter()
            .cloned()
            .collect();
        for job in jobs {
            let version = job.version.load(Ordering::SeqCst);
            let view = job.view();
            if written.get(&view.id) != Some(&version) {
                match coordinator.save_job(&record_of(&view, owner)).await {
                    Ok(()) => {
                        written.insert(view.id.clone(), version);
                    }
                    Err(e) => {
                        tracing::warn!(job = %view.id, error = %e, "mirroring a package job failed")
                    }
                }
            }
            if !view.status.is_terminal()
                && !job.cancelled()
                && coordinator
                    .cancel_requested(&view.id)
                    .await
                    .unwrap_or(false)
            {
                job.cancel();
                job.log("cancel requested through another instance");
            }
        }
        let live: std::collections::HashSet<String> = self
            .jobs
            .lock()
            .expect("job table")
            .iter()
            .map(|j| j.view().id)
            .collect();
        written.retain(|id, _| live.contains(id));
    }

    /// One job's state, from this instance or — in a cluster — the shared
    /// mirror (a job another instance runs).
    pub async fn view_shared(&self, id: &str) -> Option<JobView> {
        if let Some(job) = self.get(id) {
            return Some(job.view());
        }
        let (coordinator, _) = self.mirror.get()?;
        match coordinator.load_job(id).await {
            Ok(Some(record)) => serde_json::from_value(record.view).ok(),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(job = %id, error = %e, "reading a mirrored package job failed");
                None
            }
        }
    }

    /// Every job this instance or (in a cluster) any other knows, newest
    /// first, at most [`MAX_JOBS`].
    pub async fn list_shared(&self) -> Vec<JobView> {
        let mut views = self.list();
        if let Some((coordinator, _)) = self.mirror.get() {
            match coordinator.list_jobs(MAX_JOBS).await {
                Ok(records) => {
                    let known: std::collections::HashSet<String> =
                        views.iter().map(|v| v.id.clone()).collect();
                    // A preview of ours discarded through another instance.
                    for record in records.iter().filter(|r| known.contains(&r.id)) {
                        if let Some(view) = self.adopt_discard(&record.view) {
                            if let Some(v) = views.iter_mut().find(|v| v.id == view.id) {
                                *v = view;
                            }
                        }
                    }
                    views.extend(
                        records
                            .into_iter()
                            .filter(|r| !known.contains(&r.id))
                            .filter_map(|r| serde_json::from_value::<JobView>(r.view).ok()),
                    );
                }
                Err(e) => tracing::warn!(error = %e, "listing mirrored package jobs failed"),
            }
        }
        views.sort_by_key(|view| std::cmp::Reverse(view.created_at));
        views.truncate(MAX_JOBS);
        views
    }

    /// Requests cancellation of a job running here or on another instance.
    /// `None` when the job is unknown; otherwise whether the request was
    /// accepted (the job was still running) and its current state.
    pub async fn cancel_shared(&self, id: &str) -> Option<(bool, JobView)> {
        if let Some(job) = self.get(id) {
            let accepted = job.cancel();
            return Some((accepted, job.view()));
        }
        let (coordinator, _) = self.mirror.get()?;
        let accepted = coordinator.request_cancel(id).await.unwrap_or(false);
        let view = self.view_shared(id).await?;
        Some((accepted, view))
    }

    /// Applies a discard recorded in the shared mirror (`record` = a mirrored
    /// view) to the local job of the same id; the new local view when it
    /// changed.
    fn adopt_discard(&self, record: &Value) -> Option<JobView> {
        let remote: JobView = serde_json::from_value(record.clone()).ok()?;
        if !remote.preview_closed() {
            return None;
        }
        let job = self.get(&remote.id)?;
        if job.view().preview_closed() {
            return None;
        }
        job.update(|s| {
            s.discarded_at = remote.discarded_at;
            s.discarded_by = remote.discarded_by;
            s.consumed_by = remote.consumed_by;
            s.consumed_at = remote.consumed_at;
            s.superseded_by = remote.superseded_by;
            s.superseded_at = remote.superseded_at;
        });
        Some(job.view())
    }

    /// One job's current state for a decision (may it be continued?): the
    /// local job with any discard made through another instance applied, or
    /// the mirrored state of a job another instance ran.
    pub async fn view_fresh(&self, id: &str) -> Option<JobView> {
        let local = self.get(id).map(|j| j.view());
        match (&local, self.mirror.get()) {
            (Some(view), Some((coordinator, _))) if !view.preview_closed() => {
                if let Ok(Some(record)) = coordinator.load_job(id).await {
                    if let Some(view) = self.adopt_discard(&record.view) {
                        return Some(view);
                    }
                }
                local
            }
            (Some(_), _) => local,
            (None, _) => self.view_shared(id).await,
        }
    }

    /// Discards a finished preview running here or (in a cluster) mirrored
    /// from another instance. `None` when the job is unknown; otherwise the
    /// new state and whether it was discarded now.
    pub async fn discard_shared(
        &self,
        id: &str,
        by: Option<&str>,
    ) -> Option<Result<(JobView, bool), DiscardRefusal>> {
        if let Some(job) = self.get(id) {
            return Some(job.discard(by));
        }
        let (coordinator, _) = self.mirror.get()?;
        let mut record = match coordinator.load_job(id).await {
            Ok(Some(record)) => record,
            Ok(None) => return None,
            Err(e) => {
                tracing::warn!(job = %id, error = %e, "reading a mirrored package job failed");
                return None;
            }
        };
        let mut view: JobView = serde_json::from_value(record.view.clone()).ok()?;
        let now = match discard_view(&mut view, by) {
            Ok(now) => now,
            Err(refusal) => return Some(Err(refusal)),
        };
        if now {
            record.view = serde_json::to_value(&view).unwrap_or(Value::Null);
            record.updated_at = Utc::now();
            if let Err(e) = coordinator.save_job(&record).await {
                tracing::warn!(job = %id, error = %e, "mirroring a discarded preview failed");
            }
        }
        Some(Ok((view, now)))
    }

    /// Ends the preview `id` (here or mirrored from another instance) as
    /// consumed / superseded by job `by`. `true` when it changed.
    pub async fn end_preview_shared(&self, id: &str, end: PreviewEnd, by: &str) -> bool {
        if let Some(job) = self.get(id) {
            return job.end_preview(end, by);
        }
        let Some((coordinator, _)) = self.mirror.get() else {
            return false;
        };
        let Ok(Some(mut record)) = coordinator.load_job(id).await else {
            return false;
        };
        let Ok(mut view) = serde_json::from_value::<JobView>(record.view.clone()) else {
            return false;
        };
        if !end_view(&mut view, end, by) {
            return false;
        }
        record.view = serde_json::to_value(&view).unwrap_or(Value::Null);
        record.updated_at = Utc::now();
        if let Err(e) = coordinator.save_job(&record).await {
            tracing::warn!(job = %id, error = %e, "mirroring an ended preview failed");
        }
        true
    }

    /// Whether an install or uninstall is queued or running.
    pub fn busy(&self) -> bool {
        self.jobs.lock().expect("job table").iter().any(|j| {
            let v = j.view();
            v.kind != JobKind::Plan && !v.status.is_terminal()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jobs_track_progress_cancel_and_eviction() {
        let table = JobTable::default();
        let job = table.create(JobKind::Install, "a#1", "default", json!({}), None);
        assert!(table.busy());
        job.start();
        job.count("a#1", "StructureDefinition", |c| c.written += 2);
        job.error("a#1", "StructureDefinition/x", "boom");
        for i in 0..(MAX_LOG + 10) {
            job.log(format!("line {i}"));
        }
        assert!(job.cancel());
        assert!(job.cancelled());
        job.finish(JobStatus::Cancelled, None);
        assert!(!job.cancel(), "a finished job cannot be cancelled again");
        let view = table.get(&job.view().id).unwrap().view();
        assert_eq!(view.counts["a#1"]["StructureDefinition"].written, 2);
        assert_eq!(view.errors.len(), 1);
        assert_eq!(view.log.len(), MAX_LOG);
        assert_eq!(view.phase, "cancelled");
        assert!(!table.busy());

        for _ in 0..(MAX_JOBS + 5) {
            let j = table.create(JobKind::Plan, "p#1", "default", json!({}), None);
            j.finish(JobStatus::Succeeded, None);
        }
        assert_eq!(table.list().len(), MAX_JOBS);
    }

    #[test]
    fn only_finished_previews_can_be_discarded() {
        let table = JobTable::default();
        let plan = table.create(JobKind::Plan, "a#1", "default", json!({}), None);
        assert_eq!(plan.discard(None).unwrap_err(), DiscardRefusal::Running);
        plan.finish(JobStatus::Succeeded, None);
        let (view, now) = plan.discard(Some("alice")).unwrap();
        assert!(now);
        assert!(view.discarded_at.is_some());
        assert_eq!(view.discarded_by.as_deref(), Some("alice"));
        let (again, now) = plan.discard(Some("bob")).unwrap();
        assert!(!now, "discarding twice is a no-op");
        assert_eq!(again.discarded_by.as_deref(), Some("alice"));
        assert!(
            again
                .log
                .back()
                .unwrap()
                .contains("preview discarded by alice")
        );

        let install = table.create(JobKind::Install, "a#1", "default", json!({}), None);
        install.finish(JobStatus::Succeeded, None);
        assert_eq!(
            install.discard(None).unwrap_err(),
            DiscardRefusal::NotAPreview(JobKind::Install)
        );
        let json = serde_json::to_value(table.get(&plan.view().id).unwrap().view()).unwrap();
        assert!(json["discardedAt"].is_string());
        assert_eq!(json["discardedBy"], "alice");
    }

    /// In-memory stand-in for the shared database (two tables sharing one of
    /// these behave like two instances sharing PostgreSQL).
    #[derive(Default)]
    struct FakeCoordinator {
        jobs: Mutex<HashMap<String, PackageJobRecord>>,
    }

    struct NoGuard;
    impl helios_persistence::core::package_jobs::InstallLockGuard for NoGuard {}

    #[async_trait::async_trait]
    impl PackageJobCoordinator for FakeCoordinator {
        async fn lock_installs(
            &self,
            _key: i32,
        ) -> helios_persistence::error::StorageResult<
            Box<dyn helios_persistence::core::package_jobs::InstallLockGuard>,
        > {
            Ok(Box::new(NoGuard))
        }
        async fn save_job(
            &self,
            job: &PackageJobRecord,
        ) -> helios_persistence::error::StorageResult<()> {
            let mut jobs = self.jobs.lock().unwrap();
            let cancel = jobs.get(&job.id).is_some_and(|j| j.cancel_requested);
            let mut job = job.clone();
            job.cancel_requested = cancel;
            jobs.insert(job.id.clone(), job);
            Ok(())
        }
        async fn load_job(
            &self,
            id: &str,
        ) -> helios_persistence::error::StorageResult<Option<PackageJobRecord>> {
            Ok(self.jobs.lock().unwrap().get(id).cloned())
        }
        async fn list_jobs(
            &self,
            _limit: usize,
        ) -> helios_persistence::error::StorageResult<Vec<PackageJobRecord>> {
            Ok(self.jobs.lock().unwrap().values().cloned().collect())
        }
        async fn request_cancel(&self, id: &str) -> helios_persistence::error::StorageResult<bool> {
            Ok(match self.jobs.lock().unwrap().get_mut(id) {
                Some(j) if !j.terminal => {
                    j.cancel_requested = true;
                    true
                }
                _ => false,
            })
        }
        async fn cancel_requested(
            &self,
            id: &str,
        ) -> helios_persistence::error::StorageResult<bool> {
            Ok(self
                .jobs
                .lock()
                .unwrap()
                .get(id)
                .is_some_and(|j| j.cancel_requested))
        }
    }

    /// A job run by instance A is visible from instance B, and a cancel
    /// requested through B reaches the job on A.
    #[tokio::test]
    async fn a_job_on_one_instance_is_seen_and_cancelled_through_another() {
        let shared = Arc::new(FakeCoordinator::default());
        let a = Arc::new(JobTable::default());
        let b = Arc::new(JobTable::default());
        a.mirror.set((shared.clone(), "a".into())).ok().unwrap();
        b.mirror.set((shared.clone(), "b".into())).ok().unwrap();

        let job = a.create(JobKind::Install, "pkg#1", "default", json!({}), None);
        job.start();
        job.count("pkg#1", "StructureDefinition", |c| c.written += 3);
        let id = job.view().id;
        assert!(b.view_shared(&id).await.is_none(), "not mirrored yet");

        let mut written = HashMap::new();
        a.flush_mirror(&mut written).await;
        let seen = b.view_shared(&id).await.expect("B sees A's job");
        assert_eq!(seen.status, JobStatus::Running);
        assert_eq!(seen.counts["pkg#1"]["StructureDefinition"].written, 3);
        assert_eq!(b.list_shared().await.len(), 1);

        let (accepted, _) = b.cancel_shared(&id).await.expect("known job");
        assert!(accepted);
        assert!(!job.cancelled(), "A learns of it on its next mirror pass");
        a.flush_mirror(&mut written).await;
        assert!(job.cancelled(), "the remote cancel reached the running job");

        job.finish(JobStatus::Cancelled, None);
        a.flush_mirror(&mut written).await;
        assert_eq!(
            b.view_shared(&id).await.unwrap().status,
            JobStatus::Cancelled
        );
        let (accepted, _) = b.cancel_shared(&id).await.unwrap();
        assert!(!accepted, "a finished job cannot be cancelled");
    }

    /// A preview A ran, discarded through B, is discarded on A too and in
    /// every instance's list.
    #[tokio::test]
    async fn a_preview_discarded_through_another_instance_is_discarded_everywhere() {
        let shared = Arc::new(FakeCoordinator::default());
        let a = Arc::new(JobTable::default());
        let b = Arc::new(JobTable::default());
        a.mirror.set((shared.clone(), "a".into())).ok().unwrap();
        b.mirror.set((shared.clone(), "b".into())).ok().unwrap();
        let plan = a.create(JobKind::Plan, "pkg#1", "default", json!({}), None);
        plan.finish(JobStatus::Succeeded, None);
        let id = plan.view().id;
        let mut written = HashMap::new();
        a.flush_mirror(&mut written).await;

        let (view, now) = b.discard_shared(&id, Some("bob")).await.unwrap().unwrap();
        assert!(now && view.discarded_at.is_some());
        assert!(b.list_shared().await[0].discarded_at.is_some());
        assert!(a.view_fresh(&id).await.unwrap().discarded_at.is_some());
        assert!(plan.view().discarded_at.is_some(), "adopted by the owner");
        assert!(a.list_shared().await[0].discarded_at.is_some());
        // The owner's next mirror pass keeps it discarded.
        a.flush_mirror(&mut written).await;
        assert!(b.view_shared(&id).await.unwrap().discarded_at.is_some());

        // A restarted instance (empty memory, same database) still sees it
        // discarded: the banner and Continue stay gone.
        let restarted = Arc::new(JobTable::default());
        restarted
            .mirror
            .set((shared.clone(), "a2".into()))
            .ok()
            .unwrap();
        let listed = restarted.list_shared().await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].discarded_by.as_deref(), Some("bob"));
        assert!(
            restarted
                .view_fresh(&id)
                .await
                .unwrap()
                .discarded_at
                .is_some()
        );
    }
}
