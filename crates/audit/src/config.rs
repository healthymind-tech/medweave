//! Audit subsystem configuration.
//!
//! Loaded from environment variables prefixed with `HFS_AUDIT_`.

use std::env;
use std::fmt;

use crate::exclusion::ExclusionRule;

/// Default `*_AUDIT_BATCH_SIZE`: events one writer stores per round trip.
/// 256 keeps a batch well under a second on a loaded database while paying
/// the commit (WAL flush) once per 256 events.
pub const DEFAULT_BATCH_SIZE: usize = 256;

/// Default `*_AUDIT_WRITERS`. The 2026-11 benchmark showed 4 writers × 64
/// events capping a 16-client bulk load at the audit drain rate (requests
/// wait when the queue is full); 8 writers keep up with that load and use at
/// most 8 connections of the audit pool.
pub const DEFAULT_WRITERS: usize = 8;

/// Which audit backend to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditBackend {
    /// Audit logging disabled (default).
    None,
    /// Append-only NDJSON file.
    File,
    /// Persist via the FHIR storage backend (SQLite / PostgreSQL / S3).
    Database,
    /// AWS CloudWatch Logs (requires `cloudwatch` feature).
    CloudWatch,
}

impl fmt::Display for AuditBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => write!(f, "none"),
            Self::File => write!(f, "file"),
            Self::Database => write!(f, "database"),
            Self::CloudWatch => write!(f, "cloudwatch"),
        }
    }
}

/// Top-level audit configuration.
///
/// `Debug` is hand-written (#2149): `database_url` prints only as
/// `[redacted]` when set. This crate has no driver to parse it with, and a
/// connection string can carry a password in several syntaxes.
/// Where the database backend keeps audit events (`*_AUDIT_STORE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuditStore {
    /// The dedicated append-only audit tables (PostgreSQL). Backends without
    /// them store events as resources whatever this says.
    #[default]
    Table,
    /// `AuditEvent` resources in the general resource tables (the layout
    /// before the audit tables existed).
    Resource,
}

impl fmt::Display for AuditStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Table => "table",
            Self::Resource => "resource",
        })
    }
}

