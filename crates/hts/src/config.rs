//! Command-line and environment configuration for the HTS binary.
//!
//! Defines the top-level [`Cli`] structure with its two subcommands
//! ([`Command::Run`] for the HTTP server and [`Command::Import`] for bulk
//! ingestion), plus the [`HtsConfig`] and [`ImportArgs`] structs that clap
//! populates from flags and `HTS_*` environment variables.
//!
//! Running `hts` with no subcommand is equivalent to `hts run` for
//! backwards-compatible behaviour.

use std::fmt;
use std::path::Path;

use clap::{Parser, Subcommand, ValueEnum};
use helios_persistence::core::database_url::redact_database_url;

// ── Top-level CLI ─────────────────────────────────────────────────────────────

/// Top-level CLI for the Helios Terminology Server.
///
/// When no subcommand is provided the server starts with default settings,
/// preserving backwards-compatible behaviour (`hts` == `hts run`).
#[derive(Parser, Debug)]
#[command(
    name = "hts",
    about = "Helios Terminology Server — FHIR Terminology Operations",
    version
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Run the FHIR Terminology HTTP server (default when no subcommand given)
    Run(HtsConfig),
    /// Bulk-import a terminology package from the filesystem
    Import(ImportArgs),
    /// Copy an HTS SQLite database into PostgreSQL (backend switch without
    /// re-importing the source terminologies)
    Migrate(MigrateArgs),
}

/// Arguments for `hts migrate`.
#[derive(Parser, Debug)]
pub struct MigrateArgs {
    /// SQLite `hts.db` to copy (opened read-only; stop the server first or
    /// pass a copy)
    #[arg(long)]
    pub from: std::path::PathBuf,

    /// PostgreSQL connection string of the target database
    #[arg(long)]
    pub to: String,

    /// Empty the target's terminology tables first instead of refusing a
    /// database that already holds terminology
    #[arg(long)]
    pub replace: bool,

    /// Do not copy the REST-created resources of the persistence store
    #[arg(long)]
    pub skip_resources: bool,

    /// Tables copied concurrently
    #[arg(long, default_value = "4")]
    pub jobs: usize,

    /// Write the per-table report as JSON to this file
    #[arg(long)]
    pub report: Option<std::path::PathBuf>,

    /// Log level (error, warn, info, debug, trace)
    #[arg(long, env = "HTS_LOG_LEVEL", default_value = "info")]
    pub log_level: String,
}

// ── Server config ─────────────────────────────────────────────────────────────

/// Configuration for the Helios Terminology Server HTTP server.
// `Debug` is hand-written below: it redacts `database_url` (#2149).
#[derive(Parser, Clone)]
pub struct HtsConfig {
    /// Server port
    #[arg(long, env = "HTS_SERVER_PORT", default_value = "8090")]
    pub port: u16,

    /// Server host to bind
    #[arg(long, env = "HTS_SERVER_HOST", default_value = "127.0.0.1")]
    pub host: String,

    /// Host names requests may be addressed to (comma-separated, or * for
    /// any).
    ///
    /// A request whose `Host` header names another host is refused with 421,
    /// which is what stops a web page from reaching a loopback-only server
    /// through DNS rebinding. Ports are not compared. Left empty, the check
    /// applies only when `host` is a loopback address, and then allows the
    /// loopback names; any other bind is not checked. The loopback names
    /// stay allowed when names are listed.
    #[arg(long, env = "HTS_ALLOWED_HOSTS", default_value = "")]
    pub allowed_hosts: String,

    /// Log level (error, warn, info, debug, trace)
    #[arg(long, env = "HTS_LOG_LEVEL", default_value = "info")]
    pub log_level: String,

