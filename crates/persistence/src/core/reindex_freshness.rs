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

/// A change to how the server itself extracts search-index rows, which makes
/// rows written by an older build stale although no `SearchParameter`
/// changed.
///
/// The freshness tracker treats each revision as one more indexed
/// "parameter" that applies to every resource type: a type whose stored
/// resources were indexed before the revision is pending until a rebuild
/// covers it, and the IG Packages head offers "Rebuild index" for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexRevision {
    /// Stable identifier, never reused.
    pub id: &'static str,
    /// What changed, shown as the "code" of the pending change.
    pub code: &'static str,
}

/// The revisions of built-in index extraction, oldest first. Add one when a
/// change to row extraction needs existing data reindexed.
pub const INDEX_REVISIONS: &[IndexRevision] = &[
    // Upstream #3026 (#2965): token rows for an Identifier with a system and
    // no value, a Coding with a system and no code, display-only Codings and
    // Identifier.type.text; ContactPoints indexed by value only.
    IndexRevision {
        id: "2026-12-token-system-only",
        code: "token (system|, :missing, :text, ContactPoint)",
    },
];

/// The URL prefix of a revision's pseudo-parameter in freshness records.
pub const INDEX_REVISION_URL_PREFIX: &str = "urn:helios:index-revision:";

/// The store key of the database-wide record of which revisions the stored
/// data is indexed under. Not a valid tenant id.
pub const INDEX_REVISIONS_KEY: &str = "@index-revisions";

/// The revision ids recorded in a database-wide document, or `None` when the
/// database never recorded any (a store that keeps no such document: every
/// revision is taken as applied, so nothing is reported pending for it).
pub fn recorded_revisions(document: Option<&Value>) -> Option<Vec<String>> {
    let ids = document?.get("revisions")?.as_array()?;
    Some(
        ids.iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    )
}

/// The database-wide document to store at startup, or `None` when the stored
/// one (`existing`) is already right.
///
/// A database that holds no resources has nothing indexed under an older
/// extraction, so every current revision is recorded as applied. One that
/// holds resources keeps what it recorded before — none at all the first
/// time this build meets it — so the revisions it lacks show as pending
/// until its tenants are rebuilt.
pub fn next_revisions_document(existing: Option<&Value>, has_resources: bool) -> Option<Value> {
    let recorded = recorded_revisions(existing);
    let next: Vec<String> = if has_resources {
        match recorded {
            Some(_) => return None,
            None => Vec::new(),
        }
    } else {
        let all: Vec<String> = INDEX_REVISIONS.iter().map(|r| r.id.to_string()).collect();
        if recorded.as_ref() == Some(&all) {
            return None;
        }
        all
    };
    Some(serde_json::json!({ "revisions": next }))
}

/// Records, at startup, which index revisions the database's stored data is
/// indexed under (see [`next_revisions_document`]).
pub async fn note_index_revisions(
    store: &dyn ReindexFreshnessStore,
    has_resources: bool,
) -> StorageResult<()> {
    let existing = store.load_freshness(INDEX_REVISIONS_KEY).await?;
    if let Some(document) = next_revisions_document(existing.as_ref(), has_resources) {
        store.save_freshness(INDEX_REVISIONS_KEY, &document).await?;
    }
    Ok(())
}

#[cfg(test)]
mod revision_tests {
    use super::*;

    fn all() -> Vec<String> {
        INDEX_REVISIONS.iter().map(|r| r.id.to_string()).collect()
    }

    #[test]
    fn an_empty_database_records_every_revision() {
        let doc = next_revisions_document(None, false).unwrap();
        assert_eq!(recorded_revisions(Some(&doc)), Some(all()));
        assert!(next_revisions_document(Some(&doc), false).is_none());
        assert!(next_revisions_document(Some(&doc), true).is_none());
    }

    #[test]
    fn a_database_with_data_first_met_records_none() {
        let doc = next_revisions_document(None, true).unwrap();
        assert_eq!(recorded_revisions(Some(&doc)), Some(Vec::new()));
        // It keeps that until it is empty again.
        assert!(next_revisions_document(Some(&doc), true).is_none());
        let emptied = next_revisions_document(Some(&doc), false).unwrap();
        assert_eq!(recorded_revisions(Some(&emptied)), Some(all()));
    }

    #[test]
    fn no_document_is_not_mistaken_for_no_revisions() {
        assert_eq!(recorded_revisions(None), None);
        assert_eq!(recorded_revisions(Some(&serde_json::json!({}))), None);
    }
}
