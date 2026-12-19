//! Startup refusal of an `HFS_*` value that its reader cannot use (port of
//! upstream #2849's intent, extended to the fork's variables).
//!
//! Most readers parse leniently: a value that does not parse keeps the
//! default (or, for a switch, the protective setting). So
//! `HFS_AUDIT_BACKEND=databse` ran with auditing off and
//! `HFS_BULK_SUBMIT_MAX_MANIFEST_BYTES=64MB` with the default ceiling, and
//! before the shared switch reader `HFS_AUTH_ENABLED=yes` ran with
//! authentication off (#3263), each without a word. This module knows, for each such variable, the values its
//! reader accepts, and [`check`] names every set variable whose value is not
//! one of them, so `hfs` exits before it runs on a default the operator meant
//! to replace.
//!
//! The kinds mirror the readers exactly, so a value that passes here is never
//! silently misread: every on/off variable is read by
//! [`helios_env_switch`] (`true`/`false`, `1`/`0`, `yes`/`no`, `on`/`off`,
//! any case, surrounding whitespace ignored, as here), and every one of them
//! is listed as [`Kind::Switch`]. An empty (or all-blank) value
//! is treated as unset, as most readers do. String-valued settings that
//! already fail `ServerConfig::validate` (validation modes, storage backend,
//! ...) are not repeated here, and secrets are never echoed: only numeric,
//! boolean and enumerated values appear in a message.
//!
//! Variables added by later work must be added here too; the test
//! `every_listed_variable_is_a_known_name` keeps the table inside
//! [`crate::env_names`]'s list.

/// What a variable's reader accepts.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Kind {
    /// An on/off value: `true`/`false`, `1`/`0`, `yes`/`no`, `on`/`off`, any
    /// case ([`helios_env_switch::parse_switch`], the one reader every switch
    /// of the workspace uses).
    Switch,
    /// A non-negative integer that fits in 64 bits.
    U64,
    /// A non-negative integer that fits in 32 bits.
    U32,
    /// A TCP port, 1–65535.
    Port,
    /// One of the listed words, any case.
    OneOf(&'static [&'static str]),
    /// An absolute `http(s)` URL.
    Url,
    /// What its own parser accepts, described by the text.
    Parsed(fn(&str) -> bool, &'static str),
}

impl Kind {
    fn accepts(self, value: &str) -> bool {
        match self {
            Kind::Switch => helios_env_switch::parse_switch(value).is_some(),
            Kind::U64 => value.parse::<u64>().is_ok(),
            Kind::U32 => value.parse::<u32>().is_ok(),
            Kind::Port => value.parse::<u16>().is_ok_and(|p| p > 0),
            Kind::OneOf(words) => words.iter().any(|w| w.eq_ignore_ascii_case(value)),
            Kind::Url => url::Url::parse(value)
                .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host()),
            Kind::Parsed(parse, _) => parse(value),
        }
    }

    fn expected(self) -> String {
        match self {
            Kind::Switch => format!("an on/off value ({})", helios_env_switch::ACCEPTED),
            Kind::U64 => "a non-negative integer".to_string(),
            Kind::U32 => "an integer from 0 to 4294967295".to_string(),
            Kind::Port => "a port number from 1 to 65535".to_string(),
            Kind::OneOf(words) => format!("one of {}", words.join(", ")),
            Kind::Url => "an absolute http(s) URL".to_string(),
            Kind::Parsed(_, expected) => expected.to_string(),
        }
    }
}

/// `HFS_AUTH_MODE` ([`helios_auth::AuthMode::parse`]).
const AUTH_MODE: Kind = Kind::Parsed(
    |v| helios_auth::AuthMode::parse(v).is_some(),
    "one of off, write-protect, full",
);
/// `HFS_ADMIN_COOKIE_SECURE` ([`helios_admin_auth::CookieSecure::parse`]).
const COOKIE_SECURE: Kind = Kind::Parsed(
    |v| helios_admin_auth::CookieSecure::parse(v).is_some(),
    "auto, always, never or an on/off value",
);

use Kind::*;

