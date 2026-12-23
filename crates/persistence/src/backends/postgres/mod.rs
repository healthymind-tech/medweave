//! PostgreSQL backend implementation.
//!
//! This module provides a complete PostgreSQL implementation of all storage traits.
//! It supports connection pooling via deadpool-postgres, JSONB storage for resources,
//! native TIMESTAMPTZ for timestamps, and PostgreSQL full-text search.
//!
//! # Features
//!
//! - Connection pooling with deadpool-postgres
//! - Full CRUD operations with tenant isolation
//! - Version history tracking
//! - Search support (string, token, date, reference, quantity, composite)
//! - Full-text search using tsvector/tsquery
//! - Transaction support with configurable isolation levels
//! - Pessimistic locking with SELECT ... FOR UPDATE
//!
//! # Example
//!
//! ```no_run
//! use helios_persistence::backends::postgres::{PostgresBackend, PostgresConfig};
//! use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
//!
//! # async fn main_example() -> Result<(), Box<dyn std::error::Error>> {
//! // Create a PostgreSQL backend
//! let config = PostgresConfig::default();
//! let backend = PostgresBackend::new(config).await?;
//!
//! // Initialize the schema
//! backend.init_schema().await?;
//!
//! // Create a tenant context
//! let tenant = TenantContext::new(
//!     TenantId::new("acme"),
//!     TenantPermissions::full_access(),
//! );
//!
//! // Now you can use the backend for CRUD operations
//! # Ok(())
//! # }
//! ```
//!
//! # Schema
//!
//! The PostgreSQL backend uses the following core schema:
//!
//! ```sql
//! -- Main resource table
//! CREATE TABLE IF NOT EXISTS resources (
//!     tenant_id TEXT NOT NULL,
//!     resource_type TEXT NOT NULL,
//!     id TEXT NOT NULL,
//!     version_id TEXT NOT NULL,
//!     data JSONB NOT NULL,
//!     last_updated TIMESTAMPTZ NOT NULL,
//!     is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
//!     deleted_at TIMESTAMPTZ,
//!     fhir_version TEXT NOT NULL DEFAULT '4.0',
//!     PRIMARY KEY (tenant_id, resource_type, id)
//! );
//!
//! -- Version history table
//! CREATE TABLE IF NOT EXISTS resource_history (
//!     tenant_id TEXT NOT NULL,
//!     resource_type TEXT NOT NULL,
//!     id TEXT NOT NULL,
//!     version_id TEXT NOT NULL,
//!     data JSONB NOT NULL,
//!     last_updated TIMESTAMPTZ NOT NULL,
//!     is_deleted BOOLEAN NOT NULL DEFAULT FALSE,
//!     fhir_version TEXT NOT NULL DEFAULT '4.0',
//!     PRIMARY KEY (tenant_id, resource_type, id, version_id)
//! );
//! ```

pub mod audit_table;
mod backend;
mod bulk_export;
mod bulk_index_rebuild;
mod bulk_provider;
mod bulk_submit;
mod bundle_lock_plan;
pub(crate) mod cached;
mod cleanup;
mod cluster_change_feed;
mod cluster_jobs;
mod index_liveness;
mod lock_protocol;
mod login_sessions;
pub(crate) mod null_timestamp_facts;
mod package_jobs;
mod package_registry;
mod pool_budget;
mod reindex_freshness;
mod reindex_jobs;
mod retention;
pub(crate) mod schema;
pub mod search;
mod search_impl;
mod sof_terminology;
mod sof_views;
mod storage;
mod subscription_fanout;
mod subscription_outbox;
mod subscription_state;
mod subscription_ws_tokens;
mod sync_failures;
mod tenant_copy;
pub mod tls;
mod transaction;
mod user_settings;

pub use backend::{PostgresBackend, PostgresConfig};
/// The connection pool snapshot returned by
/// [`PostgresBackend::pool_status`], re-exported so callers need no direct
/// deadpool dependency.
pub use deadpool_postgres::Status as PoolStatus;
/// SQL of fork migration `hm-0071-console-oidc-directory` (idempotent).
pub use schema::{FORK_CONSOLE_OIDC_DIRECTORY, FORK_CONSOLE_OIDC_DIRECTORY_SQL};
pub use schema::{
    FORK_CONSOLE_TERMINOLOGY_BINDINGS, FORK_TERMINOLOGY_SCHEMA, HM_0011_SQL, HM_0012_SQL,
    TerminologyState, UNIFIED_FORK_MIGRATIONS, is_valid_store_schema_name,
};
/// SQL of fork migration `hm-0020-idp-core` (checked against helios-idp).
pub use schema::{FORK_IDP_ACCOUNTS, FORK_IDP_ACCOUNTS_SQL, FORK_IDP_CORE, FORK_IDP_CORE_SQL};
pub use sof_views::StoredViewsReport;
pub use tls::{PostgresChannelBinding, PostgresSslMode, PostgresTlsSettings};

pub use tenant_copy::{
    COPY_STOPPED, TenantCopyEvent, TenantCopyOptions, TenantCopyPlan, TenantCopyReport,
    TenantCopyStep,
};
pub use transaction::PostgresTransaction;
