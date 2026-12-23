//! The `HFS_*` environment variables some Helios component reads, so that
//! startup can warn about one that is set but read by nothing (#2707). A
//! misspelt or retired name leaves the setting it meant at its default, and
//! for a security setting such as the tenant claim that default can be the
//! unsafe one.

/// Prefixes of the variables test harnesses and scripts read, which no server
/// does.
const HARNESS_PREFIXES: [&str; 3] = ["HFS_TEST_", "HFS_E2E_", "HFS_BENCH_"];

/// Every `HFS_*` variable a crate of this workspace reads, in byte order. The
/// test `the_list_is_every_variable_the_sources_name` keeps it equal to the
/// quoted `"HFS_…"` literals under `crates/*/src` and in `crates/*/build.rs`,
/// harness variables aside.
const KNOWN: &[&str] = &[
    "HFS_ADMIN_ALLOWED_ORIGINS",
    "HFS_ADMIN_COOKIE_SECURE",
    "HFS_ADMIN_PASSWORD",
    "HFS_ADMIN_PASSWORD_FILE",
    "HFS_ADMIN_SESSION_IDLE_MINUTES",
    "HFS_ADMIN_TOKEN_SCOPE",
    "HFS_ADMIN_TRUSTED_PROXIES",
    "HFS_ADMIN_UI",
    "HFS_ADMIN_USER",
    "HFS_ALLOWED_HOSTS",
    "HFS_AUDIT_AUTH_EVENTS",
    "HFS_AUDIT_BACKEND",
    "HFS_AUDIT_BACKFILL",
    "HFS_AUDIT_BATCH_SIZE",
    "HFS_AUDIT_CLOUDWATCH_LOG_GROUP",
    "HFS_AUDIT_CLOUDWATCH_LOG_STREAM",
    "HFS_AUDIT_CLOUDWATCH_REGION",
    "HFS_AUDIT_DATABASE_URL",
    "HFS_AUDIT_EXCLUDE_PATHS",
    "HFS_AUDIT_FALLBACK_FILE",
    "HFS_AUDIT_FILE_PATH",
    "HFS_AUDIT_MONGODB_DATABASE",
    "HFS_AUDIT_QUEUE_CAPACITY",
    "HFS_AUDIT_READS",
    "HFS_AUDIT_RETENTION_ARCHIVE_DIR",
    "HFS_AUDIT_RETENTION_BATCH",
    "HFS_AUDIT_RETENTION_DAYS",
    "HFS_AUDIT_RETENTION_INTERVAL_HOURS",
    "HFS_AUDIT_S3_BUCKET",
    "HFS_AUDIT_S3_PREFIX",
    "HFS_AUDIT_S3_REGION",
    "HFS_AUDIT_S3_VALIDATE_BUCKETS",
    "HFS_AUDIT_SHUTDOWN_TIMEOUT",
    "HFS_AUDIT_SOURCE_OBSERVER",
    "HFS_AUDIT_TENANT",
    "HFS_AUDIT_TRUST_FORWARDED_FOR",
    "HFS_AUDIT_WRITERS",
    "HFS_AUTH",
    "HFS_AUTH_ALGORITHMS",
    "HFS_AUTH_AUDIENCE",
    "HFS_AUTH_CLOCK_SKEW_SECONDS",
    "HFS_AUTH_ENABLED",
    "HFS_AUTH_ENCOUNTER_CLAIM",
    "HFS_AUTH_FHIR_USER_CLAIM",
    "HFS_AUTH_ISSUER",
    "HFS_AUTH_JWKS_MAX_AGE_SECONDS",
    "HFS_AUTH_JWKS_MIN_REFRESH_INTERVAL",
    "HFS_AUTH_JWKS_URL",
    "HFS_AUTH_MODE",
    "HFS_AUTH_PATIENT_CLAIM",
    "HFS_AUTH_PATIENT_NON_COMPARTMENT",
    "HFS_AUTH_PATIENT_SHARED_TYPES",
    "HFS_AUTH_REQUIRE_TENANT_CLAIM",
    "HFS_AUTH_TENANT_CLAIM",
    "HFS_BASE_URL",
    "HFS_BATCH_MAX_CONCURRENCY",
    "HFS_BUILD_GIT_SHA",
    "HFS_BUILD_VERSION_SUFFIX",
    "HFS_BULK_EXPORT_BATCH_SIZE",
    "HFS_BULK_EXPORT_CLEANUP_INTERVAL",
    "HFS_BULK_EXPORT_DISABLE_LOCAL_WORKER",
    "HFS_BULK_EXPORT_ENABLED",
    "HFS_BULK_EXPORT_FILE_URL_TTL",
    "HFS_BULK_EXPORT_HEARTBEAT_INTERVAL",
    "HFS_BULK_EXPORT_LEASE_DURATION",
    "HFS_BULK_EXPORT_MAX_ATTEMPTS",
    "HFS_BULK_EXPORT_MAX_CONCURRENT_ANONYMOUS",
    "HFS_BULK_EXPORT_MAX_CONCURRENT_PER_TENANT",
    "HFS_BULK_EXPORT_OUTPUT_BACKEND",
    "HFS_BULK_EXPORT_OUTPUT_DIR",
    "HFS_BULK_EXPORT_OUTPUT_SHARED",
    "HFS_BULK_EXPORT_OUTPUT_TTL",
    "HFS_BULK_EXPORT_REQUIRES_ACCESS_TOKEN",
    "HFS_BULK_EXPORT_S3_BUCKET",
    "HFS_BULK_EXPORT_S3_ENDPOINT",
    "HFS_BULK_EXPORT_S3_FORCE_PATH_STYLE",
    "HFS_BULK_EXPORT_S3_REGION",
    "HFS_BULK_EXPORT_SINCE_NEWLY_ADDED",
    "HFS_BULK_EXPORT_WORKER_CONCURRENCY",
    "HFS_BULK_SUBMIT_ALLOW_OUTBOUND_OAUTH_WITHOUT_AUTH",
    "HFS_BULK_SUBMIT_ALLOW_PRIVATE_NETWORKS",
    "HFS_BULK_SUBMIT_ALLOW_SUBSCRIPTIONS",
    "HFS_BULK_SUBMIT_BATCH_SIZE",
    "HFS_BULK_SUBMIT_BATCH_WRITERS",
    "HFS_BULK_SUBMIT_BLOCK_CONCURRENT_SUBMISSION",
    "HFS_BULK_SUBMIT_BULK_INDEX_REBUILD",
    "HFS_BULK_SUBMIT_CLEANUP_INTERVAL",
    "HFS_BULK_SUBMIT_CLIENT_ID",
    "HFS_BULK_SUBMIT_DECRYPTION_KEY",
    "HFS_BULK_SUBMIT_DEFER_INDEXING",
    "HFS_BULK_SUBMIT_DISABLE_LOCAL_WORKER",
    "HFS_BULK_SUBMIT_ENABLED",
    "HFS_BULK_SUBMIT_ENCRYPTED_FILE_FETCH_TIMEOUT",
    "HFS_BULK_SUBMIT_ENCRYPTED_MEMORY_BUDGET_BYTES",
    "HFS_BULK_SUBMIT_FAILED_FETCH_BUDGET",
    "HFS_BULK_SUBMIT_FETCH_READ_TIMEOUT",
    "HFS_BULK_SUBMIT_FILE_CONCURRENCY",
    "HFS_BULK_SUBMIT_FILE_URL_TTL",
    "HFS_BULK_SUBMIT_HEARTBEAT_INTERVAL",
    "HFS_BULK_SUBMIT_INDEX_COALESCE",
    "HFS_BULK_SUBMIT_INDEX_CONCURRENCY",
    "HFS_BULK_SUBMIT_INDEX_DURING_INGEST",
    "HFS_BULK_SUBMIT_INDEX_MAX_WAIT",
    "HFS_BULK_SUBMIT_INDEX_PAGE_BYTES",
    "HFS_BULK_SUBMIT_INDEX_QUEUE",
    "HFS_BULK_SUBMIT_LEASE_DURATION",
    "HFS_BULK_SUBMIT_MANIFEST_FETCH_TIMEOUT",
    "HFS_BULK_SUBMIT_MANIFEST_PAGE_SIZE",
    "HFS_BULK_SUBMIT_MAX_ATTEMPTS",
    "HFS_BULK_SUBMIT_MAX_CONCURRENT_ANONYMOUS",
    "HFS_BULK_SUBMIT_MAX_CONCURRENT_PER_TENANT",
    "HFS_BULK_SUBMIT_MAX_ENCRYPTED_FILE_BYTES",
    "HFS_BULK_SUBMIT_MAX_LINE_BYTES",
    "HFS_BULK_SUBMIT_MAX_MANIFEST_BYTES",
    "HFS_BULK_SUBMIT_MAX_QUEUED_MANIFESTS_PER_SUBMISSION",
    "HFS_BULK_SUBMIT_MIN_STREAM_BYTES_PER_SEC",
    "HFS_BULK_SUBMIT_MIN_STREAM_WINDOW",
    "HFS_BULK_SUBMIT_OUTBOUND_SCOPE",
    "HFS_BULK_SUBMIT_OUTPUT_BACKEND",
    "HFS_BULK_SUBMIT_OUTPUT_DIR",
    "HFS_BULK_SUBMIT_OUTPUT_SHARED",
    "HFS_BULK_SUBMIT_OUTPUT_TTL",
    "HFS_BULK_SUBMIT_POLL_RATE_LIMIT",
    "HFS_BULK_SUBMIT_POLL_RATE_WINDOW",
    "HFS_BULK_SUBMIT_PRE_INGEST_RETRY_AFTER",
    "HFS_BULK_SUBMIT_PRIVATE_KEY",
    "HFS_BULK_SUBMIT_PROVIDER_TENANTS",
    "HFS_BULK_SUBMIT_REINDEX_IDS_MAX",
    "HFS_BULK_SUBMIT_REINDEX_SINCE_MARGIN",
    "HFS_BULK_SUBMIT_REQUIRES_ACCESS_TOKEN",
    "HFS_BULK_SUBMIT_RETRY_AFTER",
    "HFS_BULK_SUBMIT_S3_BUCKET",
    "HFS_BULK_SUBMIT_S3_ENDPOINT",
    "HFS_BULK_SUBMIT_S3_FORCE_PATH_STYLE",
    "HFS_BULK_SUBMIT_S3_INGEST_CONCURRENCY",
    "HFS_BULK_SUBMIT_S3_REGION",
    "HFS_BULK_SUBMIT_SIGNING_ALG",
    "HFS_BULK_SUBMIT_SIZING_TIMEOUT",
    "HFS_BULK_SUBMIT_SKIP_UNCHANGED",
    "HFS_BULK_SUBMIT_STATUS_WAITS_FOR_INDEX",
    "HFS_BULK_SUBMIT_SUBMITTERS",
    "HFS_BULK_SUBMIT_TRUSTED_PROVIDERS",
    "HFS_BULK_SUBMIT_WORKER_CONCURRENCY",
    "HFS_CLUSTER",
    "HFS_CLUSTER_SYNC_INTERVAL_MS",
    "HFS_COMPARTMENT_INCLUDE_AUDIT_EVENTS",
    "HFS_COMPOSITE_SYNC_MODE",
    "HFS_COMPOSITE_SYNC_REPAIR_BATCH",
    "HFS_COMPOSITE_SYNC_REPAIR_INTERVAL",
    "HFS_COMPOSITE_SYNC_SHUTDOWN_TIMEOUT",
    "HFS_CONSOLE_ALLOWED_ORIGINS",
    "HFS_CONSOLE_ALLOW_ANONYMOUS_ADMIN",
    "HFS_CONSOLE_ANONYMOUS_ROLE",
    "HFS_CONSOLE_AUTH_MODE",
    "HFS_CONSOLE_BREAK_GLASS",
    "HFS_CONSOLE_LOCKOUT_FAILURES",
    "HFS_CONSOLE_LOCKOUT_MINUTES",
    "HFS_CONSOLE_OIDC_ADMIN_VALUES",
    "HFS_CONSOLE_OIDC_CLIENT_ID",
    "HFS_CONSOLE_OIDC_CLIENT_SECRET",
    "HFS_CONSOLE_OIDC_CLIENT_SECRET_FILE",
    "HFS_CONSOLE_OIDC_DEFAULT_ROLE",
    "HFS_CONSOLE_OIDC_EDITOR_VALUES",
    "HFS_CONSOLE_OIDC_ISSUER",
    "HFS_CONSOLE_OIDC_ROLE_CLAIM",
    "HFS_CONSOLE_OIDC_SCOPES",
    "HFS_CONSOLE_OIDC_VIEWER_VALUES",
    "HFS_CONSOLE_PASSWORD_MIN_LENGTH",
    "HFS_CONSOLE_PUBLIC_URL",
    "HFS_CONSOLE_RECHECK_MS",
    "HFS_CONSOLE_SESSION_ABSOLUTE_HOURS",
    "HFS_CONSOLE_SESSION_IDLE_MINUTES",
    "HFS_CORE_TERMINOLOGY",
    "HFS_CORS_HEADERS",
    "HFS_CORS_METHODS",
    "HFS_CORS_ORIGINS",
    "HFS_CQL_ENGINE_URL",
    "HFS_DASHBOARD_IDLE_REFRESH_SECS",
    "HFS_DASHBOARD_RECONCILE_SECS",
    "HFS_DASHBOARD_REFRESH_SECS",
    "HFS_DATABASE_URL",
    "HFS_DATA_DIR",
    "HFS_DEFAULT_FHIR_VERSION",
    "HFS_DEFAULT_PAGE_SIZE",
    "HFS_DEFAULT_TENANT",
    "HFS_ELASTICSEARCH_BULK_CONCURRENCY",
    "HFS_ELASTICSEARCH_BULK_MAX_BYTES",
    "HFS_ELASTICSEARCH_CONTAINED_SWEEP_CONCURRENCY",
    "HFS_ELASTICSEARCH_INDEX_PREFIX",
    "HFS_ELASTICSEARCH_MAX_TERMS_COUNT",
    "HFS_ELASTICSEARCH_NESTED_OBJECTS_LIMIT",
    "HFS_ELASTICSEARCH_NODES",
    "HFS_ELASTICSEARCH_PASSWORD",
    "HFS_ELASTICSEARCH_REFRESH_INTERVAL",
    "HFS_ELASTICSEARCH_REINDEX_PREPARE_THREADS",
    "HFS_ELASTICSEARCH_REINDEX_REFRESH",
    "HFS_ELASTICSEARCH_REQUEST_TIMEOUT_MS",
    "HFS_ELASTICSEARCH_USERNAME",
    "HFS_ELASTICSEARCH_WRITE_REFRESH",
    "HFS_ENABLE_CORS",
    "HFS_ENABLE_REQUEST_ID",
    "HFS_ENABLE_VERSIONING",
    "HFS_ENDPOINTS_FILE",
    "HFS_EVERYTHING_MAX_UNPAGED",
    "HFS_EXPERIMENT_CACHE_KB",
    "HFS_EXPORT_CLEANUP_INTERVAL",
    "HFS_EXPORT_CONTROLLER",
    "HFS_EXPORT_DIR",
    "HFS_EXPORT_MAX_CONCURRENCY",
    "HFS_EXPORT_MAX_JOBS_ANONYMOUS",
    "HFS_EXPORT_MAX_JOBS_PER_TENANT",
    "HFS_EXPORT_MAX_RUNNING_JOBS_PER_TENANT",
    "HFS_EXPORT_OUTPUT_TTL",
    "HFS_EXPORT_PRESIGN_TTL_SECS",
    "HFS_EXPORT_S3_BUCKET",
    "HFS_EXPORT_S3_ENDPOINT",
    "HFS_EXPORT_S3_FORCE_PATH_STYLE",
    "HFS_EXPORT_S3_REGION",
    "HFS_EXPORT_SHARD_ROWS",
    "HFS_EXPORT_SINK",
    "HFS_EXPORT_VIEW_TIMEOUT_SECS",
    "HFS_GIT_SHA",
    "HFS_IDP",
    "HFS_IDP_BACKCHANNEL_CA_FILE",
    "HFS_IDP_DEV_SEED",
    "HFS_IDP_DEV_SEED_SECRETS",
    "HFS_IDP_DIAGNOSTIC_TIMEOUT_SECS",
    "HFS_IDP_DIAGNOSTIC_VIA",
    "HFS_IDP_INTERNAL_URL",
    "HFS_IDP_PUBLIC_BASE",
    "HFS_IDP_SMTP_ENCRYPTION",
    "HFS_IDP_SMTP_FROM",
    "HFS_IDP_SMTP_FROM_NAME",
    "HFS_IDP_SMTP_HOST",
    "HFS_IDP_SMTP_PASSWORD",
    "HFS_IDP_SMTP_PORT",
    "HFS_IDP_SMTP_USERNAME",
    "HFS_IDP_TRUST_FORWARDED",
    "HFS_INDEX_THREADS",
    "HFS_INSTANCE_ID",
    "HFS_JOB_STORE_BACKEND",
    "HFS_JWT_TENANT_CLAIM",
    "HFS_LARGE_BUNDLE_CONCURRENCY",
    "HFS_LOG_LEVEL",
    "HFS_MANAGER",
    "HFS_MANAGER_ALLOW_URL_TENANTS",
    "HFS_MAX_BODY_SIZE",
    "HFS_MAX_PAGE_SIZE",
    "HFS_MONGODB",
    "HFS_MONGODB_ADAPTIVE_OFFSET_PAGING",
    "HFS_MONGODB_BROAD_SEARCH_CONCURRENCY",
    "HFS_MONGODB_BROAD_TOTAL_CONCURRENCY",
    "HFS_MONGODB_BULK_INGEST_INDEX_CONCURRENCY",
    "HFS_MONGODB_CONNECT_TIMEOUT_MS",
    "HFS_MONGODB_COUNT_BY_TENANT_MAX_TIME_MS",
    "HFS_MONGODB_DATABASE",
    "HFS_MONGODB_DEFERRED_INDEX_REPAIR_INTERVAL",
    "HFS_MONGODB_INDEX_BUILD",
    "HFS_MONGODB_MAX_CONCURRENT_TRANSACTION_BUNDLES",
    "HFS_MONGODB_MAX_CONNECTIONS",
    "HFS_MONGODB_MAX_INCLUDED_RESOURCES",
    "HFS_MONGODB_MISSING_METADATA",
    "HFS_MONGODB_PROBE_TIMEOUT_MS",
    "HFS_MONGODB_QUERY_TAGS",
    "HFS_MONGODB_REINDEX_OVERLAP",
    "HFS_MONGODB_REINDEX_PREFETCH",
    "HFS_MONGODB_REINDEX_PREPARE_THREADS",
    "HFS_MONGODB_SEARCH_TIMEOUT_MS",
    "HFS_MONGODB_SERVER_SELECTION_TIMEOUT_MS",
    "HFS_MONGODB_SOF_CURSOR_BATCH_SIZE",
    "HFS_MONGODB_TRANSACTION_BUNDLE_DEFERRED_INDEX_ENTRIES",
    "HFS_MONGODB_TRANSACTION_BUNDLE_MAX_PAYLOAD_BYTES",
    "HFS_MONGODB_TRANSACTION_BUNDLE_WEIGHT_ENTRIES",
    "HFS_MONGODB_URI",
    "HFS_MONGODB_URL",
    "HFS_NL_SEARCH_API_KEY",
    "HFS_NL_SEARCH_BASE_URL",
    "HFS_NL_SEARCH_DAILY_LIMIT",
    "HFS_NL_SEARCH_ENABLED",
    "HFS_NL_SEARCH_GLOBAL_DAILY_LIMIT",
    "HFS_NL_SEARCH_MAX_CHARS",
    "HFS_NL_SEARCH_MODEL",
    "HFS_NL_SEARCH_RATE_LIMIT",
    "HFS_NL_SEARCH_RATE_WINDOW_SECS",
    "HFS_OUTBOUND_ALLOW",
    "HFS_OUTBOUND_BEARER_TOKEN",
    "HFS_PACKAGES",
    "HFS_PACKAGE_CACHE_DIR",
    "HFS_PACKAGE_MARKETPLACE",
    "HFS_PACKAGE_MAX_ENTRY",
    "HFS_PACKAGE_MAX_SIZE",
    "HFS_PACKAGE_MAX_UNPACKED",
    "HFS_PACKAGE_REGISTRY",
    "HFS_PERF_PHASES",
    "HFS_PG_ALLOW_NEWER_SCHEMA",
    "HFS_PG_BULK_INDEX_BUILD_CONCURRENCY",
    "HFS_PG_BULK_INDEX_MAINTENANCE_WORK_MEM",
    "HFS_PG_CHANNEL_BINDING",
    "HFS_PG_CONNECT_TIMEOUT_SECS",
    "HFS_PG_COUNT_BY_TENANT_STATEMENT_TIMEOUT_MS",
    "HFS_PG_DBNAME",
    "HFS_PG_ELIGIBLE_CACHE",
    "HFS_PG_HOST",
    "HFS_PG_INDEX_COUNT",
    "HFS_PG_MAX_CONNECTIONS",
    "HFS_PG_PASSWORD",
    "HFS_PG_PLAN_CACHE_MODE",
    "HFS_PG_POOL_WAIT_TIMEOUT_SECS",
    "HFS_PG_PORT",
    "HFS_PG_SP_FINGERPRINT_TTL_MS",
    "HFS_PG_SSL_CERT",
    "HFS_PG_SSL_KEY",
    "HFS_PG_SSL_MODE",
    "HFS_PG_SSL_ROOT_CERT",
    "HFS_PG_STATEMENT_CACHE_MAX",
    "HFS_PG_STATEMENT_TIMEOUT_MS",
    "HFS_PG_USER",
    "HFS_POSTGRES_REINDEX_WIDTH",
    "HFS_PROFILE_BUNDLES",
    "HFS_PROFILE_CORPUS",
    "HFS_RATE_LIMIT_ANONYMOUS",
    "HFS_RATE_LIMIT_AUTHENTICATED",
    "HFS_RATE_LIMIT_BURST_SECONDS",
    "HFS_RATE_LIMIT_IPV6_PREFIX",
    "HFS_RATE_LIMIT_TRUSTED_PROXIES",
    "HFS_READINESS_REQUIRE_TERMINOLOGY",
    "HFS_REINDEX_BATCH_BYTES",
    "HFS_REINDEX_BATCH_SIZE",
    "HFS_REINDEX_CONCURRENCY",
    "HFS_REINDEX_PREFETCH",
    "HFS_REINDEX_STREAMS",
    "HFS_REQUEST_TIMEOUT",
    "HFS_REQUIRE_IF_MATCH",
    "HFS_RETURN_GONE",
    "HFS_S3_ALLOW_HTTP",
    "HFS_S3_BUCKET",
    "HFS_S3_ENDPOINT",
    "HFS_S3_FORCE_PATH_STYLE",
    "HFS_S3_KEYSPACE_LAYOUT",
    "HFS_S3_PREFIX",
    "HFS_S3_REGION",
    "HFS_S3_SCAN_CONCURRENCY",
    "HFS_S3_SYSTEM_BUCKET",
    "HFS_S3_TENANCY",
    "HFS_S3_TENANT_BUCKETS",
    "HFS_S3_VALIDATE_BUCKETS",
    "HFS_SEARCH_EXPANSION_CACHE_TTL_SECS",
    "HFS_SEARCH_EXPANSION_MAX_CODES",
    "HFS_SEARCH_EXPANSION_PAGE_SIZE",
    "HFS_SEARCH_PARAM_CACHE_MAX_TENANTS",
    "HFS_SEARCH_PARAM_CACHE_TTL",
    "HFS_SEARCH_TERMINOLOGY_FAIL",
    "HFS_SECRET_KEYS",
    "HFS_SECRET_KEYS_FILE",
    "HFS_SEED_CONFORMANCE",
    "HFS_SERVER_HOST",
    "HFS_SERVER_PORT",
    "HFS_SHUTDOWN_TIMEOUT",
    "HFS_SMART_AUTHORIZE_ENDPOINT",
    "HFS_SMART_CAPABILITIES",
    "HFS_SMART_END_SESSION_ENDPOINT",
    "HFS_SMART_GRANT_TYPES",
    "HFS_SMART_INTROSPECTION_ENDPOINT",
    "HFS_SMART_JWKS_URL",
    "HFS_SMART_MANAGEMENT_ENDPOINT",
    "HFS_SMART_REGISTRATION_ENDPOINT",
    "HFS_SMART_REVOCATION_ENDPOINT",
    "HFS_SMART_SCOPES_SUPPORTED",
    "HFS_SMART_TOKEN_AUTH_METHODS",
    "HFS_SMART_TOKEN_ENDPOINT",
    "HFS_SOF_ENABLED",
    "HFS_SOF_MATERIALIZED_VIEWS",
    "HFS_SOF_MATERIALIZED_VIEWS_INTERVAL_SECS",
    "HFS_SOF_MATERIALIZED_VIEWS_WAIT_SECS",
    "HFS_SOF_RUNNER_HEADER",
    "HFS_SOF_SQLQUERY_MAX_ROWS",
    "HFS_SOF_SQLQUERY_MAX_SOURCE_ROWS_PER_VD",
    "HFS_SOF_SQLQUERY_MAX_VDS",
    "HFS_SOF_SQLQUERY_TIMEOUT_SECS",
    "HFS_SQLITE_INDEX_BUILD_CACHE_KB",
    "HFS_SQLITE_INDEX_BUILD_THREADS",
    "HFS_SQLITE_REBUILD_TOKEN_INDEX",
    "HFS_SQLITE_SEARCH_PROBE",
    "HFS_STORAGE_BACKEND",
    "HFS_SUBSCRIPTIONS_ENABLED",
    "HFS_SUBSCRIPTIONS_FANOUT",
    "HFS_SUBSCRIPTION_ALLOW_PRIVATE_ENDPOINTS",
    "HFS_SUBSCRIPTION_DISPATCH_CONCURRENCY",
    "HFS_SUBSCRIPTION_DISPATCH_CONCURRENCY_PER_TENANT",
    "HFS_SUBSCRIPTION_EVENT_HISTORY_SIZE",
    "HFS_SUBSCRIPTION_EVENT_QUEUE_CAPACITY",
    "HFS_SUBSCRIPTION_EVENT_QUEUE_CAPACITY_PER_TENANT",
    "HFS_SUBSCRIPTION_HANDSHAKE_CONCURRENCY",
    "HFS_SUBSCRIPTION_HANDSHAKE_INITIAL_DELAY_MS",
    "HFS_SUBSCRIPTION_HANDSHAKE_MAX_ATTEMPTS",
    "HFS_SUBSCRIPTION_HANDSHAKE_RETRY_BASE_MS",
    "HFS_SUBSCRIPTION_HANDSHAKE_RETRY_MAX_MS",
    "HFS_SUBSCRIPTION_MAX_PENDING_NOTIFICATIONS",
    "HFS_SUBSCRIPTION_MAX_PENDING_NOTIFICATIONS_PER_TENANT",
    "HFS_SUBSCRIPTION_MAX_SUBSCRIPTIONS_PER_TENANT",
    "HFS_SUBSCRIPTION_MESSAGE_SOURCE_ENDPOINT",
    "HFS_SUBSCRIPTION_MESSAGING_BEARER_TOKEN",
    "HFS_SUBSCRIPTION_MESSAGING_CREDENTIAL_HOSTS",
    "HFS_SUBSCRIPTION_MESSAGING_ENABLED",
    "HFS_SUBSCRIPTION_PERSIST_STATUS",
    "HFS_SUBSCRIPTION_PER_SUBSCRIPTION_QUEUE_CAPACITY",
    "HFS_SUBSCRIPTION_REHYDRATE",
    "HFS_SUBSCRIPTION_REHYDRATE_BATCH_SIZE",
    "HFS_SUBSCRIPTION_REHYDRATE_HANDSHAKE",
    "HFS_SUBSCRIPTION_REHYDRATE_HANDSHAKE_CONCURRENCY",
    "HFS_SUBSCRIPTION_SMTP_ALLOWED_RECIPIENT_DOMAINS",
    "HFS_SUBSCRIPTION_SMTP_ALLOW_FROM_OVERRIDE",
    "HFS_SUBSCRIPTION_SMTP_DEFAULT_SUBJECT",
    "HFS_SUBSCRIPTION_SMTP_ENCRYPTION",
    "HFS_SUBSCRIPTION_SMTP_FROM",
    "HFS_SUBSCRIPTION_SMTP_HOST",
    "HFS_SUBSCRIPTION_SMTP_PASSWORD",
    "HFS_SUBSCRIPTION_SMTP_PORT",
    "HFS_SUBSCRIPTION_SMTP_TIMEOUT_SECS",
    "HFS_SUBSCRIPTION_SMTP_USERNAME",
    "HFS_SUBSCRIPTION_STATUS_WRITE_TIMEOUT_MS",
    "HFS_SUBSCRIPTION_WS_BIND_TIMEOUT_SECS",
    "HFS_SUBSCRIPTION_WS_IDLE_TIMEOUT_SECS",
    "HFS_SUBSCRIPTION_WS_MAX_CLIENTS_PER_SUBSCRIPTION",
    "HFS_SUBSCRIPTION_WS_MAX_CONNECTIONS_PER_TENANT",
    "HFS_SUBSCRIPTION_WS_MAX_MESSAGE_BYTES",
    "HFS_SUBSCRIPTION_WS_MAX_QUEUED_BYTES",
    "HFS_SUBSCRIPTION_WS_MAX_UNBOUND_CONNECTIONS",
    "HFS_SUBSCRIPTION_WS_PING_INTERVAL_SECS",
    "HFS_SUBSCRIPTION_WS_QUEUE_CAPACITY",
    "HFS_SUBSCRIPTION_WS_SEND_TIMEOUT_SECS",
    "HFS_SYNC_ENABLED",
    "HFS_SYNC_EXTERNAL",
    "HFS_SYNC_HTTP_TIMEOUT_SECS",
    "HFS_SYNC_LEASE_SECS",
    "HFS_SYNC_PAGE_SIZE",
    "HFS_SYNC_SAFETY_LAG_MS",
    "HFS_SYNC_WORKERS",
    "HFS_TENANT_REQUIRE_PROVISIONED",
    "HFS_TENANT_ROUTING_MODE",
    "HFS_TENANT_STRICT_VALIDATION",
    "HFS_TERMINOLOGY",
    "HFS_TERMINOLOGY_ADMIN",
    "HFS_TERMINOLOGY_AUDIT_READS",
    "HFS_TERMINOLOGY_AUTH",
    "HFS_TERMINOLOGY_AUTH_ALGORITHMS",
    "HFS_TERMINOLOGY_AUTH_AUDIENCE",
    "HFS_TERMINOLOGY_AUTH_CLOCK_SKEW_SECONDS",
    "HFS_TERMINOLOGY_AUTH_ISSUER",
    "HFS_TERMINOLOGY_AUTH_JWKS_URL",
    "HFS_TERMINOLOGY_AUTO_SUPPLEMENTS",
    "HFS_TERMINOLOGY_BOOTSTRAP_BATCH_SIZE",
    "HFS_TERMINOLOGY_BOOTSTRAP_DIR",
    "HFS_TERMINOLOGY_CACHE_SYNC_INTERVAL_MS",
    "HFS_TERMINOLOGY_DATABASE_URL",
    "HFS_TERMINOLOGY_DATA_DIR",
    "HFS_TERMINOLOGY_DISK_HEADROOM",
    "HFS_TERMINOLOGY_IMPORT_BATCH_SIZE",
    "HFS_TERMINOLOGY_IMPORT_BLOCKING_THREADS",
    "HFS_TERMINOLOGY_IMPORT_DEFER_EVICTION",
    "HFS_TERMINOLOGY_IMPORT_DIR",
    "HFS_TERMINOLOGY_IMPORT_DUTY",
    "HFS_TERMINOLOGY_IMPORT_LANGUAGES",
    "HFS_TERMINOLOGY_IMPORT_MAX_PAUSE_MS",
    "HFS_TERMINOLOGY_IMPORT_PG_POOL_SIZE",
    "HFS_TERMINOLOGY_IMPORT_PROBE_SLOW_MS",
    "HFS_TERMINOLOGY_IMPORT_SYNC_COMMIT",
    "HFS_TERMINOLOGY_IMPORT_THREADS",
    "HFS_TERMINOLOGY_LOINC_PARTS_AND_ANSWERS",
    "HFS_TERMINOLOGY_LOINC_PROPERTIES",
    "HFS_TERMINOLOGY_MAX_BODY_SIZE",
    "HFS_TERMINOLOGY_MAX_EXPANSION_SIZE",
    "HFS_TERMINOLOGY_MAX_RESPONSE_BYTES",
    "HFS_TERMINOLOGY_MAX_UPLOAD_SIZE",
    "HFS_TERMINOLOGY_OPERATION_PERMITS",
    "HFS_TERMINOLOGY_PACKAGE_REGISTRY",
    "HFS_TERMINOLOGY_PG_CONNECT_TIMEOUT_SECS",
    "HFS_TERMINOLOGY_PG_POOL_SIZE",
    "HFS_TERMINOLOGY_PG_POOL_WAIT_TIMEOUT_SECS",
    "HFS_TERMINOLOGY_PG_STATEMENT_TIMEOUT_MS",
    "HFS_TERMINOLOGY_PUBLIC_URL",
    "HFS_TERMINOLOGY_RATE_LIMIT_ANONYMOUS",
    "HFS_TERMINOLOGY_READONLY",
    "HFS_TERMINOLOGY_REQUEST_TIMEOUT",
    "HFS_TERMINOLOGY_REQUIRE_AUTH_FOR_WRITES",
    "HFS_TERMINOLOGY_SCHEMA",
    "HFS_TERMINOLOGY_SERVER",
    "HFS_TERMINOLOGY_SERVER_TOKEN",
    "HFS_TERMINOLOGY_SERVER_TOKEN_FILE",
    "HFS_TERMINOLOGY_TIMEOUT_SECS",
    "HFS_TERMINOLOGY_UPLOAD_CHUNK_SIZE",
    "HFS_TRUSTED_PROXIES",
    "HFS_UI_ENABLED",
    "HFS_UI_FRAME_ANCESTORS",
    "HFS_UI_LOGIN_CLIENT_ID",
    "HFS_UI_LOGIN_CLIENT_SECRET",
    "HFS_UI_LOGIN_COOKIE_SECURE",
    "HFS_UI_LOGIN_REDIRECT_URI",
    "HFS_UI_LOGIN_SCOPES",
    "HFS_UPDATE_SOF_GOLDEN",
    "HFS_VALIDATION_BEST_PRACTICE",
    "HFS_VALIDATION_CHUNK_SIZE",
    "HFS_VALIDATION_CONSTRAINTS",
    "HFS_VALIDATION_CONSTRAINT_BUDGET_MS",
    "HFS_VALIDATION_DISPLAY_ISSUES",
    "HFS_VALIDATION_EMPTY_INVARIANT",
    "HFS_VALIDATION_EXTENSIBLE_BINDINGS",
    "HFS_VALIDATION_HL7_URLS",
    "HFS_VALIDATION_IG_GLOBAL",
    "HFS_VALIDATION_LOG_FILE",
    "HFS_VALIDATION_LOG_FILE_MAX_FILES",
    "HFS_VALIDATION_LOG_FILE_MAX_MB",
    "HFS_VALIDATION_LOG_FILE_QUEUE",
    "HFS_VALIDATION_LOG_INTERVAL_SECS",
    "HFS_VALIDATION_LOG_LINES_PER_KEY",
    "HFS_VALIDATION_LOG_MAX_KEYS",
    "HFS_VALIDATION_META_PROFILES",
    "HFS_VALIDATION_MODE",
    "HFS_VALIDATION_PROFILE_CACHE",
    "HFS_VALIDATION_REHYDRATE",
    "HFS_VALIDATION_REHYDRATE_BATCH_SIZE",
    "HFS_VALIDATION_REHYDRATE_WAIT_MS",
    "HFS_VALIDATION_SCAN_CONCURRENCY",
    "HFS_VALIDATION_SCAN_ENABLED",
    "HFS_VALIDATION_SCAN_ISSUES_PER_RESOURCE",
    "HFS_VALIDATION_SCAN_KEEP",
    "HFS_VALIDATION_SCAN_LEASE_SECS",
    "HFS_VALIDATION_SCAN_MAX_FAILURES",
    "HFS_VALIDATION_SCAN_MAX_PER_SECOND",
    "HFS_VALIDATION_SCAN_PAGE_SIZE",
    "HFS_VALIDATION_SCAN_WORKERS",
    "HFS_VALIDATION_SHADOW_CORE",
    "HFS_VALIDATION_SIGNATURES",
    "HFS_VALIDATION_SIGNATURE_CERTS",
    "HFS_VALIDATION_SIGNATURE_TRUST",
    "HFS_VALIDATION_SIGNATURE_UNTRUSTED",
    "HFS_VALIDATION_STACK_THREAD",
    "HFS_VALIDATION_STORED_PROFILES",
    "HFS_VALIDATION_SUPPRESS_CONSTRAINTS",
    "HFS_VALIDATION_TERMINOLOGY",
    "HFS_VALIDATION_TERMINOLOGY_FAIL",
    "HFS_VALIDATION_TERMINOLOGY_TIMEOUT_MS",
    "HFS_VALIDATION_THREADS",
    "HFS_VALIDATION_UNKNOWN_EXTENSIONS",
    "HFS_VALIDATION_UNKNOWN_PROFILE",
    "HFS_VALIDATION_XML_ELEMENT_ORDER",
    "HFS_WORKER_SHUTDOWN_TIMEOUT",
];