    /// Database URL (SQLite file path or PostgreSQL connection string)
    #[arg(
        long,
        env = "HTS_DATABASE_URL",
        default_value = "./data/hts.db",
        hide_env_values = true
    )]
    pub database_url: String,

    /// Storage backend (sqlite | postgres)
    #[arg(long, env = "HTS_STORAGE_BACKEND", default_value = "sqlite")]
    pub storage_backend: String,

    /// Enable CORS
    #[arg(
        long,
        env = "HTS_ENABLE_CORS",
        default_value = "true",
        value_parser = helios_env_switch::arg::default_on
    )]
    pub enable_cors: bool,

    /// Allowed CORS origins (comma-separated)
    #[arg(long, env = "HTS_CORS_ORIGINS", default_value = "*")]
    pub cors_origins: String,

    /// Maximum request body size in bytes.
    ///
    /// For requests sent with `Content-Encoding`, the limit applies to the
    /// *decompressed* body, so a small highly-compressed payload cannot
    /// bypass it. Mirrors `HFS_MAX_BODY_SIZE` / `SOF_MAX_BODY_SIZE`.
    #[arg(long, env = "HTS_MAX_BODY_SIZE", default_value = "10485760")]
    pub max_body_size: usize,

    /// Seconds a request may run before HTS answers `408`. Bundle imports
    /// into a large database (SNOMED + LOINC) can take longer than the
    /// default; when one times out its write still runs to completion and
    /// holds the SQLite write lock, so later writes fail with
    /// "database is locked". Mirrors `HFS_REQUEST_TIMEOUT`.
    #[arg(long, env = "HTS_REQUEST_TIMEOUT", default_value = "30")]
    pub request_timeout: u64,
    /// Maximum size in bytes of the entries on one search page
    /// (`GET /CodeSystem`, `GET /ValueSet`, `GET /ConceptMap`). A page that
    /// would exceed it ends early and carries a `next` link for the rest. A
    /// page always holds at least one entry, so a single resource larger than
    /// the limit is still returned, alone.
    #[arg(long, env = "HTS_MAX_SEARCH_PAGE_BYTES", default_value = "10485760")]
    pub max_search_page_bytes: usize,

    /// Maximum number of codes allowed in a single ValueSet expansion.
    /// Requests that would exceed this limit receive HTTP 422 with issue
    /// code `too-costly`.
    #[arg(long, env = "HTS_MAX_EXPANSION_SIZE", default_value = "3500")]
    pub max_expansion_size: u32,

    /// Automatically apply stored CodeSystem supplements (`content=supplement`
    /// resources whose `supplements` names the CodeSystem) to `$lookup` and
    /// `$expand`, so translated designations (e.g. zh-Hant display names for
    /// ICD-10-CM or LOINC) are returned — and honoured by `displayLanguage` —
    /// without the client having to pass `useSupplement`. Set to `false` to
    /// restore the strict FHIR behaviour where supplements apply only when
    /// named explicitly (`useSupplement`) or pinned by the ValueSet
    /// (`valueset-supplement` extension).
    #[arg(
        long,
        env = "HTS_AUTO_SUPPLEMENTS",
        default_value = "true",
        action = clap::ArgAction::Set,
        value_parser = helios_env_switch::arg::default_on
    )]
    pub auto_supplements: bool,
    /// Largest expansion size a request may ask for through the
    /// `X-TOO-COSTLY-THRESHOLD` header. The header lowers the limit for its
    /// own request or raises it up to this value, never beyond. A value
    /// below `HTS_MAX_EXPANSION_SIZE` is treated as `HTS_MAX_EXPANSION_SIZE`.
    #[arg(long, env = "HTS_MAX_EXPANSION_SIZE_CEILING", default_value = "100000")]
    pub max_expansion_size_ceiling: u32,

    /// Directory of terminology distribution files to auto-import on first
    /// run. When set and pointing at an existing directory, the server
    /// checks whether the target database already contains any code
    /// systems; if none, it imports every recognized file in the
    /// directory before starting the HTTP listener. The Docker image ships
    /// with this set to `/app/terminology-data` so first `docker run`
    /// boots a populated server automatically. Leave empty to disable.
    #[arg(long, env = "HTS_BOOTSTRAP_DIR", default_value = "")]
    pub bootstrap_dir: String,

    /// How often (milliseconds) a PostgreSQL-backed server polls the shared
    /// `terminology_epoch` counter and drops its response caches when another
    /// replica, a `hts import` run or a hand-written SQL change moved it.
    /// Bounds cross-replica staleness of `$expand` / `$validate-code` /
    /// `$lookup` / `$translate` / `$subsumes`. `0` disables the poller (a
    /// single replica that is the only writer). Ignored for SQLite.
    #[arg(long, env = "HTS_CACHE_SYNC_INTERVAL_MS", default_value = "1000")]
    pub cache_sync_interval_ms: u64,

    /// Number of concepts per import batch during bootstrap sync. Each batch
    /// is one database transaction plus fixed per-batch bookkeeping (metadata
    /// upsert, cache invalidation), so larger batches amortize that overhead
    /// for big terminologies (SNOMED CT, LOINC) at the cost of peak memory.
    /// Mirrors the `--batch-size` flag of `hts import` (whose default stays
    /// at 500 for memory-constrained ad-hoc runs).
    #[arg(long, env = "HTS_BOOTSTRAP_BATCH_SIZE", default_value = "5000")]
    pub bootstrap_batch_size: usize,

    /// Comma-separated BCP-47 language tags to import from multilingual
    /// terminology distributions (SNOMED CT RF2 descriptions, LOINC
    /// linguistic variants), e.g. `de,fr-FR`. Matching is BCP-47-aware
    /// (`de` admits `de-DE` and vice versa) and English is always retained.
    /// Empty (the default) imports every language present in the source.
    /// Changing this re-triggers bootstrap imports of affected files.
    #[arg(long, env = "HTS_IMPORT_LANGUAGES", default_value = "")]
    pub import_languages: String,

    /// Mount the optional HTS administrative UI (crates/hts-ui) at `/ui`.
    ///
    /// On by default, matching HFS's always-on UI, so local dev gets the
    /// same experience out of the box. Operators who deploy behind an API
    /// gateway and don't want an HTML surface listening at all can opt out
    /// with `HTS_UI_ENABLED=false`; the HTML surface is an operator
    /// convenience, not part of the FHIR contract.
    #[arg(
        long,
        env = "HTS_UI_ENABLED",
        default_value = "true",
        value_parser = helios_env_switch::arg::default_on
    )]
    pub ui_enabled: bool,

    /// Enable terminology management: the `/admin` API (upload, import,
    /// delete, set current version, compact) and the console pages that use
    /// it. **Off by default.** Requires `HTS_ADMIN_PASSWORD` (or
    /// `HTS_ADMIN_PASSWORD_FILE`): without one every admin endpoint answers
    /// `503` rather than run unauthenticated.
    #[arg(
        long,
        env = "HTS_ADMIN_UI",
        default_value = "false",
        action = clap::ArgAction::Set,
        value_parser = helios_env_switch::arg::default_off
    )]
    pub admin_ui: bool,

    /// Working directory for uploads, job records and logs, downloaded
    /// packages and the audit log. Empty = `<database dir>/hts-admin`.
    #[arg(long, env = "HTS_ADMIN_DATA_DIR", default_value = "")]
    pub admin_data_dir: String,

    /// Server-side directory operators copy terminology files into; the
    /// console lists it and imports from it without an upload. Empty = off.
    #[arg(long, env = "HTS_IMPORT_DIR", default_value = "")]
    pub import_dir: String,

    /// FHIR package registry for terminology packages (`hl7.terminology.r4`…):
    /// packages.fhir.org, an internal mirror URL, or `off` for hospitals
    /// without outbound internet.
    #[arg(
        long,
        env = "HTS_PACKAGE_REGISTRY",
        default_value = "https://packages.fhir.org"
    )]
    pub package_registry: String,

    /// Upload chunk size in bytes (default 8 MiB). Each chunk is one request,
    /// so this must stay well below any proxy body limit and the 30 s request
    /// timeout at the slowest expected link speed.
    #[arg(long, env = "HTS_UPLOAD_CHUNK_SIZE", default_value = "8388608")]
    pub upload_chunk_size: u64,

    /// Largest accepted upload in bytes (default 16 GiB).
    #[arg(long, env = "HTS_MAX_UPLOAD_SIZE", default_value = "17179869184")]
    pub max_upload_size: u64,

    /// Free space required on top of every import's growth estimate (default
    /// 1 GiB) — covers WAL growth and temporary files during the import.
    #[arg(long, env = "HTS_DISK_HEADROOM", default_value = "1073741824")]
    pub disk_headroom: u64,

    /// Administrator sign-in for `/admin` and the console's management
    /// pages. Not a flag: `None` (the default) reads `HTS_ADMIN_USER`,
    /// `HTS_ADMIN_PASSWORD` / `HTS_ADMIN_PASSWORD_FILE` and the other
    /// `HTS_ADMIN_*` sign-in variables when the app is built (see
    /// `docs/hts-terminology-admin.md`); tests and embedders set it directly.
    #[arg(skip)]
    pub admin_auth: Option<helios_admin_auth::AdminSettings>,

    /// Require the administrator credential for state-changing terminology
    /// requests: CodeSystem/ValueSet/ConceptMap create, update and delete,
    /// `POST /import`, and batch/transaction Bundles with write entries.
    /// Reads and the non-persisting operations (`$lookup`, `$validate-code`,
    /// `$subsumes`, `$expand`, `$batch-validate-code`, `$translate`,
    /// `$closure`) stay public. Default: `true` when `HTS_ADMIN_PASSWORD`
    /// (or `_FILE`) is set, else `false` (open, with a startup warning).
    /// `true` without a password answers those writes with `503`.
    #[arg(
        long,
        env = "HTS_REQUIRE_AUTH_FOR_WRITES",
        action = clap::ArgAction::Set,
        value_parser = helios_env_switch::arg::required
    )]
    pub require_auth_for_writes: Option<bool>,
}

