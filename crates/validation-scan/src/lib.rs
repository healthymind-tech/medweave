//! # helios-validation-scan — re-validate what an endpoint already stores
//!
//! Validation runs on writes only, so resources stored while an endpoint's
//! validation was `off` or `log` are never re-checked — and once the endpoint
//! is switched to `enforce`, updating such a resource fails with `422` until
//! it is corrected, even when the client only touched an unrelated field. A
//! validation scan tells an operator, before switching, how many stored
//! resources fail, why, and which ones they are.
//!
//! | Module | Role |
//! |---|---|
//! | [`model`] | scan request, record, cursor, counters, failing resources |
//! | [`store`] | the durable store contract, the memory store and its conformance suite |
//! | `pg` | the PostgreSQL store (feature `postgres`, fork migration `hm-0050-validation-scans`) |
//! | [`engine`] | what the server provides: the endpoint's resources and its validator |
//! | [`service`] | start / pause / resume / cancel, the `cluster_jobs` workers (lease, heartbeat, fencing) |
//! | [`export`] | CSV and NDJSON of the failing resources |
//!
//! A scan is one row of its store plus, while a worker should work it, one
//! `cluster_jobs` row of kind `validation-scan`; any instance's worker
//! claims it, validates page after page and writes a checkpoint (cursor,
//! counters, the page's failing resources) after each page, fenced by its
//! lease token. Pause and cancel are requests the worker honours at its next
//! page boundary; a crashed worker's lease expires and another instance
//! continues from the last checkpoint.

pub mod engine;
pub mod export;
pub mod model;
#[cfg(feature = "postgres")]
pub mod pg;
pub mod service;
pub mod store;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub use engine::{ScanEngine, ScanItem, ScanPage};
pub use model::{
    FailingResource, FailureFilter, FailurePage, IssueCount, ScanCounters, ScanCursor, ScanIssue,
    ScanLimits, ScanRecord, ScanRequest, ScanSpec, ScanState, TypeCounts,
};
pub use service::{ScanError, ScanService};
pub use store::{MemoryScanStore, ScanStore, ScanStoreError};

/// Server-side knobs (`HFS_VALIDATION_SCAN_*`).
#[derive(Debug, Clone)]
pub struct ScanConfig {
    /// `HFS_VALIDATION_SCAN_ENABLED` (default on): workers run here.
    pub enabled: bool,
    /// `HFS_VALIDATION_SCAN_WORKERS` (default 1): scans worked at once by
    /// this instance.
    pub workers: usize,
    /// Defaults of a scan's limits (each overridable per scan, within
    /// bounds): `HFS_VALIDATION_SCAN_CONCURRENCY` (2),
    /// `HFS_VALIDATION_SCAN_PAGE_SIZE` (200),
    /// `HFS_VALIDATION_SCAN_MAX_PER_SECOND` (200; 0 = no limit),
    /// `HFS_VALIDATION_SCAN_ISSUES_PER_RESOURCE` (10),
    /// `HFS_VALIDATION_SCAN_MAX_FAILURES` (10 000).
    pub defaults: ScanLimits,
    /// `HFS_VALIDATION_SCAN_LEASE_SECS` (60); the heartbeat is a sixth.
    pub lease: Duration,
    /// Heartbeat period.
    pub heartbeat: Duration,
    /// Idle claim poll (2 s).
    pub idle_poll: Duration,
    /// `HFS_VALIDATION_SCAN_KEEP` (20): finished scans kept per endpoint.
    pub keep: usize,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            workers: 1,
            defaults: ScanLimits {
                concurrency: 2,
                page_size: 200,
                max_per_second: 200,
                issues_per_resource: 10,
                max_failures: 10_000,
            },
            lease: Duration::from_secs(60),
            heartbeat: Duration::from_secs(10),
            idle_poll: Duration::from_secs(2),
            keep: 20,
        }
    }
}

/// Bounds of the per-scan limits.
pub mod bounds {
    /// Concurrency.
    pub const CONCURRENCY: (u32, u32) = (1, 16);
    /// Page size.
    pub const PAGE_SIZE: (u32, u32) = (10, 1000);
    /// Resources per second (0 = unlimited).
    pub const MAX_PER_SECOND: (u32, u32) = (0, 100_000);
    /// Issues kept per resource.
    pub const ISSUES_PER_RESOURCE: (u32, u32) = (1, 50);
    /// Failing resources kept.
    pub const MAX_FAILURES: (u32, u32) = (1, 100_000);
}

/// An on/off variable ([`helios_env_switch`] spellings): `default` when
/// unset or blank, `on_invalid` when not a recognised value (`hfs` refuses to
/// start on that value).
fn flag(get: &dyn Fn(&str) -> Option<String>, key: &str, default: bool, on_invalid: bool) -> bool {
    helios_env_switch::switch_or(key, get(key).as_deref(), default, on_invalid)
}

