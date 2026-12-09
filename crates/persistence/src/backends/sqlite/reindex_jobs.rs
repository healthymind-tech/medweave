//! SQLite implementation of [`ReindexJobStore`]: one row per job in
//! `hfs_reindex_jobs`, created on first use (see
//! [`crate::core::reindex_jobs`] for why it sits outside the versioned
//! schema).

use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::core::reindex_jobs::{ReindexJobStore, StoredReindexJob};
use crate::error::{BackendError, StorageError, StorageResult};

use super::SqliteBackend;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS hfs_reindex_jobs (
    job_id     TEXT NOT NULL PRIMARY KEY,
    tenant_id  TEXT NOT NULL,
    status     TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    document   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS hfs_reindex_jobs_tenant_created
    ON hfs_reindex_jobs (tenant_id, created_at DESC);
";

fn backend_err(message: String) -> StorageError {
    StorageError::Backend(BackendError::Internal {
        backend_name: "sqlite".to_string(),
        message,
        source: None,
    })
}

fn row_to_job(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, String, String, String)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

fn decode(raw: (String, String, String, String)) -> StorageResult<StoredReindexJob> {
    let (job_id, tenant_id, updated_at, document) = raw;
    let document = serde_json::from_str(&document)
        .map_err(|e| backend_err(format!("decode reindex job {job_id}: {e}")))?;
    Ok(StoredReindexJob {
        job_id,
        tenant_id,
        updated_at,
        document,
    })
}

impl SqliteBackend {
    fn reindex_jobs_connection(
        &self,
    ) -> StorageResult<r2d2::PooledConnection<r2d2_sqlite::SqliteConnectionManager>> {
        let conn = self.get_connection()?;
        conn.execute_batch(DDL)
            .map_err(|e| backend_err(format!("create reindex jobs table: {e}")))?;
        Ok(conn)
    }
}

#[async_trait]
impl ReindexJobStore for SqliteBackend {
    async fn save_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
        status: &str,
        created_at: &str,
        document: &Value,
    ) -> StorageResult<()> {
        let conn = self.reindex_jobs_connection()?;
        let raw = serde_json::to_string(document)
            .map_err(|e| backend_err(format!("encode reindex job: {e}")))?;
        conn.execute(
            "INSERT INTO hfs_reindex_jobs (job_id, tenant_id, status, created_at, updated_at, document)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(job_id) DO UPDATE SET status = ?3, updated_at = ?5, document = ?6",
            params![
                job_id,
                tenant,
                status,
                created_at,
                chrono::Utc::now().to_rfc3339(),
                raw
            ],
        )
        .map_err(|e| backend_err(format!("write reindex job: {e}")))?;
        Ok(())
    }

    async fn load_reindex_job(
        &self,
        tenant: &str,
        job_id: &str,
    ) -> StorageResult<Option<StoredReindexJob>> {
        let conn = self.reindex_jobs_connection()?;
        let raw = conn
            .query_row(
                "SELECT job_id, tenant_id, updated_at, document FROM hfs_reindex_jobs
                 WHERE job_id = ?1 AND tenant_id = ?2",
                params![job_id, tenant],
                row_to_job,
            )
            .optional()
            .map_err(|e| backend_err(format!("read reindex job: {e}")))?;
        raw.map(decode).transpose()
    }

    async fn list_reindex_jobs(
        &self,
        tenant: &str,
        limit: usize,
    ) -> StorageResult<Vec<StoredReindexJob>> {
        let conn = self.reindex_jobs_connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT job_id, tenant_id, updated_at, document FROM hfs_reindex_jobs
                 WHERE tenant_id = ?1 ORDER BY created_at DESC, job_id DESC LIMIT ?2",
            )
            .map_err(|e| backend_err(format!("list reindex jobs: {e}")))?;
        let rows = stmt
            .query_map(params![tenant, limit as i64], row_to_job)
            .map_err(|e| backend_err(format!("list reindex jobs: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| backend_err(format!("list reindex jobs: {e}")))?;
        rows.into_iter().map(decode).collect()
    }

    async fn unfinished_reindex_jobs(&self) -> StorageResult<Vec<StoredReindexJob>> {
        let conn = self.reindex_jobs_connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT job_id, tenant_id, updated_at, document FROM hfs_reindex_jobs
                 WHERE status IN ('queued', 'inprogress')",
            )
            .map_err(|e| backend_err(format!("list unfinished reindex jobs: {e}")))?;
        let rows = stmt
            .query_map([], row_to_job)
            .map_err(|e| backend_err(format!("list unfinished reindex jobs: {e}")))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| backend_err(format!("list unfinished reindex jobs: {e}")))?;
        rows.into_iter().map(decode).collect()
    }

    async fn prune_reindex_jobs(&self, tenant: &str, keep: usize) -> StorageResult<()> {
        let conn = self.reindex_jobs_connection()?;
        conn.execute(
            "DELETE FROM hfs_reindex_jobs WHERE tenant_id = ?1 AND job_id NOT IN (
                 SELECT job_id FROM hfs_reindex_jobs WHERE tenant_id = ?1
                 ORDER BY created_at DESC, job_id DESC LIMIT ?2)",
            params![tenant, keep as i64],
        )
        .map_err(|e| backend_err(format!("prune reindex jobs: {e}")))?;
        Ok(())
    }
}