/// The on/off `HTS_*` variables the standalone `hts` binary reads, besides
/// `HTS_AUDIT_*` and `HTS_ADMIN_COOKIE_SECURE` (checked by their own crates).
pub const SWITCH_VARS: &[&str] = &[
    "HTS_ADMIN_UI",
    "HTS_AUTO_SUPPLEMENTS",
    "HTS_CONSOLE_REQUIRE_LOGIN",
    "HTS_ENABLE_CORS",
    "HTS_EXPLORE_WARMUP",
    "HTS_LOINC_PARTS_AND_ANSWERS",
    "HTS_LOINC_PROPERTIES",
    "HTS_REQUIRE_AUTH_FOR_WRITES",
    "HTS_UI_ENABLED",
];

/// One message for each on/off `HTS_*` variable whose value is not a
/// recognised spelling (`true`/`false`, `1`/`0`, `yes`/`no`, `on`/`off`, see
/// [`helios_env_switch`]), or that is not Unicode. The `hts` binary refuses
/// to start when the list is not empty, before it parses its arguments, so
/// each message names the variable (#3263).
pub fn switch_env_errors() -> Vec<String> {
    // Lossy: a value that is not Unicode becomes one that is not a switch.
    let mut errors =
        switch_errors_with(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()));
    errors.extend(helios_audit::AuditConfig::switch_value_errors("HTS"));
    errors
}

/// [`switch_env_errors`] over an injected environment, `HTS_AUDIT_*` aside.
fn switch_errors_with(get: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let mut errors = helios_env_switch::switch_errors(SWITCH_VARS.iter().copied(), &get);
    const COOKIE: &str = "HTS_ADMIN_COOKIE_SECURE";
    if let Some(value) = get(COOKIE)
        && !value.trim().is_empty()
        && helios_admin_auth::CookieSecure::parse(&value).is_none()
    {
        errors.push(format!(
            "{COOKIE}={value:?} is not a recognised value; use {}",
            helios_admin_auth::CookieSecure::ACCEPTED
        ));
    }
    errors
}

/// The storage backend to use for `database_url`.
///
/// A `postgres://` or `postgresql://` URL always means the PostgreSQL backend:
/// with the `sqlite` default such a URL would be opened as a file path, and
/// the resulting error would carry the URL — password included — into logs.
pub fn effective_storage_backend(storage_backend: &str, database_url: &str) -> String {
    let url = database_url.trim_start().to_ascii_lowercase();
    if url.starts_with("postgres://") || url.starts_with("postgresql://") {
        "postgres".to_string()
    } else {
        storage_backend.to_string()
    }
}

/// Prints `database_url` without credentials or connection options (#2149).
/// Destructures every field, so a new field fails to compile until it is
/// listed here.
impl fmt::Debug for HtsConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            port,
            host,
            allowed_hosts,
            log_level,
            database_url,
            storage_backend,
            enable_cors,
            cors_origins,
            max_body_size,
            max_search_page_bytes,
            max_expansion_size,
            max_expansion_size_ceiling,
            bootstrap_dir,
            bootstrap_batch_size,
            import_languages,
            ui_enabled,
            request_timeout,
            auto_supplements,
            cache_sync_interval_ms,
            admin_ui,
            admin_data_dir,
            import_dir,
            package_registry,
            upload_chunk_size,
            max_upload_size,
            disk_headroom,
            admin_auth,
            require_auth_for_writes,
        } = self;
        f.debug_struct("HtsConfig")
            .field("port", port)
            .field("host", host)
            .field("allowed_hosts", allowed_hosts)
            .field("log_level", log_level)
            .field(
                "database_url",
                &redact_database_url(database_url, storage_backend),
            )
            .field("storage_backend", storage_backend)
            .field("enable_cors", enable_cors)
            .field("cors_origins", cors_origins)
            .field("max_body_size", max_body_size)
            .field("max_search_page_bytes", max_search_page_bytes)
            .field("max_expansion_size", max_expansion_size)
            .field("max_expansion_size_ceiling", max_expansion_size_ceiling)
            .field("bootstrap_dir", bootstrap_dir)
            .field("bootstrap_batch_size", bootstrap_batch_size)
            .field("import_languages", import_languages)
            .field("ui_enabled", ui_enabled)
            .field("request_timeout", request_timeout)
            .field("auto_supplements", auto_supplements)
            .field("cache_sync_interval_ms", cache_sync_interval_ms)
            .field("admin_ui", admin_ui)
            .field("admin_data_dir", admin_data_dir)
            .field("import_dir", import_dir)
            .field("package_registry", package_registry)
            .field("upload_chunk_size", upload_chunk_size)
            .field("max_upload_size", max_upload_size)
            .field("disk_headroom", disk_headroom)
            // The administrator password lives in here: never print it.
            .field(
                "admin_auth",
                &admin_auth.as_ref().map(|_| "<configured, redacted>"),
            )
            .field("require_auth_for_writes", require_auth_for_writes)
            .finish()
    }
}