/// Variables read under a name built at run time (`format!`), which the
/// source scan cannot see: `helios_idp_pages::limits` reads
/// `HFS_IDP_RATE_{TOKEN_CLIENT,TOKEN_IP,INTERACTIVE_IP,INTROSPECT_CLIENT,REVOKE_CLIENT}`,
/// and `helios_audit::config` reads every `HFS_AUDIT_*` as `{prefix}_AUDIT_{name}`
/// (the one below is the one no source names as a literal; `HFS_AUDIT_BACKFILL`
/// is named by the audit switch test).
const DYNAMIC: &[&str] = &[
    "HFS_AUDIT_STORE",
    "HFS_IDP_RATE_INTERACTIVE_IP",
    "HFS_IDP_RATE_INTROSPECT_CLIENT",
    "HFS_IDP_RATE_REVOKE_CLIENT",
    "HFS_IDP_RATE_TOKEN_CLIENT",
    "HFS_IDP_RATE_TOKEN_IP",
];

/// One warning for each name in `names` that starts with `HFS_`, is not
/// [`KNOWN`] and is not a harness variable, naming the closest known name
/// when one is a few edits away. Only names are read, never values.
pub(crate) fn unknown_variable_warnings<I, N>(names: I) -> Vec<String>
where
    I: IntoIterator<Item = N>,
    N: AsRef<str>,
{
    let mut unknown: Vec<String> = names
        .into_iter()
        .map(|name| name.as_ref().to_string())
        .filter(|name| {
            name.starts_with("HFS_")
                && !HARNESS_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix))
                && KNOWN.binary_search(&name.as_str()).is_err()
                && !DYNAMIC.contains(&name.as_str())
        })
        .collect();
    unknown.sort();
    unknown.dedup();
    unknown
        .into_iter()
        .map(|name| match closest_known(&name) {
            Some(known) => {
                format!("{name} is set but no Helios component reads it; did you mean {known}?")
            }
            None => format!("{name} is set but no Helios component reads it"),
        })
        .collect()
}