#[derive(Clone)]
pub struct AuditConfig {
    /// `*_AUDIT_STORE`: `table` (default) or `resource`.
    pub store: AuditStore,
    /// `*_AUDIT_BACKFILL`: move the `AuditEvent` resources written before the
    /// audit tables existed into them, in the background. Off unless set.
    pub backfill: bool,
    /// Active backend.
    pub backend: AuditBackend,
    /// File path for the file sink (required when `backend = File`).
    pub file_path: Option<String>,
    /// Optional dedicated database URL for audit events.
    /// When absent the main HFS storage backend is reused.
    pub database_url: Option<String>,
    /// Optional dedicated MongoDB database name for audit events.
    /// Used when the primary backend family is MongoDB.
    pub mongodb_database: Option<String>,
    /// Optional dedicated S3 bucket for audit events.
    /// Used when the primary backend family is S3.
    pub s3_bucket: Option<String>,
    /// Optional dedicated S3 prefix for audit events.
    /// Used when the primary backend family is S3.
    pub s3_prefix: Option<String>,
    /// Optional dedicated S3 region for audit events.
    /// Used when the primary backend family is S3.
    pub s3_region: Option<String>,
    /// Optional dedicated S3 bucket validation toggle for audit events.
    /// Used when the primary backend family is S3.
    pub s3_validate_buckets: Option<bool>,
    /// Path/method pairs that should be excluded from audit logging.
    pub exclusions: Vec<ExclusionRule>,
    /// FHIR Reference used as `AuditEvent.source.observer`
    /// (e.g. `"Device/hfs"`).
    pub source_observer: String,
    /// CloudWatch Logs log group name (required when `backend = CloudWatch`).
    pub cloudwatch_log_group: Option<String>,
    /// CloudWatch Logs log stream name (defaults to `"hfs-audit"`).
    pub cloudwatch_log_stream: Option<String>,
    /// AWS region override for CloudWatch Logs.
    pub cloudwatch_region: Option<String>,
    /// Use the first `X-Forwarded-For` address as the client address
    /// (`HFS_AUDIT_TRUST_FORWARDED_FOR`). Only behind a reverse proxy that
    /// sets the header, since a client can send any value.
    pub trust_forwarded_for: bool,
    /// Tenant that receives every audit event (`HFS_AUDIT_TENANT`). `None`:
    /// the tenant of the audited request, or the server's default tenant for
    /// events outside any request.
    pub tenant: Option<String>,
    /// Capacity of the in-memory write queue (`HFS_AUDIT_QUEUE_CAPACITY`).
    pub queue_capacity: usize,
    /// Events written per batch (`HFS_AUDIT_BATCH_SIZE`).
    pub batch_size: usize,
    /// Concurrent writer tasks (`HFS_AUDIT_WRITERS`).
    pub writers: usize,
    /// Longest wait for the queue to drain on shutdown, in seconds
    /// (`HFS_AUDIT_SHUTDOWN_TIMEOUT`, default 5); what is still queued then is
    /// written to the fallback file. Keep it below `HFS_SHUTDOWN_TIMEOUT`.
    pub shutdown_timeout_secs: u64,
    /// NDJSON file events are spilled to when the database cannot take them
    /// (`HFS_AUDIT_FALLBACK_FILE`); replayed on the next start.
    pub fallback_file: Option<String>,
    /// Also record the per-request authentication/authorization events of the
    /// auth layer (`HFS_AUDIT_AUTH_EVENTS`, default `false`). The REST events
    /// already carry the user and record 401/403 refusals, so these only
    /// triple the volume.
    pub auth_events: bool,
    /// Retention policy (`HFS_AUDIT_RETENTION_*`).
    pub retention: RetentionConfig,
    /// Audit read-only requests too (`<prefix>_AUDIT_READS`; default `true`
    /// on HFS, `false` on HTS). When off, `GET`/`HEAD` and read-only
    /// operations are not recorded.
    pub reads: bool,
    /// Request events on admin paths (`/admin`, `/admin/...`) and on console
    /// paths (`/ui/...`) that resolved no tenant go to the administration
    /// trail ([`crate::ADMIN_AUDIT_TENANT`]) instead of the default tenant.
    /// On for HFS, whose default tenant is an endpoint readable by that
    /// endpoint's viewers; off for HTS (its own trail is the admin trail)
    /// and by default.
    pub admin_trail: bool,
}

/// How long stored audit events are kept (database backend).
#[derive(Debug, Clone, Default)]
pub struct RetentionConfig {
    /// Purge events last updated more than this many days ago
    /// (`HFS_AUDIT_RETENTION_DAYS`). `None` keeps events forever.
    pub days: Option<u32>,
    /// Hours between purge runs (`HFS_AUDIT_RETENTION_INTERVAL_HOURS`, default 24).
    pub interval_hours: u64,
    /// Rows deleted per transaction (`HFS_AUDIT_RETENTION_BATCH`, default 1000).
    pub batch: usize,
    /// Directory purged events are archived to as gzip NDJSON before they are
    /// deleted (`HFS_AUDIT_RETENTION_ARCHIVE_DIR`). `None`: no archive.
    pub archive_dir: Option<String>,
}

impl RetentionConfig {
    fn from_env(prefix: &str) -> Self {
        let k = |name: &str| format!("{prefix}_AUDIT_{name}");
        Self {
            days: env::var(k("RETENTION_DAYS"))
                .ok()
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|d| *d > 0),
            interval_hours: env_parse(&k("RETENTION_INTERVAL_HOURS"), 24u64).max(1),
            batch: env_parse(&k("RETENTION_BATCH"), 1000usize).max(1),
            archive_dir: env::var(k("RETENTION_ARCHIVE_DIR"))
                .ok()
                .filter(|v| !v.trim().is_empty()),
        }
    }
}

fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// The on/off variable `key` ([`helios_env_switch`] spellings): `default`
/// when unset or blank, `on_invalid` (the protective setting) when not a
/// recognised value. [`AuditConfig::switch_value_errors`] reports the latter.
fn env_switch(key: &str, default: bool, on_invalid: bool) -> bool {
    helios_env_switch::env_switch_or(key, default, on_invalid)
}

/// The on/off variables of `<prefix>_AUDIT_*`.
const SWITCHES: [&str; 5] = [
    "BACKFILL",
    "TRUST_FORWARDED_FOR",
    "AUTH_EVENTS",
    "S3_VALIDATE_BUCKETS",
    "READS",
];

impl AuditConfig {
    /// Load configuration from `HFS_AUDIT_*` environment variables.
    pub fn from_env() -> Self {
        Self::from_env_prefixed("HFS")
    }

    /// One message for each on/off `<prefix>_AUDIT_*` variable whose value is
    /// not a recognised spelling ([`helios_env_switch`]). [`from_env_prefixed`]
    /// reads such a value as the protective setting (forwarded headers not
    /// trusted, auth events and reads audited, buckets validated, no
    /// backfill); a server should refuse to start when the list is not empty.
    ///
    /// [`from_env_prefixed`]: Self::from_env_prefixed
    pub fn switch_value_errors(prefix: &str) -> Vec<String> {
        SWITCHES
            .iter()
            .filter_map(|name| {
                helios_env_switch::env_switch_error(&format!("{prefix}_AUDIT_{name}"))
            })
            .collect()
    }

    /// Load configuration from `<prefix>_AUDIT_*` environment variables
    /// (`HFS`, `HTS`). Defaults differ by server: the observer is
    /// `Device/<prefix lowercase>`, and reads are audited by default only on
    /// HFS (patient data) — HTS reads (`$expand`, `$lookup`, ...) are
    /// high-volume and carry no patient data.
    pub fn from_env_prefixed(prefix: &str) -> Self {
        let k = |name: &str| format!("{prefix}_AUDIT_{name}");
        let backend = match env::var(k("BACKEND"))
            .unwrap_or_else(|_| "none".to_string())
            .to_lowercase()
            .as_str()
        {
            "file" => AuditBackend::File,
            "database" | "db" => AuditBackend::Database,
            "cloudwatch" | "cloudwatch-logs" | "cwl" => AuditBackend::CloudWatch,
            _ => AuditBackend::None,
        };

        let exclusions = env::var(k("EXCLUDE_PATHS"))
            .ok()
            .map(|paths| {
                paths
                    .split(',')
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| ExclusionRule::parse(p.trim()))
                    .collect()
            })
            .unwrap_or_default();

        Self {
            store: match env::var(k("STORE"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "resource" | "resources" => AuditStore::Resource,
                _ => AuditStore::Table,
            },
            backfill: env_switch(&k("BACKFILL"), false, false),
            backend,
            file_path: env::var(k("FILE_PATH")).ok(),
            database_url: env::var(k("DATABASE_URL")).ok(),
            mongodb_database: env::var(k("MONGODB_DATABASE")).ok(),
            s3_bucket: env::var(k("S3_BUCKET")).ok(),
            s3_prefix: env::var(k("S3_PREFIX")).ok(),
            s3_region: env::var(k("S3_REGION")).ok(),
            // `None` (unset or blank) defers to `HFS_S3_VALIDATE_BUCKETS`.
            s3_validate_buckets: env::var_os(k("S3_VALIDATE_BUCKETS"))
                .filter(|v| !v.to_string_lossy().trim().is_empty())
                .map(|_| env_switch(&k("S3_VALIDATE_BUCKETS"), true, true)),
            exclusions,
            source_observer: env::var(k("SOURCE_OBSERVER"))
                .unwrap_or_else(|_| format!("Device/{}", prefix.to_ascii_lowercase())),
            cloudwatch_log_group: env::var(k("CLOUDWATCH_LOG_GROUP")).ok(),
            cloudwatch_log_stream: env::var(k("CLOUDWATCH_LOG_STREAM")).ok(),
            cloudwatch_region: env::var(k("CLOUDWATCH_REGION")).ok(),
            trust_forwarded_for: env_switch(&k("TRUST_FORWARDED_FOR"), false, false),
            tenant: env::var(k("TENANT"))
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            queue_capacity: env_parse(&k("QUEUE_CAPACITY"), 10_000usize).max(1),
            batch_size: env_parse(&k("BATCH_SIZE"), DEFAULT_BATCH_SIZE).max(1),
            writers: env_parse(&k("WRITERS"), DEFAULT_WRITERS).max(1),
            shutdown_timeout_secs: env_parse(&k("SHUTDOWN_TIMEOUT"), 5u64),
            fallback_file: env::var(k("FALLBACK_FILE"))
                .ok()
                .filter(|v| !v.trim().is_empty()),
            auth_events: env_switch(&k("AUTH_EVENTS"), false, true),
            retention: RetentionConfig::from_env(prefix),
            reads: env_switch(&k("READS"), prefix == "HFS", true),
            admin_trail: prefix == "HFS",
        }
    }