impl HtsConfig {
    /// Returns the socket address string for binding.
    pub fn socket_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}

/// Default for `HTS_MAX_SEARCH_PAGE_BYTES`: 10 MiB.
pub const DEFAULT_MAX_SEARCH_PAGE_BYTES: usize = 10 * 1024 * 1024;

impl Default for HtsConfig {
    fn default() -> Self {
        Self {
            port: 8090,
            host: "127.0.0.1".into(),
            allowed_hosts: String::new(),
            log_level: "info".into(),
            database_url: "./data/hts.db".into(),
            storage_backend: "sqlite".into(),
            enable_cors: true,
            cors_origins: "*".into(),
            max_body_size: 10 * 1024 * 1024, // 10MB
            request_timeout: 30,
            max_search_page_bytes: DEFAULT_MAX_SEARCH_PAGE_BYTES,
            max_expansion_size: 10_000,
            auto_supplements: true,
            max_expansion_size_ceiling: 100_000,
            bootstrap_dir: String::new(),
            cache_sync_interval_ms: 1000,
            bootstrap_batch_size: 5000,
            import_languages: String::new(),
            ui_enabled: true,
            admin_ui: false,
            admin_data_dir: String::new(),
            import_dir: String::new(),
            package_registry: "https://packages.fhir.org".into(),
            upload_chunk_size: 8 * 1024 * 1024,
            max_upload_size: 16 * 1024 * 1024 * 1024,
            disk_headroom: 1024 * 1024 * 1024,
            admin_auth: None,
            require_auth_for_writes: None,
        }
    }
}

// ── Import format ─────────────────────────────────────────────────────────────

/// Terminology distribution format for `hts import`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ImportFormat {
    /// HL7 FHIR NPM package (.tgz) from terminology.hl7.org
    #[value(name = "hl7-npm")]
    Hl7Npm,
    /// SNOMED CT RF2 snapshot distribution (.zip)
    #[value(name = "snomed-rf2")]
    SnomedRf2,
    /// LOINC CSV distribution (.zip) from loinc.org
    #[value(name = "loinc")]
    Loinc,
    /// The properties of a LOINC distribution (.zip), added to an existing
    /// LOINC import without re-importing its concepts. Never auto-detected.
    #[value(name = "loinc-properties")]
    LoincProperties,
    /// ICD-10-CM tabular XML from CMS
    #[value(name = "icd10-cm")]
    Icd10Cm,
    /// ICD-10-PCS order file (`icd10pcs_codes_YYYY.txt`) or CMS tables ZIP
    #[value(name = "icd10-pcs")]
    Icd10Pcs,
    /// ICD-9-CM pipe-delimited text from CMS (retired 2015, public domain)
    #[value(name = "icd9-cm")]
    Icd9Cm,
    /// RxNorm RRF files from NLM
    #[value(name = "rxnorm")]
    Rxnorm,
    /// UCUM ucum-essence.xml from unitsofmeasure.org (or bundled in HL7 THO)
    #[value(name = "ucum")]
    Ucum,
    /// NCI Thesaurus flat-text (Thesaurus.txt) from NCI EVS
    #[value(name = "nci-thesaurus")]
    NciThesaurus,
    /// MeSH XML (mesh.xml / desc*.xml) from NLM
    #[value(name = "mesh")]
    Mesh,
    /// DICOM Part 16 code table CSV/TSV from NEMA
    #[value(name = "dicom")]
    Dicom,
    /// HL7 v2 tables XML (redistributed with attribution; also bundled in THO)
    #[value(name = "hl7-v2-tables")]
    Hl7V2Tables,
    /// NUCC Provider Taxonomy CSV from nucc.org
    #[value(name = "nucc")]
    Nucc,
    /// FDA National Drug Code Directory (`product.txt`, `ndctext.zip`, or a
    /// tx.fhir.org NDC database `ndc-YYYYMMDD.db`) — public domain
    #[value(name = "ndc")]
    Ndc,
    /// Plain FHIR Bundle JSON file (.json) containing CodeSystem/ValueSet/ConceptMap resources
    #[value(name = "fhir-bundle")]
    FhirBundle,
}

impl fmt::Display for ImportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportFormat::Hl7Npm => write!(f, "hl7-npm"),
            ImportFormat::SnomedRf2 => write!(f, "snomed-rf2"),
            ImportFormat::Loinc => write!(f, "loinc"),
            ImportFormat::LoincProperties => write!(f, "loinc-properties"),
            ImportFormat::Icd10Cm => write!(f, "icd10-cm"),
            ImportFormat::Icd10Pcs => write!(f, "icd10-pcs"),
            ImportFormat::Icd9Cm => write!(f, "icd9-cm"),
            ImportFormat::Rxnorm => write!(f, "rxnorm"),
            ImportFormat::Ucum => write!(f, "ucum"),
            ImportFormat::NciThesaurus => write!(f, "nci-thesaurus"),
            ImportFormat::Mesh => write!(f, "mesh"),
            ImportFormat::Dicom => write!(f, "dicom"),
            ImportFormat::Hl7V2Tables => write!(f, "hl7-v2-tables"),
            ImportFormat::Nucc => write!(f, "nucc"),
            ImportFormat::Ndc => write!(f, "ndc"),
            ImportFormat::FhirBundle => write!(f, "fhir-bundle"),
        }
    }
}

