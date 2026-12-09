//! Persistence for `$reindex` job records: every search index rebuild, its
//! scope, who started it, per-type progress, errors and what it cleared.
//!
//! The rebuild itself runs in the process that accepted it
//! ([`crate::search::ReindexOperation`]); this module only keeps its record,
//! one JSON document per job (a serialized
//! [`ReindexProgress`](crate::search::ReindexProgress)), so the console's job
//! history survives a restart and a job that was running when the process
//! stopped can be reported as interrupted.
//!
//! Like [`ReindexFreshnessStore`](crate::core::ReindexFreshnessStore) it is
//! server bookkeeping, not FHIR data, and lives outside the
//! [`ResourceStorage`] hierarchy. It is written only by the reindex driver
//! (on start, about every few seconds while a job runs, and when it ends),
//! never on the resource write path.
//!
//! # Backends
//!
//! SQLite and PostgreSQL keep the records in one table, `hfs_reindex_jobs`,
//! created on first use with `CREATE TABLE IF NOT EXISTS` (the freshness
//! table's posture: independent of every resource table, never ordered
//! against the migration chain). Each tenant keeps its newest
//! [`MAX_REINDEX_JOBS_PER_TENANT`] records. Other backends return `None` from
//! [`ResourceStorage::reindex_job_store`](crate::core::ResourceStorage::reindex_job_store)
//! and the driver keeps them in memory ([`MemoryReindexJobStore`]), which a
//! restart forgets.
//!
//! [`ResourceStorage`]: crate::core::ResourceStorage

use std::collections::HashMap;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde_json::Value;

use crate::error::StorageResult;

/// Records kept per tenant; older ones are dropped when a job ends.
pub const MAX_REINDEX_JOBS_PER_TENANT: usize = 200;

/// One stored job record.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredReindexJob {
    /// The job id.
    pub job_id: String,
    /// The tenant the job rebuilt.
    pub tenant_id: String,
    /// When the record was last written (RFC 3339): the running job's
    /// heartbeat.
    pub updated_at: String,
    /// The serialized `ReindexProgress`.
    pub document: Value,
}

/// Where reindex job records are kept.
#[async_trait]
pub trait ReindexJobStore: Send + Sync {
    /// Inserts or replaces a job's record. `status` and `created_at` are
    /// copied out of the document so they can be filtered and ordered on.
    async fn save_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
        status: &str,
        created_at: &str,
        document: &Value,
    ) -> StorageResult<()>;

    /// One job of `tenant`, or `None` (also for another tenant's job).
    async fn load_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
    ) -> StorageResult<Option<StoredReindexJob>>;

    /// The newest `limit` jobs of `tenant`, newest first.
    async fn list_reindex_jobs(
        &self,
        tenant: &str,
        limit: usize,
    ) -> StorageResult<Vec<StoredReindexJob>>;

    /// Every job of every tenant recorded as queued or in progress.
    async fn unfinished_reindex_jobs(&self) -> StorageResult<Vec<StoredReindexJob>>;

    /// Drops the tenant's records past the newest `keep`.
    async fn prune_reindex_jobs(&self, tenant: &str, keep: usize) -> StorageResult<()>;
}

/// The in-process fallback: forgotten on restart.
#[derive(Debug, Default)]
pub struct MemoryReindexJobStore {
    records: RwLock<HashMap<String, (String, String, StoredReindexJob)>>,
}

impl MemoryReindexJobStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    fn newest_first(&self, tenant: &str) -> Vec<(String, StoredReindexJob)> {
        let mut jobs: Vec<(String, StoredReindexJob)> = self
            .records
            .read()
            .values()
            .filter(|(_, _, job)| job.tenant_id == tenant)
            .map(|(_, created, job)| (created.clone(), job.clone()))
            .collect();
        jobs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.job_id.cmp(&a.1.job_id)));
        jobs
    }
}

#[async_trait]
impl ReindexJobStore for MemoryReindexJobStore {
    async fn save_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
        status: &str,
        created_at: &str,
        document: &Value,
    ) -> StorageResult<()> {
        self.records.write().insert(
            job_id.to_string(),
            (
                status.to_string(),
                created_at.to_string(),
                StoredReindexJob {
                    job_id: job_id.to_string(),
                    tenant_id: tenant.to_string(),
                    updated_at: chrono::Utc::now().to_rfc3339(),
                    document: document.clone(),
                },
            ),
        );
        Ok(())
    }

    async fn load_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
    ) -> StorageResult<Option<StoredReindexJob>> {
        Ok(self
            .records
            .read()
            .get(job_id)
            .filter(|(_, _, job)| job.tenant_id == tenant)
            .map(|(_, _, job)| job.clone()))
    }

    async fn list_reindex_jobs(
        &self,
        tenant: &str,
        limit: usize,
    ) -> StorageResult<Vec<StoredReindexJob>> {
        Ok(self
            .newest_first(tenant)
            .into_iter()
            .take(limit)
            .map(|(_, job)| job)
            .collect())
    }

    async fn unfinished_reindex_jobs(&self) -> StorageResult<Vec<StoredReindexJob>> {
        Ok(self
            .records
            .read()
            .values()
            .filter(|(status, _, _)| is_unfinished_status(status))
            .map(|(_, _, job)| job.clone())
            .collect())
    }

    async fn prune_reindex_jobs(&self, tenant: &str, keep: usize) -> StorageResult<()> {
        let drop: Vec<String> = self
            .newest_first(tenant)
            .into_iter()
            .skip(keep)
            .map(|(_, job)| job.job_id)
            .collect();
        let mut records = self.records.write();
        for id in drop {
            records.remove(&id);
        }
        Ok(())
    }
}

/// Whether a stored `status` column is a job that has not ended.
pub fn is_unfinished_status(status: &str) -> bool {
    matches!(status, "queued" | "inprogress")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn memory_store_lists_newest_first_per_tenant_and_prunes() {
        let store = MemoryReindexJobStore::new();
        for (id, tenant, at, status) in [
            ("a", "t1", "2026-01-01T00:00:00Z", "completed"),
            ("b", "t1", "2026-01-02T00:00:00Z", "inprogress"),
            ("c", "t2", "2026-01-03T00:00:00Z", "queued"),
            ("d", "t1", "2026-01-04T00:00:00Z", "failed"),
        ] {
            store
                .save_reindex_job(tenant, id, status, at, &json!({"jobId": id}))
                .await
                .unwrap();
        }
        let ids =
            |jobs: Vec<StoredReindexJob>| jobs.into_iter().map(|j| j.job_id).collect::<Vec<_>>();
        assert_eq!(
            ids(store.list_reindex_jobs("t1", 10).await.unwrap()),
            ["d", "b", "a"]
        );
        assert_eq!(ids(store.list_reindex_jobs("t1", 1).await.unwrap()), ["d"]);
        assert!(store.load_reindex_job("t2", "a").await.unwrap().is_none());
        assert!(store.load_reindex_job("t1", "a").await.unwrap().is_some());
        let mut unfinished = ids(store.unfinished_reindex_jobs().await.unwrap());
        unfinished.sort();
        assert_eq!(unfinished, ["b", "c"]);
        store.prune_reindex_jobs("t1", 2).await.unwrap();
        assert_eq!(
            ids(store.list_reindex_jobs("t1", 10).await.unwrap()),
            ["d", "b"]
        );
        assert_eq!(ids(store.list_reindex_jobs("t2", 10).await.unwrap()), ["c"]);
    }
}
