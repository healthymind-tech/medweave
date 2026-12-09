//! PostgreSQL implementation of [`ReindexJobStore`]: one row per job in
//! `hfs_reindex_jobs`, created on first use under a transaction-scoped
//! advisory lock (the freshness table's posture: `IF NOT EXISTS` alone is not
//! safe when two instances start against one database).

use async_trait::async_trait;
use serde_json::Value;

use crate::core::reindex_jobs::{ReindexJobStore, StoredReindexJob};
use crate::error::{BackendError, StorageError, StorageResult};

use super::PostgresBackend;

/// Advisory-lock key for the lazy DDL ("HRJB").
const REINDEX_JOBS_DDL_LOCK_NAMESPACE: i32 = 0x4852_4A42;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS hfs_reindex_jobs (
    job_id     TEXT NOT NULL PRIMARY KEY,
    tenant_id  TEXT NOT NULL,
    status     TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL,
    document   JSONB NOT NULL
);
CREATE INDEX IF NOT EXISTS hfs_reindex_jobs_tenant_created
    ON hfs_reindex_jobs (tenant_id, created_at DESC);
";

const COLUMNS: &str = "job_id, tenant_id, to_char(updated_at AT TIME ZONE 'UTC', \
                       'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'), document";

fn backend_err(message: String) -> StorageError {
    StorageError::Backend(BackendError::Internal {
        backend_name: "postgres".to_string(),
        message,
        source: None,
    })
}

fn job_of(row: &tokio_postgres::Row) -> StoredReindexJob {
    StoredReindexJob {
        job_id: row.get(0),
        tenant_id: row.get(1),
        updated_at: row.get(2),
        document: row.get::<_, Value>(3),
    }
}

impl PostgresBackend {
    async fn reindex_jobs_client(&self) -> StorageResult<deadpool_postgres::Client> {
        let mut client = self.get_client().await?;
        let present: bool = client
            .query_one(
                "SELECT to_regclass(format('%I.%I', current_schema(), 'hfs_reindex_jobs')) IS NOT NULL",
                &[],
            )
            .await
            .map_err(|e| backend_err(format!("probe reindex jobs table: {e}")))?
            .get(0);
        if !present {
            let txn = client
                .transaction()
                .await
                .map_err(|e| backend_err(format!("begin reindex jobs DDL: {e}")))?;
            txn.execute(
                "SELECT pg_advisory_xact_lock($1, 0)",
                &[&REINDEX_JOBS_DDL_LOCK_NAMESPACE],
            )
            .await
            .map_err(|e| backend_err(format!("lock reindex jobs DDL: {e}")))?;
            txn.batch_execute(DDL)
                .await
                .map_err(|e| backend_err(format!("create reindex jobs table: {e}")))?;
            txn.commit()
                .await
                .map_err(|e| backend_err(format!("commit reindex jobs DDL: {e}")))?;
        }
        Ok(client)
    }
}

#[async_trait]
impl ReindexJobStore for PostgresBackend {
    async fn save_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
        status: &str,
        created_at: &str,
        document: &Value,
    ) -> StorageResult<()> {
        let client = self.reindex_jobs_client().await?;
        client
            .execute(
                "INSERT INTO hfs_reindex_jobs (job_id, tenant_id, status, created_at, updated_at, document)
                 VALUES ($1, $2, $3, $4, now(), $5)
                 ON CONFLICT (job_id) DO UPDATE SET status = EXCLUDED.status,
                     updated_at = EXCLUDED.updated_at, document = EXCLUDED.document",
                &[&job_id, &tenant, &status, &created_at, document],
            )
            .await
            .map_err(|e| backend_err(format!("write reindex job: {e}")))?;
        Ok(())
    }

    async fn load_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
    ) -> StorageResult<Option<StoredReindexJob>> {
        let client = self.reindex_jobs_client().await?;
        let row = client
            .query_opt(
                &format!(
                    "SELECT {COLUMNS} FROM hfs_reindex_jobs WHERE job_id = $1 AND tenant_id = $2"
                ),
                &[&job_id, &tenant],
            )
            .await
            .map_err(|e| backend_err(format!("read reindex job: {e}")))?;
        Ok(row.as_ref().map(job_of))
    }

    async fn list_reindex_jobs(
        &self,
        tenant: &str,
        limit: usize,
    ) -> StorageResult<Vec<StoredReindexJob>> {
        let client = self.reindex_jobs_client().await?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = client
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM hfs_reindex_jobs WHERE tenant_id = $1
                     ORDER BY created_at DESC, job_id DESC LIMIT $2"
                ),
                &[&tenant, &limit],
            )
            .await
            .map_err(|e| backend_err(format!("list reindex jobs: {e}")))?;
        Ok(rows.iter().map(job_of).collect())
    }

    async fn unfinished_reindex_jobs(&self) -> StorageResult<Vec<StoredReindexJob>> {
        let client = self.reindex_jobs_client().await?;
        let rows = client
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM hfs_reindex_jobs WHERE status IN ('queued', 'inprogress')"
                ),
                &[],
            )
            .await
            .map_err(|e| backend_err(format!("list unfinished reindex jobs: {e}")))?;
        Ok(rows.iter().map(job_of).collect())
    }

    async fn prune_reindex_jobs(&self, tenant: &str, keep: usize) -> StorageResult<()> {
        let client = self.reindex_jobs_client().await?;
        let keep = i64::try_from(keep).unwrap_or(i64::MAX);
        client
            .execute(
                "DELETE FROM hfs_reindex_jobs WHERE tenant_id = $1 AND job_id NOT IN (
                     SELECT job_id FROM hfs_reindex_jobs WHERE tenant_id = $1
                     ORDER BY created_at DESC, job_id DESC LIMIT $2)",
                &[&tenant, &keep],
            )
            .await
            .map_err(|e| backend_err(format!("prune reindex jobs: {e}")))?;
        Ok(())
    }
}