    /// Queue tuning derived from this configuration.
    pub fn queue_config(&self) -> crate::sinks::QueueConfig {
        crate::sinks::QueueConfig {
            capacity: self.queue_capacity,
            batch_size: self.batch_size,
            workers: self.writers,
            flush_timeout: std::time::Duration::from_secs(self.shutdown_timeout_secs),
            spill_file: self.fallback_file.as_ref().map(std::path::PathBuf::from),
        }
    }
}

impl fmt::Debug for AuditConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Destructured without `..` so a new field fails to compile until it
        // is classified as secret or not.
        let Self {
            store,
            backfill,
            backend,
            file_path,
            database_url,
            mongodb_database,
            s3_bucket,
            s3_prefix,
            s3_region,
            s3_validate_buckets,
            exclusions,
            source_observer,
            cloudwatch_log_group,
            cloudwatch_log_stream,
            cloudwatch_region,
            trust_forwarded_for,
            tenant,
            queue_capacity,
            batch_size,
            writers,
            shutdown_timeout_secs,
            fallback_file,
            auth_events,
            retention,
            reads,
            admin_trail,
        } = self;
        f.debug_struct("AuditConfig")
            .field("store", store)
            .field("backfill", backfill)
            .field("backend", backend)
            .field("file_path", file_path)
            .field("database_url", &database_url.as_ref().map(|_| "[redacted]"))
            .field("mongodb_database", mongodb_database)
            .field("s3_bucket", s3_bucket)
            .field("s3_prefix", s3_prefix)
            .field("s3_region", s3_region)
            .field("s3_validate_buckets", s3_validate_buckets)
            .field("exclusions", exclusions)
            .field("source_observer", source_observer)
            .field("cloudwatch_log_group", cloudwatch_log_group)
            .field("cloudwatch_log_stream", cloudwatch_log_stream)
            .field("cloudwatch_region", cloudwatch_region)
            .field("trust_forwarded_for", trust_forwarded_for)
            .field("tenant", tenant)
            .field("queue_capacity", queue_capacity)
            .field("batch_size", batch_size)
            .field("writers", writers)
            .field("shutdown_timeout_secs", shutdown_timeout_secs)
            .field("fallback_file", fallback_file)
            .field("auth_events", auth_events)
            .field("retention", retention)
            .field("reads", reads)
            .field("admin_trail", admin_trail)
            .finish()
    }
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            store: AuditStore::Table,
            backfill: false,
            backend: AuditBackend::None,
            file_path: None,
            database_url: None,
            mongodb_database: None,
            s3_bucket: None,
            s3_prefix: None,
            s3_region: None,
            s3_validate_buckets: None,
            exclusions: Vec::new(),
            source_observer: "Device/hfs".to_string(),
            cloudwatch_log_group: None,
            cloudwatch_log_stream: None,
            cloudwatch_region: None,
            trust_forwarded_for: false,
            tenant: None,
            queue_capacity: 10_000,
            batch_size: DEFAULT_BATCH_SIZE,
            writers: DEFAULT_WRITERS,
            shutdown_timeout_secs: 5,
            fallback_file: None,
            auth_events: false,
            reads: true,
            admin_trail: false,
            retention: RetentionConfig {
                days: None,
                interval_hours: 24,
                batch: 1000,
                archive_dir: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{LazyLock, Mutex};

    static ENV_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn debug_redacts_database_url() {
        let config = AuditConfig {
            database_url: Some("postgres://audit:audit-s3cret@db.internal/audit".to_string()),
            s3_bucket: Some("audit-bucket".to_string()),
            ..AuditConfig::default()
        };
        let out = format!("{config:?}");
        assert!(!out.contains("audit-s3cret"), "{out}");
        assert!(out.contains("[redacted]"), "{out}");
        assert!(out.contains("audit-bucket"), "{out}");
    }

    const AUDIT_ENV_KEYS: &[&str] = &[
        "HFS_AUDIT_BACKEND",
        "HFS_AUDIT_FILE_PATH",
        "HFS_AUDIT_DATABASE_URL",
        "HFS_AUDIT_MONGODB_DATABASE",
        "HFS_AUDIT_S3_BUCKET",
        "HFS_AUDIT_S3_PREFIX",
        "HFS_AUDIT_S3_REGION",
        "HFS_AUDIT_S3_VALIDATE_BUCKETS",
        "HFS_AUDIT_EXCLUDE_PATHS",
        "HFS_AUDIT_SOURCE_OBSERVER",
        "HFS_AUDIT_CLOUDWATCH_LOG_GROUP",
        "HFS_AUDIT_CLOUDWATCH_LOG_STREAM",
        "HFS_AUDIT_CLOUDWATCH_REGION",
        "HFS_AUDIT_TRUST_FORWARDED_FOR",
        "HFS_AUDIT_TENANT",
        "HFS_AUDIT_QUEUE_CAPACITY",
        "HFS_AUDIT_BATCH_SIZE",
        "HFS_AUDIT_WRITERS",
        "HFS_AUDIT_SHUTDOWN_TIMEOUT",
        "HFS_AUDIT_FALLBACK_FILE",
        "HFS_AUDIT_AUTH_EVENTS",
        "HFS_AUDIT_RETENTION_DAYS",
        "HFS_AUDIT_RETENTION_INTERVAL_HOURS",
        "HFS_AUDIT_RETENTION_BATCH",
        "HFS_AUDIT_RETENTION_ARCHIVE_DIR",
        "HFS_AUDIT_EXCLUDE_PATHS",
        "HFS_AUDIT_READS",
        "HTS_AUDIT_BACKEND",
        "HTS_AUDIT_READS",
        "HTS_AUDIT_SOURCE_OBSERVER",
    ];

    fn clear_audit_env() {
        for key in AUDIT_ENV_KEYS {
            unsafe { env::remove_var(key) };
        }
    }

    #[test]
    fn switches_take_every_spelling_and_an_unrecognised_one_is_protective() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_TRUST_FORWARDED_FOR", " Yes ");
            env::set_var("HFS_AUDIT_AUTH_EVENTS", "on");
            env::set_var("HFS_AUDIT_READS", "OFF");
            env::set_var("HFS_AUDIT_S3_VALIDATE_BUCKETS", "no");
        }
        let config = AuditConfig::from_env();
        assert!(config.trust_forwarded_for);
        assert!(config.auth_events);
        assert!(!config.reads);
        assert_eq!(config.s3_validate_buckets, Some(false));
        assert!(AuditConfig::switch_value_errors("HFS").is_empty());

        unsafe {
            env::set_var("HFS_AUDIT_TRUST_FORWARDED_FOR", "trusted");
            env::set_var("HFS_AUDIT_AUTH_EVENTS", "all");
            env::set_var("HFS_AUDIT_READS", "nope");
            env::set_var("HFS_AUDIT_S3_VALIDATE_BUCKETS", "skip");
            env::set_var("HFS_AUDIT_BACKFILL", "maybe");
        }
        let config = AuditConfig::from_env();
        assert!(!config.trust_forwarded_for, "never trusts on a typo");
        assert!(config.auth_events);
        assert!(config.reads);
        assert_eq!(config.s3_validate_buckets, Some(true));
        assert!(!config.backfill);
        let errors = AuditConfig::switch_value_errors("HFS");
        assert_eq!(errors.len(), 5, "{errors:?}");
        assert!(
            errors[0].starts_with("HFS_AUDIT_BACKFILL=\"maybe\""),
            "{errors:?}"
        );
        assert!(AuditConfig::switch_value_errors("HTS").is_empty());

        unsafe { env::set_var("HFS_AUDIT_S3_VALIDATE_BUCKETS", " ") };
        assert_eq!(AuditConfig::from_env().s3_validate_buckets, None);
        unsafe { env::remove_var("HFS_AUDIT_BACKFILL") };
        clear_audit_env();
    }

    #[test]
    fn test_default_config() {
        let config = AuditConfig::default();
        assert_eq!(config.backend, AuditBackend::None);
        assert!(config.file_path.is_none());
        assert!(config.database_url.is_none());
        assert!(config.mongodb_database.is_none());
        assert!(config.s3_bucket.is_none());
        assert!(config.s3_prefix.is_none());
        assert!(config.s3_region.is_none());
        assert!(config.s3_validate_buckets.is_none());
        assert!(config.exclusions.is_empty());
        assert_eq!(config.source_observer, "Device/hfs");
    }

    #[test]
    fn test_backend_display() {
        assert_eq!(AuditBackend::None.to_string(), "none");
        assert_eq!(AuditBackend::File.to_string(), "file");
        assert_eq!(AuditBackend::Database.to_string(), "database");
        assert_eq!(AuditBackend::CloudWatch.to_string(), "cloudwatch");
    }

    #[test]
    fn test_from_env_file_backend() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_BACKEND", "file");
            env::set_var("HFS_AUDIT_FILE_PATH", "/tmp/audit.log");
        }
        let config = AuditConfig::from_env();
        assert_eq!(config.backend, AuditBackend::File);
        assert_eq!(config.file_path.as_deref(), Some("/tmp/audit.log"));
        clear_audit_env();
    }

    #[test]
    fn test_from_env_database_backend() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_BACKEND", "database");
        }
        let config = AuditConfig::from_env();
        assert_eq!(config.backend, AuditBackend::Database);
        clear_audit_env();
    }

    #[test]
    fn test_from_env_db_alias() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_BACKEND", "db");
        }
        let config = AuditConfig::from_env();
        assert_eq!(config.backend, AuditBackend::Database);
        clear_audit_env();
    }

    #[test]
    fn test_from_env_cloudwatch_backend_aliases() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_BACKEND", "cloudwatch-logs");
            env::set_var("HFS_AUDIT_CLOUDWATCH_LOG_GROUP", "/hfs/audit");
            env::set_var("HFS_AUDIT_CLOUDWATCH_LOG_STREAM", "ci-stream");
            env::set_var("HFS_AUDIT_CLOUDWATCH_REGION", "us-east-1");
        }

        let config = AuditConfig::from_env();
        assert_eq!(config.backend, AuditBackend::CloudWatch);
        assert_eq!(config.cloudwatch_log_group.as_deref(), Some("/hfs/audit"));
        assert_eq!(config.cloudwatch_log_stream.as_deref(), Some("ci-stream"));
        assert_eq!(config.cloudwatch_region.as_deref(), Some("us-east-1"));

        clear_audit_env();
    }

    #[test]
    fn test_from_env_unset_defaults_to_none() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        let config = AuditConfig::from_env();
        assert_eq!(config.backend, AuditBackend::None);
    }

    #[test]
    fn test_from_env_queue_tenant_and_retention() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        let defaults = AuditConfig::from_env();
        assert_eq!(defaults.retention.days, None);
        assert_eq!(defaults.retention.interval_hours, 24);
        assert!(!defaults.trust_forwarded_for);
        assert!(!defaults.auth_events);
        assert_eq!(defaults.tenant, None);
        assert_eq!(defaults.writers, DEFAULT_WRITERS);
        unsafe {
            env::set_var("HFS_AUDIT_TENANT", "audit");
            env::set_var("HFS_AUDIT_TRUST_FORWARDED_FOR", "true");
            env::set_var("HFS_AUDIT_QUEUE_CAPACITY", "50");
            env::set_var("HFS_AUDIT_WRITERS", "2");
            env::set_var("HFS_AUDIT_RETENTION_DAYS", "2190");
            env::set_var(
                "HFS_AUDIT_RETENTION_ARCHIVE_DIR",
                "/var/lib/hfs/audit-archive",
            );
            env::set_var("HFS_AUDIT_EXCLUDE_PATHS", "/ping, GET /Basic/*");
        }
        let c = AuditConfig::from_env();
        assert_eq!(c.tenant.as_deref(), Some("audit"));
        assert!(c.trust_forwarded_for);
        assert_eq!(c.queue_config().capacity, 50);
        assert_eq!(c.queue_config().workers, 2);
        assert_eq!(c.retention.days, Some(2190));
        assert_eq!(
            c.retention.archive_dir.as_deref(),
            Some("/var/lib/hfs/audit-archive")
        );
        assert_eq!(c.exclusions.len(), 2);
        assert_eq!(c.exclusions[1].method.as_deref(), Some("GET"));
        assert_eq!(c.exclusions[1].path, "/Basic/*");
        clear_audit_env();
    }

    #[test]
    fn test_hts_prefix_defaults() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HTS_AUDIT_BACKEND", "database");
        }
        let hts = AuditConfig::from_env_prefixed("HTS");
        assert_eq!(hts.backend, AuditBackend::Database);
        assert_eq!(hts.source_observer, "Device/hts");
        assert!(!hts.reads, "HTS reads are off by default");
        let hfs = AuditConfig::from_env();
        assert_eq!(hfs.backend, AuditBackend::None, "prefixes do not leak");
        assert!(hfs.reads, "HFS reads are on by default");
        assert!(hfs.admin_trail, "HFS admin requests go to the admin trail");
        assert!(!hts.admin_trail, "HTS keeps its own trail");
        unsafe {
            env::set_var("HTS_AUDIT_READS", "true");
        }
        assert!(AuditConfig::from_env_prefixed("HTS").reads);
        clear_audit_env();
    }

    #[test]
    fn test_from_env_custom_source_observer() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var("HFS_AUDIT_SOURCE_OBSERVER", "Device/my-server");
        }
        let config = AuditConfig::from_env();
        assert_eq!(config.source_observer, "Device/my-server");
        clear_audit_env();
    }

    #[test]
    fn test_from_env_database_overrides() {
        let _guard = ENV_LOCK.lock().expect("env lock poisoned");
        clear_audit_env();
        unsafe {
            env::set_var(
                "HFS_AUDIT_DATABASE_URL",
                "postgresql://audit:pass@localhost:5432/audit",
            );
            env::set_var("HFS_AUDIT_MONGODB_DATABASE", "helios_audit");
            env::set_var("HFS_AUDIT_S3_BUCKET", "audit-bucket");
            env::set_var("HFS_AUDIT_S3_PREFIX", "audit/");
            env::set_var("HFS_AUDIT_S3_REGION", "us-east-1");
            env::set_var("HFS_AUDIT_S3_VALIDATE_BUCKETS", "false");
        }

        let config = AuditConfig::from_env();
        assert_eq!(
            config.database_url.as_deref(),
            Some("postgresql://audit:pass@localhost:5432/audit")
        );
        assert_eq!(config.mongodb_database.as_deref(), Some("helios_audit"));
        assert_eq!(config.s3_bucket.as_deref(), Some("audit-bucket"));
        assert_eq!(config.s3_prefix.as_deref(), Some("audit/"));
        assert_eq!(config.s3_region.as_deref(), Some("us-east-1"));
        assert_eq!(config.s3_validate_buckets, Some(false));

        clear_audit_env();
    }
}