const TENANT_ROUTING: &[&str] = &[
    "header_only",
    "headeronly",
    "header",
    "url_path",
    "urlpath",
    "url",
    "path",
    "both",
    "combined",
];
const AUDIT_BACKENDS: &[&str] = &[
    "none",
    "file",
    "database",
    "db",
    "cloudwatch",
    "cloudwatch-logs",
    "cwl",
];
const AUDIT_STORES: &[&str] = &["table", "resource", "resources"];
/// `HFS_COMPOSITE_SYNC_MODE` (`env_values::parse_composite_sync_mode`).
const COMPOSITE_SYNC_MODES: &[&str] = &["synchronous", "sync", "asynchronous", "async", "hybrid"];
const PLAN_CACHE_MODES: &[&str] = &["auto", "force_custom_plan", "force_generic_plan"];
const SIGNING_ALGS: &[&str] = &["ES384", "RS384"];
const STACK_THREAD: &[&str] = &["always", "never"];
const SMTP_ENCRYPTION: &[&str] = &["starttls", "tls", "none"];
const SSL_MODES: &[&str] = &[
    "disable",
    "allow",
    "prefer",
    "require",
    "verify-ca",
    "verify-full",
];

/// Every checked variable, in byte order (the test keeps it so).
pub(crate) const CHECKED: &[(&str, Kind)] = &[
    ("HFS_ADMIN_COOKIE_SECURE", COOKIE_SECURE),
    ("HFS_ADMIN_UI", Switch),
    ("HFS_AUDIT_AUTH_EVENTS", Switch),
    ("HFS_AUDIT_BACKEND", OneOf(AUDIT_BACKENDS)),
    ("HFS_AUDIT_BACKFILL", Switch),
    ("HFS_AUDIT_BATCH_SIZE", U64),
    ("HFS_AUDIT_QUEUE_CAPACITY", U64),
    ("HFS_AUDIT_READS", Switch),
    ("HFS_AUDIT_RETENTION_BATCH", U64),
    ("HFS_AUDIT_RETENTION_DAYS", U32),
    ("HFS_AUDIT_RETENTION_INTERVAL_HOURS", U64),
    ("HFS_AUDIT_S3_VALIDATE_BUCKETS", Switch),
    ("HFS_AUDIT_SHUTDOWN_TIMEOUT", U64),
    ("HFS_AUDIT_STORE", OneOf(AUDIT_STORES)),
    ("HFS_AUDIT_TRUST_FORWARDED_FOR", Switch),
    ("HFS_AUDIT_WRITERS", U64),
    ("HFS_AUTH_ENABLED", Switch),
    ("HFS_AUTH_MODE", AUTH_MODE),
    ("HFS_BULK_EXPORT_BATCH_SIZE", U32),
    ("HFS_BULK_EXPORT_CLEANUP_INTERVAL", U64),
    ("HFS_BULK_EXPORT_DISABLE_LOCAL_WORKER", Switch),
    ("HFS_BULK_EXPORT_ENABLED", Switch),
    ("HFS_BULK_EXPORT_FILE_URL_TTL", U64),
    ("HFS_BULK_EXPORT_HEARTBEAT_INTERVAL", U64),
    ("HFS_BULK_EXPORT_LEASE_DURATION", U64),
    ("HFS_BULK_EXPORT_MAX_ATTEMPTS", U32),
    ("HFS_BULK_EXPORT_MAX_CONCURRENT_PER_TENANT", U32),
    ("HFS_BULK_EXPORT_OUTPUT_SHARED", Switch),
    ("HFS_BULK_EXPORT_OUTPUT_TTL", U64),
    ("HFS_BULK_EXPORT_S3_FORCE_PATH_STYLE", Switch),
    ("HFS_BULK_EXPORT_WORKER_CONCURRENCY", U32),
    ("HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS", Switch),
    ("HFS_BULK_SUBMIT_BATCH_SIZE", U32),
    ("HFS_BULK_SUBMIT_BATCH_WRITERS", U32),
    ("HFS_BULK_SUBMIT_BLOCK_CONCURRENT_SUBMISSION", Switch),
    ("HFS_BULK_SUBMIT_BULK_INDEX_REBUILD", Switch),
    ("HFS_BULK_SUBMIT_CLEANUP_INTERVAL", U64),
    ("HFS_BULK_SUBMIT_DEFER_INDEXING", Switch),
    ("HFS_BULK_SUBMIT_DISABLE_LOCAL_WORKER", Switch),
    ("HFS_BULK_SUBMIT_ENABLED", Switch),
    ("HFS_BULK_SUBMIT_ENCRYPTED_FILE_FETCH_TIMEOUT", U64),
    ("HFS_BULK_SUBMIT_FETCH_READ_TIMEOUT", U64),
    ("HFS_BULK_SUBMIT_FILE_CONCURRENCY", U32),
    ("HFS_BULK_SUBMIT_FILE_URL_TTL", U64),
    ("HFS_BULK_SUBMIT_HEARTBEAT_INTERVAL", U64),
    ("HFS_BULK_SUBMIT_INDEX_COALESCE", U32),
    ("HFS_BULK_SUBMIT_INDEX_CONCURRENCY", U32),
    ("HFS_BULK_SUBMIT_INDEX_MAX_WAIT", U64),
    ("HFS_BULK_SUBMIT_INDEX_PAGE_BYTES", U64),
    ("HFS_BULK_SUBMIT_INDEX_QUEUE", U32),
    ("HFS_BULK_SUBMIT_LEASE_DURATION", U64),
    ("HFS_BULK_SUBMIT_MANIFEST_FETCH_TIMEOUT", U64),
    ("HFS_BULK_SUBMIT_MANIFEST_PAGE_SIZE", U32),
    ("HFS_BULK_SUBMIT_MAX_ATTEMPTS", U32),
    ("HFS_BULK_SUBMIT_MAX_CONCURRENT_PER_TENANT", U32),
    ("HFS_BULK_SUBMIT_MAX_ENCRYPTED_FILE_BYTES", U64),
    ("HFS_BULK_SUBMIT_MAX_LINE_BYTES", U64),
    ("HFS_BULK_SUBMIT_MAX_MANIFEST_BYTES", U64),
    ("HFS_BULK_SUBMIT_OUTPUT_SHARED", Switch),
    ("HFS_BULK_SUBMIT_OUTPUT_TTL", U64),
    ("HFS_BULK_SUBMIT_POLL_RATE_LIMIT", U32),
    ("HFS_BULK_SUBMIT_POLL_RATE_WINDOW", U64),
    ("HFS_BULK_SUBMIT_PRE_INGEST_RETRY_AFTER", U64),
    ("HFS_BULK_SUBMIT_REINDEX_IDS_MAX", U64),
    ("HFS_BULK_SUBMIT_REINDEX_SINCE_MARGIN", U64),
    ("HFS_BULK_SUBMIT_RETRY_AFTER", U64),
    ("HFS_BULK_SUBMIT_S3_FORCE_PATH_STYLE", Switch),
    ("HFS_BULK_SUBMIT_S3_INGEST_CONCURRENCY", U64),
    ("HFS_BULK_SUBMIT_SIGNING_ALG", OneOf(SIGNING_ALGS)),
    ("HFS_BULK_SUBMIT_SKIP_UNCHANGED", Switch),
    ("HFS_BULK_SUBMIT_STATUS_WAITS_FOR_INDEX", Switch),
    ("HFS_BULK_SUBMIT_WORKER_CONCURRENCY", U32),
    ("HFS_CLUSTER", Switch),
    ("HFS_COMPARTMENT_INCLUDE_AUDIT_EVENTS", Switch),
    ("HFS_COMPOSITE_SYNC_MODE", OneOf(COMPOSITE_SYNC_MODES)),
    ("HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN", Switch),
    ("HFS_CONSOLE_BREAK_GLASS", Switch),
    ("HFS_CORE_TERMINOLOGY", Switch),
    ("HFS_ENABLE_CORS", Switch),
    ("HFS_ENABLE_REQUEST_ID", Switch),
    ("HFS_ENABLE_VERSIONING", Switch),
    ("HFS_EXPORT_S3_FORCE_PATH_STYLE", Switch),
    ("HFS_IDP", Switch),
    ("HFS_IDP_DIAGNOSTIC_TIMEOUT_SECS", U64),
    ("HFS_IDP_DIAGNOSTIC_VIA", Url),
    ("HFS_IDP_PUBLIC_BASE", Url),
    ("HFS_IDP_RATE_INTERACTIVE_IP", U32),
    ("HFS_IDP_RATE_INTROSPECT_CLIENT", U32),
    ("HFS_IDP_RATE_REVOKE_CLIENT", U32),
    ("HFS_IDP_RATE_TOKEN_CLIENT", U32),
    ("HFS_IDP_RATE_TOKEN_IP", U32),
    ("HFS_IDP_SMTP_ENCRYPTION", OneOf(SMTP_ENCRYPTION)),
    ("HFS_IDP_SMTP_PORT", Port),
    ("HFS_IDP_TRUST_FORWARDED", Switch),
    ("HFS_MANAGER", Switch),
    ("HFS_MANAGER_ALLOW_URL_TENANTS", Switch),
    ("HFS_MONGODB_ADAPTIVE_OFFSET_PAGING", Switch),
    ("HFS_MONGODB_CONNECT_TIMEOUT_MS", U64),
    ("HFS_MONGODB_MAX_CONNECTIONS", U32),
    ("HFS_MONGODB_MISSING_METADATA", Switch),
    ("HFS_MONGODB_REINDEX_OVERLAP", Switch),
    ("HFS_MONGODB_REINDEX_PREFETCH", Switch),
    ("HFS_MONGODB_SERVER_SELECTION_TIMEOUT_MS", U64),
    ("HFS_NL_SEARCH_ENABLED", Switch),
    ("HFS_PERF_PHASES", Switch),
    ("HFS_PG_ALLOW_NEWER_SCHEMA", Switch),
    ("HFS_PG_BULK_INDEX_BUILD_CONCURRENCY", U64),
    ("HFS_PG_CONNECT_TIMEOUT_SECS", U64),
    ("HFS_PG_COUNT_BY_TENANT_STATEMENT_TIMEOUT_MS", U64),
    ("HFS_PG_ELIGIBLE_CACHE", Switch),
    ("HFS_PG_INDEX_COUNT", Switch),
    ("HFS_PG_MAX_CONNECTIONS", U64),
    ("HFS_PG_PLAN_CACHE_MODE", OneOf(PLAN_CACHE_MODES)),
    ("HFS_PG_POOL_WAIT_TIMEOUT_SECS", U64),
    ("HFS_PG_PORT", Port),
    ("HFS_PG_SP_FINGERPRINT_TTL_MS", U64),
    ("HFS_PG_SSL_MODE", OneOf(SSL_MODES)),
    ("HFS_PG_STATEMENT_CACHE_MAX", U64),
    ("HFS_PG_STATEMENT_TIMEOUT_MS", U64),
    ("HFS_READINESS_REQUIRE_TERMINOLOGY", Switch),
    ("HFS_REINDEX_PREFETCH", Switch),
    ("HFS_REQUIRE_IF_MATCH", Switch),
    ("HFS_RETURN_GONE", Switch),
    ("HFS_S3_ALLOW_HTTP", Switch),
    ("HFS_S3_FORCE_PATH_STYLE", Switch),
    ("HFS_S3_VALIDATE_BUCKETS", Switch),
    ("HFS_SEED_CONFORMANCE", Switch),
    ("HFS_SOF_ENABLED", Switch),
    ("HFS_SOF_RUNNER_HEADER", Switch),
    ("HFS_SQLITE_REBUILD_TOKEN_INDEX", Switch),
    ("HFS_SQLITE_SEARCH_PROBE", Switch),
    ("HFS_SUBSCRIPTIONS_ENABLED", Switch),
    ("HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS", Switch),
    ("HFS_SUBSCRIPTION_DISPATCH_CONCURRENCY", U64),
    ("HFS_SUBSCRIPTION_EVENT_HISTORY_SIZE", U64),
    ("HFS_SUBSCRIPTION_EVENT_QUEUE_CAPACITY", U64),
    ("HFS_SUBSCRIPTION_HANDSHAKE_CONCURRENCY", U64),
    ("HFS_SUBSCRIPTION_HANDSHAKE_INITIAL_DELAY_MS", U64),
    ("HFS_SUBSCRIPTION_HANDSHAKE_MAX_ATTEMPTS", U32),
    ("HFS_SUBSCRIPTION_HANDSHAKE_RETRY_BASE_MS", U64),
    ("HFS_SUBSCRIPTION_HANDSHAKE_RETRY_MAX_MS", U64),
    ("HFS_SUBSCRIPTION_MAX_PENDING_NOTIFICATIONS", U64),
    ("HFS_SUBSCRIPTION_MAX_PENDING_NOTIFICATIONS_PER_TENANT", U64),
    ("HFS_SUBSCRIPTION_MESSAGING_ENABLED", Switch),
    ("HFS_SUBSCRIPTION_PERSIST_STATUS", Switch),
    ("HFS_SUBSCRIPTION_PER_SUBSCRIPTION_QUEUE_CAPACITY", U64),
    ("HFS_SUBSCRIPTION_REHYDRATE", Switch),
    ("HFS_SUBSCRIPTION_REHYDRATE_BATCH_SIZE", U64),
    ("HFS_SUBSCRIPTION_REHYDRATE_HANDSHAKE", Switch),
    ("HFS_SUBSCRIPTION_REHYDRATE_HANDSHAKE_CONCURRENCY", U64),
    ("HFS_SUBSCRIPTION_SMTP_ALLOW_FROM_OVERRIDE", Switch),
    ("HFS_SUBSCRIPTION_SMTP_PORT", Port),
    ("HFS_SUBSCRIPTION_SMTP_TIMEOUT_SECS", U64),
    ("HFS_SUBSCRIPTION_STATUS_WRITE_TIMEOUT_MS", U64),
    ("HFS_SYNC_ENABLED", Switch),
    ("HFS_SYNC_EXTERNAL", Switch),
    ("HFS_TENANT_REQUIRE_PROVISIONED", Switch),
    ("HFS_TENANT_ROUTING_MODE", OneOf(TENANT_ROUTING)),
    ("HFS_TENANT_STRICT_VALIDATION", Switch),
    ("HFS_TERMINOLOGY_ADMIN", Switch),
    ("HFS_TERMINOLOGY_AUDIT_READS", Switch),
    ("HFS_TERMINOLOGY_AUTO_SUPPLEMENTS", Switch),
    ("HFS_TERMINOLOGY_IMPORT_DEFER_EVICTION", Switch),
    ("HFS_TERMINOLOGY_IMPORT_SYNC_COMMIT", Switch),
    ("HFS_TERMINOLOGY_READONLY", Switch),
    ("HFS_TERMINOLOGY_REQUIRE_AUTH_FOR_WRITES", Switch),
    ("HFS_UI_ENABLED", Switch),
    ("HFS_UI_LOGIN_COOKIE_SECURE", Switch),
    ("HFS_VALIDATION_CHUNK_SIZE", U64),
    ("HFS_VALIDATION_CONSTRAINTS", Switch),
    ("HFS_VALIDATION_IG_GLOBAL", Switch),
    ("HFS_VALIDATION_LOG_FILE_MAX_FILES", U64),
    ("HFS_VALIDATION_LOG_FILE_MAX_MB", U64),
    ("HFS_VALIDATION_LOG_FILE_QUEUE", U64),
    ("HFS_VALIDATION_LOG_INTERVAL_SECS", U64),
    ("HFS_VALIDATION_LOG_LINES_PER_KEY", U32),
    ("HFS_VALIDATION_LOG_MAX_KEYS", U64),
    ("HFS_VALIDATION_META_PROFILES", Switch),
    ("HFS_VALIDATION_REHYDRATE", Switch),
    ("HFS_VALIDATION_REHYDRATE_BATCH_SIZE", U64),
    ("HFS_VALIDATION_REHYDRATE_WAIT_MS", U64),
    ("HFS_VALIDATION_SCAN_CONCURRENCY", U32),
    ("HFS_VALIDATION_SCAN_ENABLED", Switch),
    ("HFS_VALIDATION_SCAN_ISSUES_PER_RESOURCE", U32),
    ("HFS_VALIDATION_SCAN_KEEP", U64),
    ("HFS_VALIDATION_SCAN_LEASE_SECS", U64),
    ("HFS_VALIDATION_SCAN_MAX_FAILURES", U32),
    ("HFS_VALIDATION_SCAN_MAX_PER_SECOND", U32),
    ("HFS_VALIDATION_SCAN_PAGE_SIZE", U32),
    ("HFS_VALIDATION_SCAN_WORKERS", U64),
    ("HFS_VALIDATION_SHADOW_CORE", Switch),
    ("HFS_VALIDATION_STACK_THREAD", OneOf(STACK_THREAD)),
    ("HFS_VALIDATION_STORED_PROFILES", Switch),
    ("HFS_VALIDATION_TERMINOLOGY_TIMEOUT_MS", U64),
    ("HFS_VALIDATION_THREADS", U64),
    ("HTS_EXPLORE_WARMUP", Switch),
    ("HTS_LOINC_PARTS_AND_ANSWERS", Switch),
    ("HTS_LOINC_PROPERTIES", Switch),
];