/// Auto-detect the import format from the file at `path`.
///
/// Detection rules (in order):
/// - `.tgz` / `.tar.gz` → [`ImportFormat::Hl7Npm`]
/// - `.xml` containing "tabular" in the filename → [`ImportFormat::Icd10Cm`]
/// - `.txt` containing "icd10pcs" in the filename → [`ImportFormat::Icd10Pcs`]
/// - `.rrf` (case-insensitive) → [`ImportFormat::Rxnorm`]
/// - directory holding `RXNCONSO.RRF` → [`ImportFormat::Rxnorm`] (other
///   directories: `None`; the admin API inspects their contents, see
///   `admin::formats::detect`)
/// - `.zip` → peeks into the archive to distinguish formats
/// - `.json` → peeks to check for `"resourceType":"Bundle"` → [`ImportFormat::FhirBundle`]
/// - anything else → `None` (user must pass `--format`)
pub fn detect_format(path: &Path) -> Option<ImportFormat> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_lowercase();

    if name.ends_with(".tgz") || name.ends_with(".tar.gz") {
        return Some(ImportFormat::Hl7Npm);
    }
    // Only detect ICD-10-CM for XML files that look like the CMS tabular file
    // (e.g. icd10cm_tabular_2025.xml). Generic .xml files require --format.
    if name.ends_with(".xml") && name.contains("tabular") {
        return Some(ImportFormat::Icd10Cm);
    }
    // UCUM essence XML (e.g. ucum-essence.xml, ucum_2.1.xml).
    if name.ends_with(".xml") && (name.contains("ucum") || name.contains("essence")) {
        return Some(ImportFormat::Ucum);
    }
    // MeSH XML (e.g. mesh2025.xml, desc2025.xml).
    if name.ends_with(".xml") && (name.contains("mesh") || name.starts_with("desc")) {
        return Some(ImportFormat::Mesh);
    }
    // ICD-10-PCS order file (e.g. icd10pcs_codes_2025.txt).
    if name.ends_with(".txt") && name.contains("icd10pcs") {
        return Some(ImportFormat::Icd10Pcs);
    }
    // NCI Thesaurus flat text.
    if name.ends_with(".txt") && name.contains("thesaurus") {
        return Some(ImportFormat::NciThesaurus);
    }
    // NUCC taxonomy CSV.
    if name.ends_with(".csv") && (name.contains("nucc") || name.contains("taxonomy")) {
        return Some(ImportFormat::Nucc);
    }
    // NDC flat text file distributed directly (e.g. product.txt or ndctext.txt).
    if name == "product.txt" || name.contains("ndctext") {
        return Some(ImportFormat::Ndc);
    }
    // An NDC database as tx.fhir.org builds it (e.g. ndc-20261117.db).
    if name.starts_with("ndc") && name.ends_with(".db") {
        return Some(ImportFormat::Ndc);
    }
    if name.ends_with(".rrf") {
        return Some(ImportFormat::Rxnorm);
    }
    if path.is_dir() {
        // Only an RxNorm RRF folder is importable as a directory. Anything else
        // (a LOINC release folder holding `Loinc_2.80.zip`, a SNOMED tree …)
        // used to be reported as RxNorm here.
        return std::fs::read_dir(path)
            .ok()?
            .flatten()
            .any(|e| e.file_name().eq_ignore_ascii_case("RXNCONSO.RRF"))
            .then_some(ImportFormat::Rxnorm);
    }
    if name.ends_with(".zip") {
        return detect_zip_format(path);
    }
    if name.ends_with(".json") {
        return detect_json_format(path);
    }
    None
}

/// Peek into a ZIP to identify the terminology distribution format.
///
/// Checks entry names in order:
/// - Contains `concept_full` / `description_full`, or a `sct2_*.txt` /
///   `der2_*.txt` table (RF2, incl. Snapshot-only archives) → SNOMED RF2
/// - Ends with `loinctable.csv` → LOINC
/// - Ends with `rxnconso.rrf` → RxNorm
/// - Ends with `.xml` and contains `tabular` → ICD-10-CM
/// - Ends with `.txt` and contains `icd10pcs` → ICD-10-PCS
/// - Otherwise → `None` (user must pass `--format`)
fn detect_zip_format(path: &Path) -> Option<ImportFormat> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;

    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else {
            continue; // skip unreadable entries (zip64, encoding issues, etc.)
        };
        let entry_name = entry.name().map(|n| n.to_lowercase()).unwrap_or_default();
        // RF2 tables: `sct2_Concept_Full_…`, but also Snapshot-only archives
        // (`sct2_Concept_Snapshot_…`, `der2_…Refset…`).
        let fname = entry_name.rsplit('/').next().unwrap_or(&entry_name);
        if entry_name.contains("concept_full")
            || entry_name.contains("description_full")
            || ((fname.starts_with("sct2_") || fname.starts_with("der2_"))
                && fname.ends_with(".txt"))
        {
            return Some(ImportFormat::SnomedRf2);
        }
        // Match the LOINC main table however it is named inside the ZIP.
        // Official LOINC ZIPs use various layouts:
        //   - Flat:  LoincTable.csv  (older releases)
        //   - Flat:  Loinc.csv       (some releases)
        //   - Nested: Loinc_2.77/LoincTable.csv
        //   - Nested: Loinc_2.77/Loinc.csv
        // The importer's find_loinc_paths() accepts any file whose filename
        // starts with "loinc" and does not contain "panel" (to exclude panel
        // supplements). Mirror that logic here so detection and parsing agree.
        {
            let fname = entry_name.rsplit('/').next().unwrap_or(&entry_name);
            if fname.ends_with(".csv") && fname.starts_with("loinc") && !fname.contains("panel") {
                return Some(ImportFormat::Loinc);
            }
        }
        if entry_name.ends_with("rxnconso.rrf") {
            return Some(ImportFormat::Rxnorm);
        }
        if entry_name.ends_with(".xml") && entry_name.contains("tabular") {
            return Some(ImportFormat::Icd10Cm);
        }
        // CMS ICD-10-PCS tables ZIP (icd10pcs_codes_2025.txt + optional tables XML).
        if entry_name.ends_with(".txt") && entry_name.contains("icd10pcs") {
            return Some(ImportFormat::Icd10Pcs);
        }
        if entry_name.contains("_desc_long_dx") || entry_name.contains("_desc_short_dx") {
            return Some(ImportFormat::Icd9Cm);
        }
        if entry_name.ends_with(".xml")
            && (entry_name.contains("ucum") || entry_name.contains("essence"))
        {
            return Some(ImportFormat::Ucum);
        }
        if entry_name.ends_with(".txt") && entry_name.contains("thesaurus") {
            return Some(ImportFormat::NciThesaurus);
        }
        if entry_name.ends_with(".xml") && {
            let fname = entry_name.split('/').next_back().unwrap_or(&entry_name);
            entry_name.contains("mesh") || fname.starts_with("desc")
        } {
            return Some(ImportFormat::Mesh);
        }
        if (entry_name.ends_with(".csv")
            || entry_name.ends_with(".tsv")
            || entry_name.ends_with(".txt"))
            && (entry_name.contains("dicom") || entry_name.contains("dcm"))
        {
            return Some(ImportFormat::Dicom);
        }
        if entry_name.ends_with(".csv")
            && (entry_name.contains("nucc") || entry_name.contains("taxonomy"))
        {
            return Some(ImportFormat::Nucc);
        }
        // NDC: ZIP containing product.txt (e.g. ndctext.zip from FDA).
        if entry_name == "product.txt" || entry_name.ends_with("/product.txt") {
            return Some(ImportFormat::Ndc);
        }
    }
    None
}