fn num<T: std::str::FromStr>(get: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<T> {
    get(key).and_then(|v| v.trim().parse().ok())
}

impl ScanConfig {
    /// From the process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(&|k| std::env::var(k).ok())
    }

    /// From an injectable lookup (tests).
    pub fn from_lookup(get: &dyn Fn(&str) -> Option<String>) -> Self {
        let mut c = Self {
            enabled: flag(get, "HFS_VALIDATION_SCAN_ENABLED", true, true),
            ..Self::default()
        };
        if let Some(n) = num::<usize>(get, "HFS_VALIDATION_SCAN_WORKERS") {
            c.workers = n.clamp(1, 8);
        }
        let d = &mut c.defaults;
        let clamp = |v: u32, (lo, hi): (u32, u32)| v.clamp(lo, hi);
        if let Some(n) = num(get, "HFS_VALIDATION_SCAN_CONCURRENCY") {
            d.concurrency = clamp(n, bounds::CONCURRENCY);
        }
        if let Some(n) = num(get, "HFS_VALIDATION_SCAN_PAGE_SIZE") {
            d.page_size = clamp(n, bounds::PAGE_SIZE);
        }
        if let Some(n) = num(get, "HFS_VALIDATION_SCAN_MAX_PER_SECOND") {
            d.max_per_second = clamp(n, bounds::MAX_PER_SECOND);
        }
        if let Some(n) = num(get, "HFS_VALIDATION_SCAN_ISSUES_PER_RESOURCE") {
            d.issues_per_resource = clamp(n, bounds::ISSUES_PER_RESOURCE);
        }
        if let Some(n) = num(get, "HFS_VALIDATION_SCAN_MAX_FAILURES") {
            d.max_failures = clamp(n, bounds::MAX_FAILURES);
        }
        if let Some(s) = num::<u64>(get, "HFS_VALIDATION_SCAN_LEASE_SECS") {
            c.lease = Duration::from_secs(s.clamp(15, 3600));
            c.heartbeat = c.lease / 6;
        }
        if let Some(n) = num::<usize>(get, "HFS_VALIDATION_SCAN_KEEP") {
            c.keep = n.clamp(1, 1000);
        }
        c
    }

    /// The limits of `spec`: its values within bounds, defaults elsewhere.
    pub fn limits(&self, spec: &ScanSpec) -> ScanLimits {
        let d = self.defaults;
        let pick = |v: Option<u32>, def: u32, (lo, hi): (u32, u32)| v.unwrap_or(def).clamp(lo, hi);
        ScanLimits {
            concurrency: pick(spec.concurrency, d.concurrency, bounds::CONCURRENCY),
            page_size: pick(spec.page_size, d.page_size, bounds::PAGE_SIZE),
            max_per_second: pick(
                spec.max_per_second,
                d.max_per_second,
                bounds::MAX_PER_SECOND,
            ),
            issues_per_resource: pick(
                spec.issues_per_resource,
                d.issues_per_resource,
                bounds::ISSUES_PER_RESOURCE,
            ),
            max_failures: pick(spec.max_failures, d.max_failures, bounds::MAX_FAILURES),
        }
    }
}

static GLOBAL: OnceLock<Arc<ScanService>> = OnceLock::new();

/// Installs the process-wide service (the server does, with
/// `HFS_MANAGER=on`); `false` when one is installed already.
pub fn install_global(service: Arc<ScanService>) -> bool {
    GLOBAL.set(service).is_ok()
}

/// The process-wide service, if installed.
pub fn global() -> Option<Arc<ScanService>> {
    GLOBAL.get().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_from_lookup_clamps() {
        let env = |k: &str| match k {
            "HFS_VALIDATION_SCAN_CONCURRENCY" => Some("99".to_string()),
            "HFS_VALIDATION_SCAN_MAX_PER_SECOND" => Some("0".to_string()),
            "HFS_VALIDATION_SCAN_ENABLED" => Some("off".to_string()),
            "HFS_VALIDATION_SCAN_LEASE_SECS" => Some("30".to_string()),
            _ => None,
        };
        let c = ScanConfig::from_lookup(&env);
        assert!(!c.enabled);
        assert_eq!(c.defaults.concurrency, 16);
        assert_eq!(c.defaults.max_per_second, 0);
        assert_eq!(c.lease, Duration::from_secs(30));
        assert_eq!(c.heartbeat, Duration::from_secs(5));
        let l = c.limits(&ScanSpec {
            page_size: Some(1),
            concurrency: Some(3),
            ..Default::default()
        });
        assert_eq!((l.page_size, l.concurrency), (10, 3));
        assert_eq!(l.max_failures, 10_000);
    }
}
