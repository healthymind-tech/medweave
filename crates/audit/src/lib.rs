//! # helios-audit — FHIR AuditEvent Logging for HFS
//!
//! Records security, privacy, and operational events as FHIR `AuditEvent`
//! resources conforming to the [IHE BALP v1.1.4](https://profiles.ihe.net/ITI/BALP/)
//! Implementation Guide.
//!
//! ## Architecture
//!
//! - **[`AuditSink`]** — Pluggable backend trait (null, file, database)
//! - **[`AuditEventBuilder`]** — Fluent builder for typed `AuditEvent` structs
//! - **[`AuditBridge`]** — Bridges `helios_auth::AuditEventSink` to `AuditSink`
//! - **[`AuditMiddlewareState`]** — Axum middleware for FHIR REST audit logging
//! - **[`QueuedSink`]** — Bounded queue + writer pool in front of a sink
//!
//! ## Design Principles
//!
//! 1. **Zero-cost when disabled** — `NullSink` compiles to no-ops
//! 2. **Uses the FHIR model directly** — No custom intermediate representation
//! 3. **Async-first** — All sink implementations are async
//! 4. **Fire-and-forget** — Audit failures are logged and counted
//!    (`audit_events_dropped_total`), never propagated
//! 5. **Single active backend** — One configured sink at a time
//! 6. **Immutable audit trail** — No UPDATE or DELETE on AuditEvent via REST
//!
//! ## Configuration
//!
//! | Variable | Default | Description |
//! |----------|---------|-------------|
//! | `HFS_AUDIT_BACKEND` | `none` | `none`, `file`, `database` |
//! | `HFS_AUDIT_FILE_PATH` | — | File path for the file sink; on Unix created `0600` (missing directories `0700`), existing ones keep their mode |
//! | `HFS_AUDIT_DATABASE_URL` | — | Dedicated DB URL (optional) |
//! | `HFS_AUDIT_SOURCE_OBSERVER` | `Device/hfs` | AuditEvent.source.observer |
//! | `HFS_AUDIT_EXCLUDE_PATHS` | — | Comma-separated paths to skip |
//! | `HFS_AUDIT_QUEUE_CAPACITY` | `10000` | Events queued; a full queue makes the request wait (backpressure) |
//! | `HFS_AUDIT_WRITERS` | `4` | Writer tasks draining the queue |
//! | `HFS_AUDIT_FALLBACK_FILE` | — | NDJSON spill file for events the database cannot take; replayed at start |
//!
//! See `crate::config` for the full list (tenant, batch size, shutdown
//! timeout, retention, reads).

/// Version-agnostic alias for the FHIR model module backing `AuditEvent`.
///
/// `helios-audit` emits IHE BALP `AuditEvent` resources, whose structure is
/// defined on the **R4** `AuditEvent` model (R4 and R4B share an identical
/// `AuditEvent` API; R5/R6 restructured it incompatibly). Rather than hard-pin
/// `helios_fhir::r4`, this aliases to the lowest enabled R4-family version so the
/// crate builds in single-version-minimal configurations (e.g. R4B-only) without
/// dragging in the R4 feature.
#[cfg(feature = "R4")]
pub(crate) use helios_fhir::r4 as fhir_model;
#[cfg(all(feature = "R4B", not(feature = "R4")))]
pub(crate) use helios_fhir::r4b as fhir_model;

#[cfg(all(not(feature = "R4"), not(feature = "R4B")))]
compile_error!(
    "helios-audit emits IHE BALP (R4-structured) AuditEvents and requires the \
     `R4` or `R4B` feature. For an R5/R6-only build, additionally enable `R4B`."
);

pub mod agent;
pub mod balp;
pub mod builder;
pub mod config;
pub mod context;
pub mod correlation;
pub mod error;
pub mod exclusion;
pub mod helpers;
pub mod interaction;
pub mod lifecycle;
pub mod limits;
pub mod metrics;
pub mod middleware;
pub mod patient;
pub mod rest_event;
pub mod sink;
pub mod sinks;
pub mod store;

// Re-exports for convenience
/// The tenant of the server's administration trail: console sign-in and
/// account changes, endpoint administration (create, update, delete, purge),
/// sync jobs. No endpoint can be bound to it (endpoint tenants never start
/// with `_`) and the REST tenant door refuses it from every source (header,
/// token claim, URL prefix), so no FHIR API reads it; system-admins and
/// auditors read it through the console (`/ui/admin-log`) and
/// `GET /admin/audit`.
pub const ADMIN_AUDIT_TENANT: &str = "_hfs.admin-audit";

pub use agent::AuditAgent;
pub use balp::AuditAction;
pub use builder::AuditEventBuilder;
pub use config::{AuditBackend, AuditConfig, AuditStore, RetentionConfig};
pub use context::RequestAudit;
pub use correlation::{AuditCorrelation, BundleAuditEntry};
pub use error::{AuditError, AuditResult};
pub use exclusion::ExclusionFilter;
/// The FHIR `AuditEvent` model this crate builds (R4 structure).
pub use fhir_model::AuditEvent;
pub use interaction::{RestInteraction, classify};
pub use middleware::{AuditMiddlewareState, AuditResponseContext, AuditTenant};
pub use rest_event::{AuditUser, RequestParties, RestEventSpec, build_rest_events};
pub use sink::{AuditRecord, AuditSink};
#[cfg(feature = "cloudwatch")]
pub use sinks::CloudWatchLogsSink;
pub use sinks::{DatabaseSink, FileSink, NullSink, QueueConfig, QueuedSink};