/// One message per checked variable that `get` returns a value for and whose
/// value its reader cannot use.
pub(crate) fn check(get: impl Fn(&str) -> Option<String>) -> Vec<String> {
    CHECKED
        .iter()
        .filter_map(|(name, kind)| {
            let raw = get(name)?;
            let value = raw.trim();
            if value.is_empty() || kind.accepts(value) {
                return None;
            }
            Some(format!(
                "{name}={value:?} is not {}; fix or unset it",
                kind.expected()
            ))
        })
        .collect()
}

/// [`check`] over the process environment. A value that is not Unicode is
/// reported by name only.
pub(crate) fn check_process_env() -> Vec<String> {
    let mut errors = Vec::new();
    for (name, _) in CHECKED {
        if let Some(value) = std::env::var_os(name)
            && value.to_str().is_none()
        {
            errors.push(format!("{name} is not valid Unicode"));
        }
    }
    errors.extend(check(|name| std::env::var(name).ok()));
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(pairs: &[(&str, &str)]) -> Vec<String> {
        check(|name| {
            pairs
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.to_string())
        })
    }

    #[test]
    fn the_table_is_in_byte_order_without_repeats() {
        for pair in CHECKED.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} then {}", pair[0].0, pair[1].0);
        }
    }

    #[test]
    fn every_listed_variable_is_a_known_name() {
        for (name, _) in CHECKED {
            assert!(
                crate::env_names::unknown_variable_warnings([*name]).is_empty(),
                "{name} is checked but env_names does not know it"
            );
        }
    }

    #[test]
    fn unset_and_blank_values_pass() {
        assert!(with(&[]).is_empty());
        assert!(with(&[("HFS_PG_MAX_CONNECTIONS", "  ")]).is_empty());
    }

    #[test]
    fn a_misspelt_audit_backend_is_refused_by_name() {
        let errors = with(&[("HFS_AUDIT_BACKEND", "databse")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0]
                .starts_with("HFS_AUDIT_BACKEND=\"databse\" is not one of none, file, database"),
            "{}",
            errors[0]
        );
        assert!(with(&[("HFS_AUDIT_BACKEND", "Database")]).is_empty());
    }

    #[test]
    fn numbers_booleans_and_urls_are_held_to_their_reader() {
        let errors = with(&[
            ("HFS_BULK_SUBMIT_MAX_MANIFEST_BYTES", "64MB"),
            ("HFS_VALIDATION_STORED_PROFILES", "maybe"),
            ("HFS_PG_PORT", "0"),
            ("HFS_IDP_PUBLIC_BASE", "hfs.example.org"),
            ("HFS_BULK_EXPORT_MAX_ATTEMPTS", "-1"),
            ("HFS_BULK_SUBMIT_FILE_CONCURRENCY", "4"),
            ("HFS_IDP", "on"),
            ("HFS_VALIDATION_SCAN_ENABLED", "off"),
        ]);
        let named: Vec<&str> = errors
            .iter()
            .map(|e| e.split('=').next().unwrap())
            .collect();
        assert_eq!(
            named,
            [
                "HFS_BULK_EXPORT_MAX_ATTEMPTS",
                "HFS_BULK_SUBMIT_MAX_MANIFEST_BYTES",
                "HFS_IDP_PUBLIC_BASE",
                "HFS_PG_PORT",
                "HFS_VALIDATION_STORED_PROFILES",
            ],
            "{errors:?}"
        );
    }

    #[test]
    fn an_unrecognised_auth_switch_is_refused_by_name() {
        let errors = with(&[("HFS_AUTH_ENABLED", "enabled")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].starts_with("HFS_AUTH_ENABLED=\"enabled\" is not an on/off value"),
            "{}",
            errors[0]
        );
        let errors = with(&[("HFS_AUTH_MODE", "write-protekt")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("HFS_AUTH_MODE="), "{errors:?}");
        assert!(with(&[("HFS_AUTH_MODE", "Write_Protect")]).is_empty());
        let errors = with(&[("HFS_ADMIN_COOKIE_SECURE", "sometimes")]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(with(&[("HFS_ADMIN_COOKIE_SECURE", "auto")]).is_empty());
    }

    /// The check trims the value, and so does every reader: a value with
    /// stray whitespace that passes here is read as what it says.
    #[test]
    fn a_padded_switch_passes_and_its_reader_agrees() {
        for (raw, want) in [("true ", true), (" on", true), ("\tNo\n", false)] {
            assert!(with(&[("HFS_AUTH_ENABLED", raw)]).is_empty(), "{raw:?}");
            assert_eq!(
                helios_env_switch::switch_value("HFS_AUTH_ENABLED", Some(raw), !want),
                Ok(want),
                "{raw:?}"
            );
        }
    }

    /// Values that every switch used to read one way or another now refuse
    /// to start, naming the variable.
    #[test]
    fn every_switch_takes_the_shared_spellings_only() {
        for (name, kind) in CHECKED {
            if !matches!(kind, Kind::Switch) {
                continue;
            }
            for ok in ["true", "FALSE", "1", "0", "yes", "No", "on", "OFF"] {
                assert!(with(&[(*name, ok)]).is_empty(), "{name}={ok:?}");
            }
            for bad in ["enabled", "tru", "2", "y"] {
                let errors = with(&[(*name, bad)]);
                assert_eq!(errors.len(), 1, "{name}={bad:?}");
                assert!(errors[0].starts_with(&format!("{name}=")), "{errors:?}");
            }
        }
    }

    /// Every value production's compose file sets (hfs-eval/docker-compose.yml
    /// on 2026-12-09, secrets and paths left out) passes, so a deploy of this
    /// build cannot fail to start on them.
    #[test]
    fn the_production_compose_values_pass() {
        let prod = [
            ("HFS_AUDIT_BACKEND", "database"),
            ("HFS_AUDIT_RETENTION_DAYS", "2557"),
            ("HFS_ADMIN_COOKIE_SECURE", "true"),
            ("HFS_ADMIN_UI", "true"),
            ("HFS_AUDIT_TRUST_FORWARDED_FOR", "true"),
            ("HFS_AUTH_MODE", "write-protect"),
            ("HFS_BULK_EXPORT_BATCH_SIZE", "5000"),
            ("HFS_BULK_SUBMIT_FILE_CONCURRENCY", "4"),
            ("HFS_IDP", "on"),
            ("HFS_MANAGER", "on"),
            ("HFS_PG_CONNECT_TIMEOUT_SECS", "10"),
            ("HFS_PG_MAX_CONNECTIONS", "64"),
            ("HFS_PG_SP_FINGERPRINT_TTL_MS", "1000"),
            ("HFS_PG_STATEMENT_TIMEOUT_MS", "60000"),
            ("HFS_VALIDATION_STORED_PROFILES", "true"),
        ];
        assert!(with(&prod).is_empty(), "{:?}", with(&prod));
    }
}
