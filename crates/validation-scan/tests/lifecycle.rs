//! Job lifecycle on the in-memory store and queue (the SQLite / memory
//! deployment shape): start, pause, resume, cancel, crash recovery through
//! lease expiry, limits, background workers.

mod common;

use std::sync::Arc;

use helios_persistence::core::ClusterJobStore;
use helios_persistence::core::cluster_job_store::testing::InMemoryClusterJobStore;
use helios_validation_scan::{MemoryScanStore, ScanStore};

use common::scenarios;

fn stores() -> (Arc<dyn ScanStore>, Arc<dyn ClusterJobStore>) {
    (
        Arc::new(MemoryScanStore::new()),
        Arc::new(InMemoryClusterJobStore::new()),
    )
}

#[tokio::test]
async fn full_run_counts_exactly() {
    let (s, c) = stores();
    scenarios::full_run(s, c).await;
}

#[tokio::test]
async fn pause_and_resume_continue_from_the_cursor() {
    let (s, c) = stores();
    scenarios::pause_resume(s, c).await;
}

#[tokio::test]
async fn cancel_running_paused_and_queued() {
    let (s, c) = stores();
    scenarios::cancel(s, c).await;
}

#[tokio::test]
async fn crash_recovery_through_lease_expiry() {
    let (s, c) = stores();
    scenarios::crash_recovery(s, c).await;
}

#[tokio::test]
async fn limits_caps_concurrency_throttle_and_failure() {
    let (s, c) = stores();
    scenarios::limits(s, c).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn background_workers_run_scans() {
    let (s, c) = stores();
    scenarios::background_workers(s, c).await;
}

#[tokio::test]
async fn package_and_audit_event_exclusions() {
    let (s, c) = stores();
    scenarios::exclusions(s, c).await;
}

#[tokio::test]
async fn builtin_definitions_are_skipped_with_package_resources() {
    let (s, c) = stores();
    scenarios::builtin_definitions(s, c).await;
}
