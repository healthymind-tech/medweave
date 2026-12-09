//! SQLite implementation of [`ReindexFreshnessStore`]: one row per tenant in
//! `hfs_reindex_freshness`, created on first use (see
//! [`crate::core::reindex_freshness`] for why it sits outside the versioned
//! schema).

use async_trait::async_trait;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use crate::core::reindex_freshness::ReindexFreshnessStore;
use crate::error::{BackendError, StorageError, StorageResult};

use super::SqliteBackend;

const DDL: &str = "
CREATE TABLE IF NOT EXISTS hfs_reindex_freshness (
    tenant_id  TEXT NOT NULL PRIMARY KEY,
    document   TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
";

fn backend_err(message: String) -> StorageError {
    StorageError::Backend(BackendError::Internal {
        backend_name: "sqlite".to_string(),
        message,
        source: None,
    })
}

#[async_trait]
impl ReindexFreshnessStore for SqliteBackend {
    async fn load_freshness(&self, tenant: &str) -> StorageResult<Option<Value>> {
        let conn = self.get_connection()?;
        conn.execute_batch(DDL)
            .map_err(|e| backend_err(format!("create reindex freshness table: {e}")))?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT document FROM hfs_reindex_freshness WHERE tenant_id = ?1",
                params![tenant],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| backend_err(format!("read reindex freshness: {e}")))?;
        raw.map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|e| backend_err(format!("decode reindex freshness: {e}")))
        })
        .transpose()
    }

    async fn save_freshness(&self, tenant: &str, document: &Value) -> StorageResult<()> {
        let conn = self.get_connection()?;
        conn.execute_batch(DDL)
            .map_err(|e| backend_err(format!("create reindex freshness table: {e}")))?;
        let raw = serde_json::to_string(document)
            .map_err(|e| backend_err(format!("encode reindex freshness: {e}")))?;
        conn.execute(
            "INSERT INTO hfs_reindex_freshness (tenant_id, document, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(tenant_id) DO UPDATE SET document = ?2, updated_at = ?3",
            params![tenant, raw, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(|e| backend_err(format!("write reindex freshness: {e}")))?;
        Ok(())
    }
}
