//! PostgreSQL implementation of [`ReindexFreshnessStore`]: one row per tenant
//! in `hfs_reindex_freshness`, created on first use under a transaction-scoped
//! advisory lock (the package registry's posture: `IF NOT EXISTS` alone is
//! not safe when two instances start against one database).

use async_trait::async_trait;
use serde_json::Value;

use crate::core::reindex_freshness::ReindexFreshnessStore;
use crate::error::{BackendError, StorageError, StorageResult};

use super::PostgresBackend;

/// Advisory-lock key for the lazy DDL ("HRFX").
const FRESHNESS_DDL_LOCK_NAMESPACE: i32 = 0x4852_4658;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS hfs_reindex_freshness (
    tenant_id  TEXT NOT NULL PRIMARY KEY,
    document   JSONB NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);
";

fn backend_err(message: String) -> StorageError {
    StorageError::Backend(BackendError::Internal {
        backend_name: "postgres".to_string(),
        message,
        source: None,
    })
}

impl PostgresBackend {
    async fn freshness_client(&self) -> StorageResult<deadpool_postgres::Client> {
        let mut client = self.get_client().await?;
        let present: bool = client
            .query_one(
                "SELECT to_regclass(format('%I.%I', current_schema(), 'hfs_reindex_freshness')) IS NOT NULL",
                &[],
            )
            .await
            .map_err(|e| backend_err(format!("probe reindex freshness table: {e}")))?
            .get(0);
        if !present {
            let txn = client
                .transaction()
                .await
                .map_err(|e| backend_err(format!("begin reindex freshness DDL: {e}")))?;
            txn.execute(
                "SELECT pg_advisory_xact_lock($1, 0)",
                &[&FRESHNESS_DDL_LOCK_NAMESPACE],
            )
            .await
            .map_err(|e| backend_err(format!("lock reindex freshness DDL: {e}")))?;
            txn.batch_execute(DDL)
                .await
                .map_err(|e| backend_err(format!("create reindex freshness table: {e}")))?;
            txn.commit()
                .await
                .map_err(|e| backend_err(format!("commit reindex freshness DDL: {e}")))?;
        }
        Ok(client)
    }

    /// Records at schema init which index revisions the stored data is
    /// indexed under ([`crate::core::reindex_freshness::next_revisions_document`]).
    pub(crate) async fn note_index_revisions(&self) -> StorageResult<()> {
        let has_resources: bool = {
            let client = self.freshness_client().await?;
            client
                .query_one("SELECT EXISTS (SELECT 1 FROM resources)", &[])
                .await
                .map_err(|e| backend_err(format!("probe for stored resources: {e}")))?
                .get(0)
        };
        crate::core::reindex_freshness::note_index_revisions(self, has_resources).await
    }
}

#[async_trait]
impl ReindexFreshnessStore for PostgresBackend {
    async fn load_freshness(&self, tenant: &str) -> StorageResult<Option<Value>> {
        let client = self.freshness_client().await?;
        let row = client
            .query_opt(
                "SELECT document FROM hfs_reindex_freshness WHERE tenant_id = $1",
                &[&tenant],
            )
            .await
            .map_err(|e| backend_err(format!("read reindex freshness: {e}")))?;
        Ok(row.map(|row| row.get::<_, Value>(0)))
    }

    async fn save_freshness(&self, tenant: &str, document: &Value) -> StorageResult<()> {
        let client = self.freshness_client().await?;
        client
            .execute(
                "INSERT INTO hfs_reindex_freshness (tenant_id, document, updated_at)
                 VALUES ($1, $2, now())
                 ON CONFLICT (tenant_id) DO UPDATE SET document = EXCLUDED.document,
                     updated_at = EXCLUDED.updated_at",
                &[&tenant, document],
            )
            .await
            .map_err(|e| backend_err(format!("write reindex freshness: {e}")))?;
        Ok(())
    }
}
