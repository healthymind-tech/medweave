//! Persistence for the search index's freshness, per tenant.
//!
//! The search index of a tenant goes stale when a `SearchParameter` the
//! tenant stores is added, changed or removed: resources stored before the
//! change were indexed under the old definitions until a `$reindex` rebuilds
//! them. [`crate::search::reindex_freshness`] works out *which* resource types
//! are stale by comparing the tenant's current stored `SearchParameter`s with
//! the ones the last successful rebuild of each type ran under; this module
//! only keeps that record, one opaque JSON document per tenant.
//!
//! Like [`PackageStore`](crate::core::PackageStore) it is server bookkeeping,
//! not FHIR data, and lives outside the [`ResourceStorage`] hierarchy.
//!
//! # Backends
//!
//! SQLite and PostgreSQL keep it in one table, `hfs_reindex_freshness`,
//! created on first use with `CREATE TABLE IF NOT EXISTS` (the package
//! registry's posture: the table is independent of every resource table, so
//! it never has to be ordered against the migration chain). Other backends
//! return `None` from
//! [`ResourceStorage::reindex_freshness_store`](crate::core::ResourceStorage::reindex_freshness_store)
//! and the tracker keeps the record in memory ([`MemoryFreshnessStore`]),
//! which a restart forgets.
//!
//! [`ResourceStorage`]: crate::core::ResourceStorage

use std::collections::HashMap;

use async_trait::async_trait;
use parking_lot::RwLock;
use serde_json::Value;

use crate::error::StorageResult;

/// One tenant's freshness record, read and replaced whole.
#[async_trait]
pub trait ReindexFreshnessStore: Send + Sync {
    /// The tenant's record, or `None` when none was ever written.
    async fn load_freshness(&self, tenant: &str) -> StorageResult<Option<Value>>;

    /// Replaces the tenant's record.
    async fn save_freshness(&self, tenant: &str, document: &Value) -> StorageResult<()>;
}

/// The in-process fallback: forgotten on restart.
#[derive(Debug, Default)]
pub struct MemoryFreshnessStore {
    records: RwLock<HashMap<String, Value>>,
}

impl MemoryFreshnessStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl ReindexFreshnessStore for MemoryFreshnessStore {
    async fn load_freshness(&self, tenant: &str) -> StorageResult<Option<Value>> {
        Ok(self.records.read().get(tenant).cloned())
    }

    async fn save_freshness(&self, tenant: &str, document: &Value) -> StorageResult<()> {
        self.records
            .write()
            .insert(tenant.to_string(), document.clone());
        Ok(())
    }
}