/// Peek into a JSON file to detect whether it is a FHIR Bundle.
///
/// Reads the first 256 bytes and looks for `"resourceType"` + `"Bundle"`.
/// Returns `None` when the file is not a FHIR Bundle or cannot be read.
fn detect_json_format(path: &Path) -> Option<ImportFormat> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 256];
    let n = f.read(&mut buf).unwrap_or(0);
    let preview = std::str::from_utf8(&buf[..n]).unwrap_or("");
    if preview.contains("\"resourceType\"") && preview.contains("\"Bundle\"") {
        return Some(ImportFormat::FhirBundle);
    }
    None
}

// ── Import args ───────────────────────────────────────────────────────────────

/// Arguments for `hts import`.
// `Debug` is hand-written below: it redacts `database_url` (#2149).
#[derive(Parser)]
pub struct ImportArgs {
    /// Path to the terminology package file or directory
    pub path: std::path::PathBuf,

    /// Terminology distribution format. Auto-detected from the file when omitted.
    /// Required for .zip files (cannot distinguish SNOMED from LOINC by extension alone).
    #[arg(long, value_enum)]
    pub format: Option<ImportFormat>,

    /// Database URL (SQLite file path or PostgreSQL connection string)
    #[arg(
        long,
        env = "HTS_DATABASE_URL",
        default_value = "./data/hts.db",
        hide_env_values = true
    )]
    pub database_url: String,

    /// Storage backend to import into (`sqlite` or `postgres`)
    #[arg(long, env = "HTS_STORAGE_BACKEND", default_value = "sqlite")]
    pub storage_backend: String,

    /// Log level (error, warn, info, debug, trace)
    #[arg(long, env = "HTS_LOG_LEVEL", default_value = "info")]
    pub log_level: String,

    /// Number of resources per import batch (controls peak memory usage)
    #[arg(long, default_value = "500")]
    pub batch_size: usize,

    /// Comma-separated BCP-47 language tags to import from multilingual
    /// distributions (SNOMED CT RF2 descriptions, LOINC linguistic
    /// variants), e.g. `de,fr-FR`. Matching is BCP-47-aware (`de` admits
    /// `de-DE` and vice versa) and English is always retained. Empty (the
    /// default) imports every language present in the source.
    #[arg(long, env = "HTS_IMPORT_LANGUAGES", default_value = "")]
    pub languages: String,

    /// Parse and count resources without writing anything to the database
    #[arg(long)]
    pub dry_run: bool,

    /// Emit per-batch progress details to stderr during import
    #[arg(long)]
    pub verbose: bool,
}

