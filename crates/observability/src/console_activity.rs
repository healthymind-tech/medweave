//! Running background work of the FHIR server that the console's topbar
//! activity chip counts besides its own (terminology imports, sync runs,
//! validation scans, provisioning): IG package installs and removals and
//! search index rebuilds (`$reindex`), per tenant.
//!
//! The REST layer, which owns the package manager and the reindex driver,
//! installs one [`ActivitySource`] at startup ([`set_source`]); the web UI
//! reads it ([`active_jobs`]) without depending on the REST crate.

use std::sync::{Arc, RwLock};

/// What kind of work a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ActivityKind {
    /// An IG package install (not a preview).
    PackageInstall,
    /// An IG package removal.
    PackageRemove,
    /// A search index rebuild.
    Reindex,
}

/// One queued or running job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveJob {
    /// The tenant (endpoint storage) it works on.
    pub tenant: String,
    /// What it is.
    pub kind: ActivityKind,
    /// Its id (package job or reindex job).
    pub job_id: String,
}

/// Lists the queued and running jobs.
pub trait ActivitySource: Send + Sync {
    /// Every queued or running job, of every tenant.
    fn active_jobs(&self) -> Vec<ActiveJob>;
}

static SOURCE: RwLock<Option<Arc<dyn ActivitySource>>> = RwLock::new(None);

/// Installs the process's source (the most recent call wins).
pub fn set_source(source: Arc<dyn ActivitySource>) {
    *SOURCE.write().unwrap_or_else(|p| p.into_inner()) = Some(source);
}

/// Removes the source (tests).
#[doc(hidden)]
pub fn clear_source() {
    *SOURCE.write().unwrap_or_else(|p| p.into_inner()) = None;
}

/// The queued and running jobs, or none when no source is installed.
pub fn active_jobs() -> Vec<ActiveJob> {
    let source = SOURCE.read().unwrap_or_else(|p| p.into_inner()).clone();
    source.map(|s| s.active_jobs()).unwrap_or_default()
}