/// The known name fewest edits away from `name`, when that is at most a
/// quarter of its length and at most 3; the first in byte order on a tie.
fn closest_known(name: &str) -> Option<&'static str> {
    let limit = (name.len() / 4).clamp(1, 3);
    KNOWN
        .iter()
        .chain(DYNAMIC)
        .map(|known| (edit_distance(name, known), *known))
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, known)| known)
}

/// The Levenshtein distance between two names, by byte.
fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.as_bytes();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, &left) in a.as_bytes().iter().enumerate() {
        let mut current = Vec::with_capacity(b.len() + 1);
        current.push(i + 1);
        for (j, &right) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(left != right);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    /// The quoted `"HFS_…"` literals in `text`.
    fn quoted_names(text: &str, names: &mut BTreeSet<String>) {
        for (at, _) in text.match_indices("\"HFS_") {
            let rest = &text[at + 1..];
            let end = rest
                .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(rest.len());
            if rest[end..].starts_with('"') {
                names.insert(rest[..end].to_string());
            }
        }
    }

    fn scan(dir: &Path, names: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(dir).expect("read source dir") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                scan(&path, names);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path.ends_with(Path::new("hfs").join("src").join("env_names.rs"))
                && !path.ends_with(Path::new("hfs").join("src").join("env_check.rs"))
            {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    quoted_names(&text, names);
                }
            }
        }
    }

    /// The names the workspace sources read, this file and harness variables
    /// aside.
    fn source_names() -> BTreeSet<String> {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates dir");
        let mut names = BTreeSet::new();
        for entry in std::fs::read_dir(crates).expect("read crates dir") {
            let krate = entry.expect("crate entry").path();
            if krate.join("src").is_dir() {
                scan(&krate.join("src"), &mut names);
            }
            if let Ok(text) = std::fs::read_to_string(krate.join("build.rs")) {
                quoted_names(&text, &mut names);
            }
        }
        names.retain(|name| {
            !HARNESS_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
        });
        names
    }

    #[test]
    fn the_list_is_every_variable_the_sources_name() {
        let sources = source_names();
        let listed: BTreeSet<String> = KNOWN.iter().map(|name| name.to_string()).collect();
        let missing: Vec<_> = sources.difference(&listed).collect();
        let stale: Vec<_> = listed.difference(&sources).collect();
        assert!(
            missing.is_empty() && stale.is_empty(),
            "add to KNOWN in crates/hfs/src/env_names.rs: {missing:?}\n\
             remove from it, as no source names them: {stale:?}"
        );
    }

    #[test]
    fn the_list_is_in_byte_order_without_repeats() {
        for pair in KNOWN.windows(2) {
            assert!(pair[0] < pair[1], "{} then {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn a_misspelt_variable_is_named_with_the_one_it_resembles() {
        assert_eq!(
            unknown_variable_warnings(["HFS_AUTH_TENANT_CLAIMS"]),
            [
                "HFS_AUTH_TENANT_CLAIMS is set but no Helios component reads it; \
              did you mean HFS_AUTH_TENANT_CLAIM?"
            ]
        );
        assert_eq!(
            unknown_variable_warnings(["HFS_AUTH_ENABLE"]),
            ["HFS_AUTH_ENABLE is set but no Helios component reads it; \
              did you mean HFS_AUTH_ENABLED?"]
        );
    }

    #[test]
    fn a_variable_like_none_is_named_alone() {
        assert_eq!(
            unknown_variable_warnings(["HFS_NOTHING_LIKE_IT_AT_ALL"]),
            ["HFS_NOTHING_LIKE_IT_AT_ALL is set but no Helios component reads it"]
        );
    }

    #[test]
    fn known_harness_and_other_variables_are_not_warned_about() {
        assert!(
            unknown_variable_warnings([
                "HFS_AUTH_ENABLED",
                "HFS_SERVER_PORT",
                "HFS_TEST_MONGODB_URL",
                "HFS_E2E_BASE_URL",
                "PATH",
                "hfs_auth_enabled",
            ])
            .is_empty()
        );
    }

    #[test]
    fn each_unknown_variable_is_warned_about_once() {
        assert_eq!(
            unknown_variable_warnings(["HFS_NOTHING_LIKE_IT_AT_ALL", "HFS_NOTHING_LIKE_IT_AT_ALL"])
                .len(),
            1
        );
    }

    #[test]
    fn edit_distance_counts_insertions_deletions_and_substitutions() {
        assert_eq!(edit_distance("HFS_A", "HFS_A"), 0);
        assert_eq!(edit_distance("HFS_AB", "HFS_A"), 1);
        assert_eq!(edit_distance("HFS_A", "HFS_B"), 1);
        assert_eq!(edit_distance("", "HFS"), 3);
    }
}