/// Prints `database_url` without credentials or connection options (#2149).
/// Destructures every field, so a new field fails to compile until it is
/// listed here.
impl fmt::Debug for ImportArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            path,
            format,
            database_url,
            storage_backend,
            log_level,
            batch_size,
            languages,
            dry_run,
            verbose,
        } = self;
        f.debug_struct("ImportArgs")
            .field("path", path)
            .field("format", format)
            .field(
                "database_url",
                &redact_database_url(database_url, storage_backend),
            )
            .field("storage_backend", storage_backend)
            .field("log_level", log_level)
            .field("batch_size", batch_size)
            .field("languages", languages)
            .field("dry_run", dry_run)
            .field("verbose", verbose)
            .finish()
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::effective_storage_backend;

    #[test]
    fn postgres_urls_select_the_postgres_backend() {
        assert_eq!(
            effective_storage_backend("sqlite", "postgresql://u:p@h/db"),
            "postgres"
        );
        assert_eq!(
            effective_storage_backend("sqlite", "POSTGRES://u:p@h/db"),
            "postgres"
        );
        assert_eq!(
            effective_storage_backend("sqlite", "./data/hts.db"),
            "sqlite"
        );
        assert_eq!(
            effective_storage_backend("postgres", "./data/hts.db"),
            "postgres"
        );
    }

    use super::*;

    #[test]
    fn switch_variables_take_the_shared_spellings_and_garbage_is_named() {
        let get = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert!(
            switch_errors_with(get(&[
                ("HTS_ADMIN_UI", " Yes "),
                ("HTS_ENABLE_CORS", "off"),
                ("HTS_REQUIRE_AUTH_FOR_WRITES", "1"),
                ("HTS_ADMIN_COOKIE_SECURE", "auto"),
                ("HTS_UI_ENABLED", ""),
            ]))
            .is_empty()
        );
        let errors = switch_errors_with(get(&[
            ("HTS_ADMIN_UI", "enabled"),
            ("HTS_REQUIRE_AUTH_FOR_WRITES", "please"),
            ("HTS_ADMIN_COOKIE_SECURE", "sometimes"),
        ]));
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(
            errors[0].starts_with("HTS_ADMIN_UI=\"enabled\""),
            "{errors:?}"
        );
        assert!(
            errors[1].starts_with("HTS_REQUIRE_AUTH_FOR_WRITES="),
            "{errors:?}"
        );
        assert!(
            errors[2].starts_with("HTS_ADMIN_COOKIE_SECURE="),
            "{errors:?}"
        );
    }

    /// The clap switches read the shared spellings (clap's own bool parser
    /// took only `true`/`false`), keep their default on a blank value and
    /// still refuse anything else.
    #[test]
    fn clap_switches_take_the_shared_spellings() {
        let parse = |args: &[&str]| {
            let mut all = vec!["hts"];
            all.extend_from_slice(args);
            HtsConfig::try_parse_from(all)
        };
        let config = parse(&["--admin-ui", "Yes", "--auto-supplements", "off"]).unwrap();
        assert!(config.admin_ui);
        assert!(!config.auto_supplements);
        let config = parse(&["--require-auth-for-writes", " 1 "]).unwrap();
        assert_eq!(config.require_auth_for_writes, Some(true));
        let config = parse(&["--admin-ui", ""]).unwrap();
        assert!(!config.admin_ui);
        assert!(parse(&["--admin-ui", "enabled"]).is_err());
        assert!(parse(&["--require-auth-for-writes", ""]).is_err());
        assert!(parse(&["--enable-cors"]).unwrap().enable_cors);
    }

    #[test]
    fn detect_tgz_extension() {
        assert_eq!(
            detect_format(Path::new("hl7.terminology.r4-6.0.0.tgz")),
            Some(ImportFormat::Hl7Npm)
        );
    }

    #[test]
    fn detect_tar_gz_extension() {
        assert_eq!(
            detect_format(Path::new("package.tar.gz")),
            Some(ImportFormat::Hl7Npm)
        );
    }

    #[test]
    fn detect_xml_tabular_returns_icd10() {
        assert_eq!(
            detect_format(Path::new("icd10cm_tabular_2025.xml")),
            Some(ImportFormat::Icd10Cm)
        );
    }

    #[test]
    fn detect_txt_icd10pcs_returns_icd10_pcs() {
        assert_eq!(
            detect_format(Path::new("icd10pcs_codes_2025.txt")),
            Some(ImportFormat::Icd10Pcs)
        );
        assert_eq!(
            detect_format(Path::new("/x/ICD10PCS_Codes_2026.TXT")),
            Some(ImportFormat::Icd10Pcs)
        );
        // A generic .txt still needs --format.
        assert_eq!(detect_format(Path::new("codes.txt")), None);
    }

    #[test]
    fn detect_zip_icd10pcs_order_file() {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.as_file_mut());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("icd10pcsCodesFile.pdf", opts).unwrap();
            zip.write_all(b"%PDF").unwrap();
            zip.start_file("icd10pcs_codes_2025.txt", opts).unwrap();
            zip.write_all(b"0DTJ0ZZ Resection of Appendix, Open Approach\r\n")
                .unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Icd10Pcs));
    }

    #[test]
    fn detect_xml_generic_returns_none() {
        // A non-tabular XML (FHIR resource, CDA, etc.) must not auto-detect as ICD-10-CM
        assert_eq!(detect_format(Path::new("patient.xml")), None);
        assert_eq!(detect_format(Path::new("bundle.xml")), None);
    }

    #[test]
    fn detect_rrf_extension() {
        assert_eq!(
            detect_format(Path::new("RXNCONSO.RRF")),
            Some(ImportFormat::Rxnorm)
        );
    }

    #[test]
    fn detect_rrf_lowercase() {
        assert_eq!(
            detect_format(Path::new("rxnconso.rrf")),
            Some(ImportFormat::Rxnorm)
        );
    }

    #[test]
    fn detect_unknown_returns_none() {
        assert_eq!(detect_format(Path::new("terms.csv")), None);
        assert_eq!(detect_format(Path::new("data.json")), None);
        assert_eq!(detect_format(Path::new("archive.7z")), None);
    }

    #[test]
    fn detect_directory_is_rxnorm_only_with_rrf_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(detect_format(dir.path()), None);
        std::fs::write(dir.path().join("Loinc_2.80.zip"), b"x").unwrap();
        assert_eq!(detect_format(dir.path()), None);
        std::fs::write(dir.path().join("RXNCONSO.RRF"), b"").unwrap();
        assert_eq!(detect_format(dir.path()), Some(ImportFormat::Rxnorm));
    }

    #[test]
    fn detect_zip_snomed() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file(
                "SnomedCT/Snapshot/Terminology/Concept_Full_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::SnomedRf2));
    }

    #[test]
    fn detect_zip_snomed_snapshot_only() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file(
                "SnomedCT_ManagedServiceTW/Snapshot/Terminology/sct2_Concept_Snapshot_TW_20250901.txt",
                opts,
            )
            .unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::SnomedRf2));
    }

    #[test]
    fn detect_zip_loinc() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("LoincTable.csv", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Loinc));
    }

    #[test]
    fn detect_zip_loinc_plain_name() {
        // Some LOINC releases ship as Loinc.csv (without "Table").
        // detect_zip_format must still detect these as LOINC.
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("Loinc_2.80/Loinc.csv", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Loinc));
    }

    #[test]
    fn detect_zip_loinc_nested_table() {
        // LOINC ≥ 2.77 ships as Loinc_<ver>/LoincTable.csv (nested layout).
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("Loinc_2.77/LoincTable.csv", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Loinc));
    }

    #[test]
    fn detect_zip_unknown_returns_none() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("readme.txt", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), None);
    }

    #[test]
    fn detect_zip_rxnorm() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("rrf/RXNCONSO.RRF", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Rxnorm));
    }

    #[test]
    fn detect_zip_icd10_tabular_xml() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("icd10cm_tabular_2025.xml", opts).unwrap();
            zip.write_all(b"<ICD10CM.tabular/>").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Icd10Cm));
    }

    #[test]
    fn import_format_display() {
        assert_eq!(ImportFormat::Hl7Npm.to_string(), "hl7-npm");
        assert_eq!(ImportFormat::SnomedRf2.to_string(), "snomed-rf2");
        assert_eq!(ImportFormat::Loinc.to_string(), "loinc");
        assert_eq!(ImportFormat::Icd10Cm.to_string(), "icd10-cm");
        assert_eq!(ImportFormat::Icd10Pcs.to_string(), "icd10-pcs");
        assert_eq!(ImportFormat::Icd9Cm.to_string(), "icd9-cm");
        assert_eq!(ImportFormat::Rxnorm.to_string(), "rxnorm");
        assert_eq!(ImportFormat::Ucum.to_string(), "ucum");
        assert_eq!(ImportFormat::NciThesaurus.to_string(), "nci-thesaurus");
        assert_eq!(ImportFormat::Mesh.to_string(), "mesh");
        assert_eq!(ImportFormat::Dicom.to_string(), "dicom");
        assert_eq!(ImportFormat::Hl7V2Tables.to_string(), "hl7-v2-tables");
        assert_eq!(ImportFormat::Nucc.to_string(), "nucc");
    }

    // ── New format auto-detection (direct file) ───────────────────────────────

    #[test]
    fn detect_ucum_xml() {
        assert_eq!(
            detect_format(Path::new("ucum-essence.xml")),
            Some(ImportFormat::Ucum)
        );
        assert_eq!(
            detect_format(Path::new("ucum_2.2.xml")),
            Some(ImportFormat::Ucum)
        );
    }

    #[test]
    fn detect_mesh_xml() {
        assert_eq!(
            detect_format(Path::new("desc2026.xml")),
            Some(ImportFormat::Mesh)
        );
        assert_eq!(
            detect_format(Path::new("mesh2025.xml")),
            Some(ImportFormat::Mesh)
        );
    }

    #[test]
    fn detect_nci_thesaurus_txt() {
        assert_eq!(
            detect_format(Path::new("Thesaurus.txt")),
            Some(ImportFormat::NciThesaurus)
        );
        assert_eq!(
            detect_format(Path::new("nci_thesaurus_2024.txt")),
            Some(ImportFormat::NciThesaurus)
        );
    }

    #[test]
    fn detect_nucc_csv() {
        assert_eq!(
            detect_format(Path::new("nucc_taxonomy_250.csv")),
            Some(ImportFormat::Nucc)
        );
        assert_eq!(
            detect_format(Path::new("provider_taxonomy.csv")),
            Some(ImportFormat::Nucc)
        );
    }

    // ── New format ZIP detection ──────────────────────────────────────────────

    #[test]
    fn detect_zip_ucum() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("ucum-essence.xml", opts).unwrap();
            zip.write_all(b"<root/>").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Ucum));
    }

    #[test]
    fn detect_zip_nci_thesaurus() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("Thesaurus.txt", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::NciThesaurus));
    }

    #[test]
    fn detect_zip_mesh_via_desc_prefix() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            // File is nested inside a subdirectory — tests the starts_with fix
            zip.start_file("mesh2026/desc2026.xml", opts).unwrap();
            zip.write_all(b"<MeshHeadingList/>").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Mesh));
    }

    #[test]
    fn detect_zip_dicom() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("dicom_codes.csv", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Dicom));
    }

    #[test]
    fn detect_zip_nucc() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("nucc_taxonomy_250.csv", opts).unwrap();
            zip.write_all(b"dummy").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Nucc));
    }

    #[test]
    fn detect_zip_icd9_desc_long_dx() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("CMS32_DESC_LONG_DX.txt", opts).unwrap();
            zip.write_all(b"001|Cholera\n").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Icd9Cm));
    }

    #[test]
    fn detect_zip_icd9_desc_short_dx() {
        use std::io::Write;
        let tmp = tempfile::NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            zip.start_file("CMS32_DESC_SHORT_DX.txt", opts).unwrap();
            zip.write_all(b"001|Cholera\n").unwrap();
            zip.finish().unwrap();
        }
        assert_eq!(detect_format(tmp.path()), Some(ImportFormat::Icd9Cm));
    }

    // ── Secrets stay out of `--help` and `Debug` (#2149) ─────────────

    #[test]
    fn help_hides_the_database_url_value() {
        use clap::CommandFactory;
        let cli = Cli::command();
        for subcommand in ["run", "import"] {
            let arg = cli
                .find_subcommand(subcommand)
                .unwrap_or_else(|| panic!("no `{subcommand}` subcommand"))
                .get_arguments()
                .find(|arg| arg.get_env().is_some_and(|env| env == "HTS_DATABASE_URL"))
                .unwrap_or_else(|| panic!("`{subcommand}` does not read HTS_DATABASE_URL"));
            assert!(
                arg.is_hide_env_values_set(),
                "`hts {subcommand} --help` would print HTS_DATABASE_URL"
            );
        }
    }

    const PG_URL: &str = "postgres://hts:DB-SECRET@db.internal:5432/hts?sslpassword=OPT-SECRET";

    #[test]
    fn debug_redacts_the_database_url() {
        let config = HtsConfig {
            database_url: PG_URL.to_string(),
            storage_backend: "postgres".to_string(),
            ..Default::default()
        };
        let args = ImportArgs {
            path: "snomed.zip".into(),
            format: None,
            database_url: PG_URL.to_string(),
            storage_backend: "postgres".to_string(),
            log_level: "info".to_string(),
            batch_size: 500,
            languages: String::new(),
            dry_run: false,
            verbose: false,
        };
        for debug in [
            format!("{config:?}"),
            format!("{config:#?}"),
            format!("{args:?}"),
            format!("{:?}", Command::Run(config.clone())),
        ] {
            assert!(!debug.contains("SECRET"), "secret in Debug output: {debug}");
            assert!(debug.contains("database_url"), "{debug}");
        }
    }

    #[test]
    fn debug_shows_a_sqlite_database_path() {
        let config = HtsConfig::default();
        assert!(format!("{config:?}").contains("./data/hts.db"));
    }
}
