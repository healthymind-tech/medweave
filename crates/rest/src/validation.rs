//! Resource validation service: the REST layer's bridge to
//! `helios-fhir-validator`.
//!
//! Owns the per-version core validators (embedded schema packs), the
//! FHIRPath constraint evaluator, the optional terminology provider,
//! per-tenant profile registries fed from stored StructureDefinitions, and
//! the mapping from validator issues onto FHIR `OperationOutcome` issues.
//!
//! The `$validate` operation uses [`ValidationService::validate_resource`]
//! unconditionally; a client-supplied body on the write path
//! (create/update/batch/transaction) goes through
//! [`ValidationService::prepare_write`], which removes empty elements (#2554)
//! and runs [`ValidationService::check_write`], gated by
//! `HFS_VALIDATION_MODE` (`off` | `log` | `enforce`).

use crate::config::ValidationConfig;
use crate::error::RestError;
use crate::responses::operation_outcome::{
    Issue, IssueSeverity, IssueType, OperationOutcomeBuilder,
};
use crate::validation_log::{IssueBatch, IssueSource, ValidationLog};
use async_trait::async_trait;
use dashmap::DashMap;
use helios_fhir::FhirVersion;
use helios_fhir_validator::fhirpath_effects::FhirPathConstraintEvaluator;
use helios_fhir_validator::{
    CodedValue, CompositeResolver, CompositeTerminologyProvider, EffectHandlers, ErrorKind,
    SchemaRegistry, SchemaResolver, Severity, TerminologyError, TerminologyFailMode,
    TerminologyProvider, TxCheck, TxVerdict, UnknownExtensionPolicy, UnknownProfilePolicy,
    ValidationError, ValidationOptions, Validator, dotted_to_fhirpath,
};
use helios_observability::redact::redact_url;
use helios_persistence::core::bulk_submit_input::redact_urls_in;
use helios_persistence::core::drop_empty_elements;
use helios_persistence::core::{ExportDataProvider, ExportRequest, ResourceStorage};
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// A resource with more JSON values than this is validated off the async
/// workers (see [`ValidationService::validate_resource`]). Below it a
/// validation is a few milliseconds at most and moving it costs more than
/// it gives back.
const OFF_WORKER_VALUES: usize = 2_000;

/// Whether validating `resource` should leave the async worker it is on:
/// it is large, and the runtime has other workers to hand this one's tasks
/// to (`block_in_place` panics on a current-thread runtime).
fn runs_off_the_async_workers(resource: &Value) -> bool {
    /// Counts the values of `value` down from `budget`; `false` once more
    /// than `budget` were seen, without visiting the rest.
    fn within(value: &Value, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        match value {
            Value::Array(items) => items.iter().all(|item| within(item, budget)),
            Value::Object(map) => map.values().all(|item| within(item, budget)),
            _ => true,
        }
    }

    let multi_threaded = tokio::runtime::Handle::try_current().is_ok_and(|runtime| {
        runtime.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread
    });
    let mut budget = OFF_WORKER_VALUES;
    multi_threaded && !within(resource, &mut budget)
}

/// The FHIRPath constraint evaluator with `HFS_VALIDATION_CONSTRAINT_BUDGET_MS`
/// applied (`0` = no limit).
fn constraint_evaluator(budget_ms: u64) -> FhirPathConstraintEvaluator {
    FhirPathConstraintEvaluator::new()
        .with_time_budget((budget_ms > 0).then(|| Duration::from_millis(budget_ms)))
}

/// Per-tenant, per-version profile registries fed from stored
/// StructureDefinitions.
type TenantProfileMap = DashMap<(String, FhirVersion), Arc<RwLock<SchemaRegistry>>>;

/// A tenant's SearchParameter registry (see
/// [`ValidationService::use_search_parameters`]).
pub type SearchParameterLookup = dyn Fn(&str) -> Arc<parking_lot::RwLock<helios_persistence::search::SearchParameterRegistry>>
    + Send
    + Sync;

/// The tenant whose registry answers when a request names none.
pub(crate) const DEFAULT_LOOKUP_TENANT: &str = "default";

/// [`helios_fhir_validator::SearchParameterSource`] over one tenant's
/// registry. A core parameter is reported as `url|<FHIR version>`, as the
/// HL7 validator names it.
struct TenantSearchParameters {
    registry: Arc<parking_lot::RwLock<helios_persistence::search::SearchParameterRegistry>>,
    version: FhirVersion,
}

impl helios_fhir_validator::SearchParameterSource for TenantSearchParameters {
    fn search_parameter(&self, canonical: &str) -> Option<(String, String)> {
        let (url, pinned) = split_canonical(canonical);
        let definition = self.registry.read().get_by_url(url)?;
        let reported = match pinned {
            Some(v) => format!("{url}|{v}"),
            None if url.starts_with("http://hl7.org/fhir/SearchParameter/") => {
                format!("{url}|{}", self.version.full_version())
            }
            None => url.to_string(),
        };
        Some((definition.param_type.to_string(), reported))
    }
}

/// Per-tenant, per-version `ImplementationGuide.global` declarations of the
/// stored ImplementationGuides, keyed by the IG's logical id:
/// `(resource type, profile canonical)` pairs.
type GlobalProfileMap =
    DashMap<(String, FhirVersion), std::collections::BTreeMap<String, Vec<(String, String)>>>;

/// The `global` entries of an ImplementationGuide resource, as
/// `(resource type, profile canonical)`. Entries missing either part are
/// skipped.
pub fn implementation_guide_globals(ig: &Value) -> Vec<(String, String)> {
    ig.get("global")
        .and_then(Value::as_array)
        .map(|globals| {
            globals
                .iter()
                .filter_map(|g| {
                    let ty = g.get("type").and_then(Value::as_str)?.trim();
                    let profile = g.get("profile").and_then(Value::as_str)?.trim();
                    (!ty.is_empty() && !profile.is_empty())
                        .then(|| (ty.to_string(), profile.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Outcome of a startup profile rehydration pass
/// ([`ValidationService::rehydrate_stored_profiles`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileRehydrationReport {
    /// Tenants scanned.
    pub tenants: usize,
    /// StructureDefinitions folded into a registry.
    pub registered: usize,
    /// Stored ImplementationGuides that declare `global` profiles.
    pub implementation_guides: usize,
    /// StructureDefinitions read but not registered (conversion failure, or
    /// a core canonical with `HFS_VALIDATION_SHADOW_CORE=false`).
    pub skipped: usize,
    /// Storage failures; a non-zero count means some tenant's profiles may be
    /// missing until they are re-written.
    pub storage_errors: usize,
    /// Entries taken from the compiled-profile cache before the database
    /// was read (validation stopped waiting once these were registered).
    pub cached: usize,
    /// StructureDefinitions read from storage and converted in this pass
    /// (new, changed, or everything on a cold start).
    pub converted: usize,
    /// Cached entries whose row had disappeared from storage; dropped.
    pub removed: usize,
    /// Time until the registries were complete enough for validation to
    /// stop waiting (the cache load on a warm start, the whole pass on a
    /// cold one).
    pub ready_after: Duration,
    /// Wall-clock duration of the pass.
    pub elapsed: Duration,
}

/// Pages a cursor can advance before a tenant scan is abandoned (a backend
/// whose cursor never advances must not spin forever).
const MAX_REHYDRATION_PAGES: usize = 10_000;

/// The service's mode for an endpoint's `validation.mode`.
fn mode_of(mode: helios_endpoints::ValidationMode) -> ValidationMode {
    match mode {
        helios_endpoints::ValidationMode::Off => ValidationMode::Off,
        helios_endpoints::ValidationMode::Log => ValidationMode::Log,
        helios_endpoints::ValidationMode::Enforce => ValidationMode::Enforce,
    }
}

/// Write-path behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValidationMode {
    /// Skip write-path validation entirely.
    #[default]
    Off,
    /// Validate, log issues, and proceed.
    Log,
    /// Reject invalid resources with `422 Unprocessable Entity`.
    Enforce,
}

/// The validation service. Cheap to construct (core registries load lazily,
/// once per process); hold one in `AppState` for the AST cache to pay off.
pub struct ValidationService {
    mode: ValidationMode,
    constraint_evaluator: Option<FhirPathConstraintEvaluator>,
    terminology: Option<Arc<dyn TerminologyProvider>>,
    /// Constraint ids never evaluated (default: `dom-6`, the narrative
    /// warning that fires on almost every machine-generated resource).
    suppress_constraints: Vec<String>,
    /// How terminology-service failures on required bindings are reported.
    terminology_fail: TerminologyFailMode,
    /// Severity of a wrong `Coding.display` (`HFS_VALIDATION_DISPLAY_ISSUES`).
    display_issues: Severity,
    /// Check `extensible` bindings (`HFS_VALIDATION_EXTENSIBLE_BINDINGS`).
    check_extensible: bool,
    /// HL7 best-practice warnings (`HFS_VALIDATION_BEST_PRACTICE`).
    best_practice: bool,
    /// Unresolvable extension urls (`HFS_VALIDATION_UNKNOWN_EXTENSIONS`).
    unknown_extensions: UnknownExtensionPolicy,
    /// Validate against `meta.profile` claims.
    use_meta_profiles: bool,
    unknown_profile: UnknownProfilePolicy,
    /// Per-tenant profile overlays, fed from stored StructureDefinition
    /// writes. `None` disables the feature.
    tenant_profiles: Option<TenantProfileMap>,
    /// `ImplementationGuide.global` profiles of the stored IGs
    /// (`HFS_VALIDATION_IG_GLOBAL`). `None` disables the feature.
    global_profiles: Option<GlobalProfileMap>,
    /// Allow stored StructureDefinitions to override embedded core
    /// definitions with the same canonical URL (`HFS_VALIDATION_SHADOW_CORE`).
    shadow_core: bool,
    /// `true` while a startup rehydration pass is announced but not finished;
    /// validation waits for it (see [`Self::begin_rehydration`]).
    rehydrating: tokio::sync::watch::Sender<bool>,
    /// Upper bound on that wait (`HFS_VALIDATION_REHYDRATE_WAIT_MS`).
    rehydrate_wait: Duration,
    /// Compiled-profile cache on disk (`HFS_VALIDATION_PROFILE_CACHE`).
    profile_cache: Option<crate::validation_cache::ProfileCache>,
    /// The stored StructureDefinitions folded into the registries, with
    /// their row stamps and schemas — what the cache file is written from.
    stored_index: std::sync::Mutex<crate::validation_cache::StoredIndex>,
    /// Signalled when `stored_index` changed and the cache file is stale.
    cache_dirty: tokio::sync::Notify,
    /// Tenant → binding version pins of its installed profiles
    /// ([`crate::packages::pins`]), applied when a profile is registered.
    binding_pins:
        RwLock<std::collections::HashMap<String, Arc<crate::packages::pins::ProfilePins>>>,
    /// `HFS_TERMINOLOGY_SERVER`, kept for endpoints that override the
    /// terminology mode but inherit the server (FHIR server manager).
    env_terminology_server: Option<String>,
    /// The `HFS_VALIDATION_TERMINOLOGY` mode in effect (`auto` resolved).
    env_terminology_mode: &'static str,
    /// `HFS_VALIDATION_TERMINOLOGY_TIMEOUT_MS`.
    terminology_timeout: Duration,
    /// Terminology providers of endpoints that override validation or bind
    /// their own terminology server, by `mode|url|timeout|version`.
    endpoint_terminology: DashMap<String, Option<Arc<dyn TerminologyProvider>>>,
    /// `Bundle.signature` verification (`HFS_VALIDATION_SIGNATURES`);
    /// `None` = off.
    signatures: Option<helios_fhir_validator::SignatureOptions>,
    /// The stored Questionnaires, which a QuestionnaireResponse is checked
    /// against. Set once the server's storage is known; until then (and
    /// without it) responses are not checked against their Questionnaire.
    questionnaires:
        std::sync::OnceLock<Arc<dyn crate::validation_questionnaires::StoredQuestionnaires>>,
    /// The tenant's SearchParameter registry (core + custom), which a
    /// CapabilityStatement's `searchParam.type` is held to. Set once the
    /// server's storage is known.
    search_parameters: std::sync::OnceLock<Arc<SearchParameterLookup>>,
    /// Severity of an unresolvable HL7-namespace uri
    /// (`HFS_VALIDATION_HL7_URLS`); `None` = off.
    hl7_urls: Option<Severity>,
    /// Severity of an XML child element out of order
    /// (`HFS_VALIDATION_XML_ELEMENT_ORDER`); `None` = not reported.
    xml_element_order: Option<Severity>,
    /// Rate-limited log of the issues a write is not rejected for
    /// (`HFS_VALIDATION_LOG_*`, see [`crate::validation_log`]).
    issue_log: ValidationLog,
}

/// One client-supplied resource body waiting for
/// [`ValidationService::prepare_writes`].
pub struct PendingWrite<'a> {
    /// The resource type the request addresses.
    pub resource_type: String,
    /// The body; cleaned in place.
    pub resource: &'a mut Value,
    /// What reading the body found that its JSON form no longer shows (an
    /// XML body's children out of order, see
    /// [`crate::extractors::FhirResource`]): reported with the validator's
    /// issues, so under `enforce` an error among them rejects the write.
    /// Empty for JSON bodies.
    pub parse_issues: Vec<ValidationError>,
}

/// One item of a validation chunk: `(position, resource type, resource,
/// parse issues)`.
type ChunkItem = (usize, String, Value, Vec<ValidationError>);

/// What a pool thread hands back for one chunk of a Bundle.
struct ValidatedChunk {
    /// `(resource type, resource, outcome)` per item, in order.
    items: Vec<(String, Value, Result<(), RestError>)>,
    log: IssueBatch,
}

/// What the request's endpoint changes about validation (FHIR server
/// manager). Built only for an endpoint with its own `validation` or
/// `terminology` section; inherited endpoints validate with the service as
/// configured.
struct EndpointValidation {
    mode: ValidationMode,
    terminology: Option<Arc<dyn TerminologyProvider>>,
    required_profiles: Vec<helios_endpoints::model::ProfileRequirement>,
    stored_profiles: bool,
}

/// Builds the terminology provider for a terminology mode and server, the
/// way [`ValidationService::from_config`] does for the environment.
fn build_terminology_provider(
    mode: &str,
    server: Option<&str>,
    timeout: Duration,
    version: helios_fhir::FhirVersion,
) -> Option<Arc<dyn TerminologyProvider>> {
    build_endpoint_terminology_provider(mode, server, false, None, timeout, version)
}

/// [`build_terminology_provider`] for an endpoint: when `server` is the
/// endpoint's own binding (`endpoint_bound`, a console-entered URL other than
/// the server's installed service), the validator's calls go through the
/// outbound guard and carry `token` (its opened `terminology.token`).
fn build_endpoint_terminology_provider(
    mode: &str,
    server: Option<&str>,
    endpoint_bound: bool,
    token: Option<String>,
    timeout: Duration,
    version: helios_fhir::FhirVersion,
) -> Option<Arc<dyn TerminologyProvider>> {
    // `server` names a remote server; `None` is the server's own
    // terminology service (embedded or remote) when one is installed.
    let installed = crate::terminology::server_terminology_url();
    let service = match server {
        Some(url)
            if endpoint_bound
                && installed.as_deref().map(|u| u.trim_end_matches('/'))
                    != Some(url.trim_end_matches('/')) =>
        {
            Some(crate::terminology::endpoint_service(
                url,
                token,
                crate::terminology::TxCaller::Validator,
            ))
        }
        _ => crate::terminology::terminology_for(server, crate::terminology::TxCaller::Validator),
    };
    match (mode, service) {
        ("remote", Some((label, service))) => Some(Arc::new(CompositeTerminologyProvider::new(
            helios_fhir_validator::core_terminology(version),
            Arc::new(RemoteTerminologyProvider::from_service(
                label, service, timeout,
            )),
        ))),
        ("remote-only", Some((label, service))) => Some(Arc::new(
            RemoteTerminologyProvider::from_service(label, service, timeout),
        )),
        // `remote` without a server degrades to the embedded value sets.
        ("embedded", _) | ("remote", None) => {
            let provider: Arc<dyn TerminologyProvider> =
                helios_fhir_validator::core_terminology(version);
            Some(provider)
        }
        _ => None,
    }
}

impl Default for ValidationService {
    fn default() -> Self {
        Self {
            mode: ValidationMode::Off,
            constraint_evaluator: Some(constraint_evaluator(
                ValidationConfig::default().constraint_budget_ms,
            )),
            terminology: None,
            suppress_constraints: vec!["dom-6".to_string()],
            terminology_fail: TerminologyFailMode::Open,
            display_issues: Severity::Warning,
            check_extensible: true,
            best_practice: true,
            unknown_extensions: UnknownExtensionPolicy::Lenient,
            use_meta_profiles: true,
            unknown_profile: UnknownProfilePolicy::Warn,
            tenant_profiles: Some(DashMap::new()),
            global_profiles: Some(DashMap::new()),
            shadow_core: false,
            rehydrating: tokio::sync::watch::Sender::new(false),
            rehydrate_wait: Duration::from_millis(60_000),
            profile_cache: None,
            stored_index: Default::default(),
            cache_dirty: tokio::sync::Notify::new(),
            binding_pins: Default::default(),
            env_terminology_server: None,
            env_terminology_mode: "off",
            terminology_timeout: Duration::from_millis(3000),
            endpoint_terminology: DashMap::new(),
            signatures: Some(helios_fhir_validator::SignatureOptions::default()),
            questionnaires: Default::default(),
            search_parameters: Default::default(),
            hl7_urls: Some(Severity::Error),
            xml_element_order: Some(Severity::Error),
            issue_log: ValidationLog::default(),
        }
    }
}

impl ValidationService {
    /// A service with the default posture: write path off, constraints on
    /// (dom-6 suppressed, the default time budget), meta.profile honored,
    /// unresolvable profiles warned, stored profiles on, no terminology
    /// provider.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a service from `HFS_VALIDATION_*` configuration.
    /// `terminology_server` is `HFS_TERMINOLOGY_SERVER` (required for
    /// `terminology = remote`; the config validator enforces the pairing).
    pub fn from_config(
        config: &ValidationConfig,
        terminology_server: Option<&str>,
        version: helios_fhir::FhirVersion,
    ) -> Self {
        let mode = match config.mode.as_str() {
            "log" => ValidationMode::Log,
            "enforce" => ValidationMode::Enforce,
            _ => ValidationMode::Off,
        };
        let unknown_profile = match config.unknown_profile.as_str() {
            "error" => UnknownProfilePolicy::Error,
            "ignore" => UnknownProfilePolicy::Ignore,
            _ => UnknownProfilePolicy::Warn,
        };
        // `HFS_VALIDATION_TERMINOLOGY=remote` keeps its meaning ("core first,
        // then the terminology service") whether the service is embedded or
        // a remote `HFS_TERMINOLOGY_SERVER` (design §4.3).
        // `auto` (the default): the terminology service when there is one —
        // LOINC, SNOMED CT and UCUM codes are only checked there — else the
        // offline core value sets.
        let terminology_mode = match config.terminology.as_str() {
            "auto" if Self::service_available(terminology_server) => "remote",
            "auto" | "embedded" => "embedded",
            "remote" => "remote",
            "remote-only" => "remote-only",
            _ => "off",
        };
        let terminology: Option<Arc<dyn TerminologyProvider>> = match terminology_mode {
            "remote" | "remote-only" if !Self::service_available(terminology_server) => None,
            mode => build_terminology_provider(
                mode,
                terminology_server,
                Duration::from_millis(config.terminology_timeout_ms),
                version,
            ),
        };
        let terminology_fail = match config.terminology_fail.as_str() {
            "closed" => TerminologyFailMode::Closed,
            "closed-required" => TerminologyFailMode::ClosedRequired,
            _ => TerminologyFailMode::Open,
        };
        let signatures = (config.signatures != "off").then(|| {
            let paths: Vec<std::path::PathBuf> = config
                .signature_certs
                .iter()
                .map(std::path::PathBuf::from)
                .collect();
            let (keys, problems) = helios_fhir_validator::SignatureOptions::load_keys(&paths);
            for problem in problems {
                warn!("HFS_VALIDATION_SIGNATURE_CERTS: {problem}");
            }
            helios_fhir_validator::SignatureOptions {
                keys,
                trust: if config.signature_trust == "listed" {
                    helios_fhir_validator::SignatureTrust::Listed
                } else {
                    helios_fhir_validator::SignatureTrust::Any
                },
                untrusted_severity: if config.signature_untrusted == "error" {
                    Severity::Error
                } else {
                    Severity::Warning
                },
            }
        });
        let empty_fails = config.empty_invariant == "fail";
        Self {
            mode,
            constraint_evaluator: config.constraints.then(|| {
                constraint_evaluator(config.constraint_budget_ms).with_empty_fails(empty_fails)
            }),
            terminology,
            suppress_constraints: config.suppress_constraints.clone(),
            terminology_fail,
            display_issues: match config.display_issues.as_str() {
                "error" => Severity::Error,
                _ => Severity::Warning,
            },
            check_extensible: config.extensible_bindings != "off",
            best_practice: config.best_practice != "off",
            unknown_extensions: match config.unknown_extensions.as_str() {
                "error" => UnknownExtensionPolicy::Error,
                _ => UnknownExtensionPolicy::Lenient,
            },
            use_meta_profiles: config.meta_profiles,
            unknown_profile,
            tenant_profiles: config.stored_profiles.then(DashMap::new),
            global_profiles: (config.stored_profiles && config.ig_global).then(DashMap::new),
            shadow_core: config.shadow_core,
            rehydrating: tokio::sync::watch::Sender::new(false),
            rehydrate_wait: Duration::from_millis(config.rehydrate_wait_ms),
            profile_cache: None,
            stored_index: Default::default(),
            cache_dirty: tokio::sync::Notify::new(),
            binding_pins: Default::default(),
            env_terminology_server: terminology_server.map(str::to_string),
            env_terminology_mode: terminology_mode,
            terminology_timeout: Duration::from_millis(config.terminology_timeout_ms),
            endpoint_terminology: DashMap::new(),
            signatures,
            questionnaires: Default::default(),
            search_parameters: Default::default(),
            hl7_urls: match config.hl7_urls.as_str() {
                "off" => None,
                "warning" => Some(Severity::Warning),
                _ => Some(Severity::Error),
            },
            xml_element_order: match config.xml_element_order.as_str() {
                "off" => None,
                "warning" => Some(Severity::Warning),
                _ => Some(Severity::Error),
            },
            issue_log: ValidationLog::default(),
        }
    }

    /// Persist compiled stored profiles under `dir` so a restart only
    /// converts what changed (see [`crate::validation_cache`]). `None`
    /// leaves the cache off.
    pub fn with_profile_cache(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.profile_cache = dir.and_then(|dir| {
            let cache = crate::validation_cache::ProfileCache::new(&dir, self.shadow_core);
            if cache.is_none() {
                warn!(dir = %dir.display(), "cannot fingerprint this build; compiled-profile cache disabled");
            }
            cache
        });
        self
    }

    /// Use an explicit cache (tests pin the fingerprint).
    pub fn with_profile_cache_at(
        mut self,
        cache: Option<crate::validation_cache::ProfileCache>,
    ) -> Self {
        self.profile_cache = cache;
        self
    }

    /// Replace the terminology provider (bindings stay unchecked without one).
    pub fn with_terminology(mut self, provider: Arc<dyn TerminologyProvider>) -> Self {
        self.terminology = Some(provider);
        self
    }

    /// The configured write-path mode.
    pub fn mode(&self) -> ValidationMode {
        self.mode
    }

    /// Replace the limits of the validation issue log (the default is
    /// `HFS_VALIDATION_LOG_*`).
    pub fn with_issue_log_limits(
        mut self,
        limits: crate::validation_log::ValidationLogLimits,
    ) -> Self {
        self.issue_log = ValidationLog::new(limits);
        self
    }

    /// The rate-limited log of write-path validation issues.
    pub fn issue_log(&self) -> &ValidationLog {
        &self.issue_log
    }

    /// The write-path mode of the request running on this task: its
    /// endpoint's own mode when it overrides validation (FHIR server
    /// manager), else [`Self::mode`].
    pub fn effective_mode(&self) -> ValidationMode {
        crate::endpoint::with_current(|r| r.endpoint.spec.validation.as_ref().map(|v| v.mode))
            .flatten()
            .map_or(self.mode, mode_of)
    }

    /// The current request's endpoint override, if its endpoint has its own
    /// `validation` or `terminology` section.
    fn endpoint_override(&self, version: FhirVersion) -> Option<EndpointValidation> {
        let endpoint = crate::endpoint::with_current(|r| std::sync::Arc::clone(&r.endpoint))?;
        let spec = &endpoint.spec;
        if spec.validation.is_none() && spec.terminology.is_none() {
            return None;
        }
        let server = match &spec.terminology {
            Some(binding) => binding.server_url.clone(),
            None => self.env_terminology_server.clone(),
        };
        // The endpoint's own credential for its own server (sealed).
        let token = spec
            .terminology
            .as_ref()
            .and_then(|b| b.server_url.as_ref())
            .and_then(|_| crate::terminology::endpoint_terminology_token(&endpoint));
        let token_key = crate::terminology::token_fingerprint(token.as_deref());
        let endpoint_bound = spec
            .terminology
            .as_ref()
            .and_then(|b| b.server_url.as_deref())
            .is_some_and(|u| Some(u) != self.env_terminology_server.as_deref());
        let timeout = spec
            .terminology
            .as_ref()
            .and_then(|b| b.timeout_secs)
            .map_or(self.terminology_timeout, |s| {
                Duration::from_secs(u64::from(s))
            });
        let (mode, terminology, required_profiles, stored_profiles) = match &spec.validation {
            Some(v) => {
                let tmode = crate::endpoint::effective::terminology_mode_str(v.terminology);
                let key = format!(
                    "{tmode}|{}|{}|{version:?}|{token_key}",
                    server.as_deref().unwrap_or(""),
                    timeout.as_millis()
                );
                let provider = self
                    .endpoint_terminology
                    .entry(key)
                    .or_insert_with(|| {
                        build_endpoint_terminology_provider(
                            tmode,
                            server.as_deref(),
                            endpoint_bound,
                            token.clone(),
                            timeout,
                            version,
                        )
                    })
                    .clone();
                (
                    mode_of(v.mode),
                    provider,
                    v.required_profiles.clone(),
                    v.stored_profiles && self.tenant_profiles.is_some(),
                )
            }
            None => {
                // Only the terminology server differs: keep the server's mode,
                // pointed at the endpoint's server.
                let provider = if spec
                    .terminology
                    .as_ref()
                    .and_then(|b| b.server_url.as_deref())
                    == self.env_terminology_server.as_deref()
                {
                    self.terminology.clone()
                } else {
                    let tmode = self.terminology_mode_name();
                    let key = format!(
                        "{tmode}|{}|{}|{version:?}|{token_key}",
                        server.as_deref().unwrap_or(""),
                        timeout.as_millis()
                    );
                    self.endpoint_terminology
                        .entry(key)
                        .or_insert_with(|| {
                            build_endpoint_terminology_provider(
                                tmode,
                                server.as_deref(),
                                endpoint_bound,
                                token.clone(),
                                timeout,
                                version,
                            )
                        })
                        .clone()
                };
                (
                    self.mode,
                    provider,
                    Vec::new(),
                    self.tenant_profiles.is_some(),
                )
            }
        };
        Some(EndpointValidation {
            mode,
            terminology,
            required_profiles,
            stored_profiles,
        })
    }

    /// Validates a **stored** resource exactly as an `enforce` write to the
    /// current endpoint ([`crate::endpoint::current`]) would: the endpoint's
    /// terminology provider, stored-profile switch and the required profiles
    /// of `resource_type`, whatever mode the endpoint is in (validation
    /// scans, `helios-validation-scan`). Every issue is returned; the caller
    /// decides (error severity = enforce would refuse an update).
    pub async fn validate_as_enforce(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &Value,
    ) -> Vec<ValidationError> {
        let required: Vec<String> = self
            .endpoint_override(version)
            .map(|e| {
                e.required_profiles
                    .into_iter()
                    .filter(|r| r.resource_type == resource_type)
                    .map(|r| r.profile)
                    .collect()
            })
            .unwrap_or_default();
        self.validate_resource(version, resource, required, Some(tenant))
            .await
    }

    /// The validator settings `endpoint` uses, as a validation scan shows
    /// and records them: its own `validation` section, or the server's
    /// `HFS_VALIDATION_*` when it inherits.
    pub fn scan_settings(&self, endpoint: &helios_endpoints::Endpoint) -> Value {
        let mode_name = |m: ValidationMode| match m {
            ValidationMode::Off => "off",
            ValidationMode::Log => "log",
            ValidationMode::Enforce => "enforce",
        };
        let server = endpoint
            .spec
            .terminology
            .as_ref()
            .and_then(|b| b.server_url.clone())
            .or_else(|| self.env_terminology_server.clone());
        let mut v = match &endpoint.spec.validation {
            Some(s) => serde_json::json!({
                "inherited": false,
                "mode": mode_name(mode_of(s.mode)),
                "terminology": crate::endpoint::effective::terminology_mode_str(s.terminology),
                "storedProfiles": s.stored_profiles && self.tenant_profiles.is_some(),
                "requiredProfiles": s.required_profiles,
            }),
            None => serde_json::json!({
                "inherited": true,
                "mode": mode_name(self.mode),
                "terminology": self.terminology_mode_name(),
                "storedProfiles": self.tenant_profiles.is_some(),
                "requiredProfiles": [],
            }),
        };
        v["terminologyServer"] = serde_json::json!(server);
        v["metaProfiles"] = serde_json::json!(self.use_meta_profiles);
        v["igGlobalProfiles"] = serde_json::json!(self.global_profiles.is_some());
        v["bestPractice"] = serde_json::json!(self.best_practice);
        v["suppressedConstraints"] = serde_json::json!(self.suppress_constraints);
        v["fhirVersion"] = serde_json::json!(endpoint.spec.fhir_version.fhir_version_string());
        v
    }

    /// Whether `remote` terminology checking has a service to call.
    fn service_available(server: Option<&str>) -> bool {
        server.is_some() || crate::terminology::server_terminology().is_some()
    }

    /// The environment terminology mode (`auto` resolved; `off` when no
    /// provider was built), used when an endpoint binds only a server.
    fn terminology_mode_name(&self) -> &'static str {
        match &self.terminology {
            None => "off",
            Some(_) => self.env_terminology_mode,
        }
    }

    /// Validate a resource against the core pack for `version` (overlaid
    /// with the tenant's stored profiles) plus any extra profile canonicals.
    /// Structural issues first, then constraint issues, then binding issues.
    pub async fn validate_resource(
        &self,
        version: FhirVersion,
        resource: &Value,
        profiles: Vec<String>,
        tenant: Option<&str>,
    ) -> Vec<ValidationError> {
        // FHIR server manager: the endpoint's terminology provider and
        // stored-profile switch replace the server's.
        let endpoint = self.endpoint_override(version);
        let terminology = match &endpoint {
            Some(e) => e.terminology.clone(),
            None => self.terminology.clone(),
        };
        let tenant = match &endpoint {
            Some(e) if !e.stored_profiles => None,
            _ => tenant,
        };
        let terminology = terminology.as_deref();
        // While a cold rehydration is still filling the registries, validate
        // right away and only wait (then validate again) when the pass hit a
        // definition the registries could not resolve — a request whose
        // profiles are already there, or that needs none, never waits.
        if self.is_rehydrating() {
            let misses = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let issues = self
                .validate_with(
                    version,
                    resource,
                    profiles.clone(),
                    tenant,
                    Some(&misses),
                    terminology,
                )
                .await;
            if !misses.load(std::sync::atomic::Ordering::Relaxed) {
                return issues;
            }
            self.await_rehydration().await;
        }
        self.validate_with(version, resource, profiles, tenant, None, terminology)
            .await
    }

    async fn validate_with(
        &self,
        version: FhirVersion,
        resource: &Value,
        profiles: Vec<String>,
        tenant: Option<&str>,
        misses: Option<&Arc<std::sync::atomic::AtomicBool>>,
        terminology: Option<&dyn TerminologyProvider>,
    ) -> Vec<ValidationError> {
        let core = helios_fhir_validator::packs::core_registry(version);
        let resolver: Arc<dyn SchemaResolver> = match self.tenant_overlay(tenant, version) {
            Some(overlay) => Arc::new(CompositeResolver::new(vec![overlay, core])),
            None => core,
        };
        let resolver: Arc<dyn SchemaResolver> = match misses {
            Some(flag) => Arc::new(MissRecorder {
                inner: resolver,
                missed: Arc::clone(flag),
            }),
            None => resolver,
        };
        let validator = Validator::new(resolver);
        let opts = ValidationOptions {
            profiles,
            use_meta_profiles: self.use_meta_profiles,
            unknown_profile: self.unknown_profile,
            // An extension outside its declared context is an error, as
            // the HL7 validator reports it (warning on canonical resources).
            check_extension_context: true,
            unknown_extensions: self.unknown_extensions,
            global_profiles: self.global_profiles_for(tenant, version),
            hl7_urls: self.hl7_urls,
        };
        let questionnaires =
            self.questionnaires
                .get()
                .map(|store| crate::validation_questionnaires::ForTenant {
                    store: Arc::clone(store),
                    tenant,
                    version,
                });
        let search_parameters = self
            .search_parameters
            .get()
            .map(|lookup| TenantSearchParameters {
                registry: lookup(tenant.unwrap_or(crate::validation::DEFAULT_LOOKUP_TENANT)),
                version,
            });
        let handlers = EffectHandlers {
            constraints: self
                .constraint_evaluator
                .as_ref()
                .map(|e| e as &dyn helios_fhir_validator::ConstraintEvaluator),
            terminology,
            suppress_constraints: &self.suppress_constraints,
            terminology_fail: self.terminology_fail,
            display_issues: self.display_issues,
            check_extensible: self.check_extensible,
            // Unresolved internal narrative links are errors, as the HL7
            // validator reports them.
            narrative_links: true,
            // CodeSystem/ValueSet authoring, canonical URL and RFC 3986
            // Identifier rules, as the HL7 validator reports them.
            resource_rules: true,
            best_practice: self.best_practice,
            signatures: self.signatures.as_ref(),
            questionnaires: questionnaires
                .as_ref()
                .map(|q| q as &dyn helios_fhir_validator::QuestionnaireSource),
            search_parameters: search_parameters
                .as_ref()
                .map(|s| s as &dyn helios_fhir_validator::SearchParameterSource),
        };
        let validation = validator.validate(resource, version, &opts, &handlers);
        if runs_off_the_async_workers(resource) {
            // The walk and the constraint evaluation are synchronous CPU
            // work, and a large resource has seconds of it (bounded by
            // `HFS_VALIDATION_CONSTRAINT_BUDGET_MS`). `block_in_place` hands
            // this worker's other tasks to another thread for the duration,
            // so the requests queued behind this one keep being served.
            tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(validation))
        } else {
            validation.await
        }
    }

    /// Hold CapabilityStatement search parameters to the SearchParameters
    /// `lookup` finds for a tenant from now on. Only the first call counts.
    pub fn use_search_parameters(&self, lookup: Arc<SearchParameterLookup>) {
        let _ = self.search_parameters.set(lookup);
    }

    /// The issues of reading an XML body ([`PendingWrite::parse_issues`],
    /// [`crate::extractors::FhirResource`]) as this server reports them:
    /// children out of order ([`ErrorKind::ElementOrder`]) at the
    /// `HFS_VALIDATION_XML_ELEMENT_ORDER` severity (`error` by default, as
    /// the HL7 validator; `warning` lets a misordered sender's writes through
    /// under `enforce` while it is fixed), or dropped when it is `off`.
    pub fn xml_parse_issues(&self, issues: Vec<ValidationError>) -> Vec<ValidationError> {
        issues
            .into_iter()
            .filter_map(|issue| match issue.kind {
                ErrorKind::ElementOrder => self
                    .xml_element_order
                    .map(|severity| issue.with_severity(severity)),
                _ => Some(issue),
            })
            .collect()
    }

    /// Check QuestionnaireResponses against the Questionnaires in `store`
    /// from now on. Only the first call counts.
    pub fn use_questionnaires(
        &self,
        store: Arc<dyn crate::validation_questionnaires::StoredQuestionnaires>,
    ) {
        let _ = self.questionnaires.set(store);
    }

    /// The one entry point for a client-supplied resource body on a REST
    /// write (create, update, conditional update, batch and transaction
    /// `POST`/`PUT` entries): removes its empty objects, arrays, strings and
    /// `null` members (#2554, see [`drop_empty_elements`]) and runs the
    /// write-path gate, [`Self::check_write`].
    ///
    /// The order follows the mode. Under `enforce` the client asked for
    /// strict checking, so the body is validated as sent and an empty element
    /// the validator flags (`ele-1`) is still a `422`; what passes is cleaned
    /// afterwards, so the stored copy carries none of the empty members the
    /// validator does not flag (`[]`, `null`). Under `off` and `log` the body
    /// is cleaned first, so `log` reports what is actually stored.
    ///
    /// `Ok(())` = proceed with the write, `resource` cleaned; `Err` = reject.
    pub async fn prepare_write(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &mut Value,
    ) -> Result<(), RestError> {
        let mut log = IssueBatch::default();
        let result = self
            .prepare_write_collect(tenant, version, resource_type, resource, &[], &mut log)
            .await;
        self.issue_log.record(log);
        result
    }

    /// [`Self::prepare_write`] for the request handlers: the same checks with
    /// the same outcome, run on the validation thread pool
    /// ([`crate::validation_pool`]) instead of the request's async task.
    /// `parse_issues` are those of [`PendingWrite::parse_issues`].
    pub async fn prepare_write_offloaded(
        self: &Arc<Self>,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &mut Value,
        parse_issues: Vec<ValidationError>,
    ) -> Result<(), RestError> {
        self.prepare_writes(
            tenant,
            version,
            vec![PendingWrite {
                resource_type: resource_type.to_string(),
                resource,
                parse_issues,
            }],
        )
        .await
    }

    /// [`Self::prepare_write`] for every write entry of one Bundle, in entry
    /// order, on the validation thread pool.
    ///
    /// What the caller sees is what validating the entries one after the
    /// other gave: every resource is cleaned as [`Self::prepare_write`]
    /// cleans it, and the error is the one of the **first** entry that fails
    /// (entries behind a failed one may not be validated at all, as before).
    /// What changes is where and when the work happens: the entries are cut
    /// into chunks ([`crate::validation_pool::chunk_size`]), the chunks are
    /// validated in parallel on pool threads, and the issues to log are
    /// recorded once for the whole Bundle, so entries that repeat an issue
    /// share one line.
    ///
    /// Under `off` nothing leaves the calling task. Under `log` the cleanup
    /// runs here, in entry order, before any validation starts; under
    /// `enforce` each resource is validated as sent and cleaned when it
    /// passed, as in [`Self::prepare_write`].
    pub async fn prepare_writes(
        self: &Arc<Self>,
        tenant: &str,
        version: FhirVersion,
        mut writes: Vec<PendingWrite<'_>>,
    ) -> Result<(), RestError> {
        let mode = self.effective_mode();
        if mode != ValidationMode::Enforce {
            for write in &mut writes {
                drop_empty_elements(write.resource);
            }
        }
        if mode == ValidationMode::Off || writes.is_empty() {
            return Ok(());
        }
        let cleaned = mode != ValidationMode::Enforce;
        if !crate::validation_pool::enabled() {
            // The pool is off: on this task, one after the other.
            let mut log = IssueBatch::default();
            let mut result = Ok(());
            for write in &mut writes {
                result = self
                    .validate_pending(
                        tenant,
                        version,
                        &write.resource_type,
                        write.resource,
                        &write.parse_issues,
                        cleaned,
                        &mut log,
                    )
                    .await;
                if result.is_err() {
                    break;
                }
            }
            self.issue_log.record(log);
            return result;
        }

        // The pool threads own what they validate: the resources move out of
        // the caller's slots and back in when their chunk is done.
        let endpoint = crate::endpoint::current();
        let first_failed = Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
        let chunk_size = crate::validation_pool::chunk_size(writes.len());
        let mut jobs = Vec::with_capacity(writes.len().div_ceil(chunk_size));
        for (chunk_index, chunk) in writes.chunks_mut(chunk_size).enumerate() {
            let items: Vec<ChunkItem> = chunk
                .iter_mut()
                .enumerate()
                .map(|(offset, write)| {
                    (
                        chunk_index * chunk_size + offset,
                        std::mem::take(&mut write.resource_type),
                        std::mem::take(write.resource),
                        std::mem::take(&mut write.parse_issues),
                    )
                })
                .collect();
            let service = Arc::clone(self);
            let tenant = tenant.to_string();
            let first_failed = Arc::clone(&first_failed);
            let work = async move {
                service
                    .validate_chunk(&tenant, version, items, cleaned, Some(&first_failed))
                    .await
            };
            // The request's endpoint is a task-local; the job is not on the
            // request's task.
            let endpoint = endpoint.clone();
            jobs.push(crate::validation_pool::run(async move {
                match endpoint {
                    Some(endpoint) => crate::endpoint::scope(endpoint, work).await,
                    None => work.await,
                }
            }));
        }
        let outcomes = futures::future::join_all(jobs).await;

        let mut log = IssueBatch::default();
        let mut result = Ok(());
        let mut lost = false;
        let mut slots = writes.iter_mut();
        for outcome in outcomes {
            let Some(chunk) = outcome else {
                // The job panicked (logged by the pool); its resources are
                // gone with it.
                lost = true;
                continue;
            };
            log.merge(chunk.log);
            for (resource_type, resource, checked) in chunk.items {
                if let Some(slot) = slots.next() {
                    slot.resource_type = resource_type;
                    *slot.resource = resource;
                }
                if result.is_ok() {
                    result = checked;
                }
            }
        }
        self.issue_log.record(log);
        if lost && result.is_ok() {
            return Err(RestError::InternalError {
                message: "write-path validation failed unexpectedly".to_string(),
            });
        }
        result
    }

    /// One chunk of [`Self::prepare_writes`], on a pool thread: its items in
    /// order, skipping those behind the first failure of the Bundle when
    /// `first_failed` tracks it (every item is validated without it).
    async fn validate_chunk(
        &self,
        tenant: &str,
        version: FhirVersion,
        items: Vec<ChunkItem>,
        cleaned: bool,
        first_failed: Option<&std::sync::atomic::AtomicUsize>,
    ) -> ValidatedChunk {
        use std::sync::atomic::Ordering;
        let mut log = IssueBatch::default();
        let mut done = Vec::with_capacity(items.len());
        for (position, resource_type, mut resource, parse_issues) in items {
            let checked = if first_failed.is_some_and(|f| position > f.load(Ordering::Acquire)) {
                // An earlier entry already rejected the Bundle.
                Ok(())
            } else {
                let checked = self
                    .validate_pending(
                        tenant,
                        version,
                        &resource_type,
                        &mut resource,
                        &parse_issues,
                        cleaned,
                        &mut log,
                    )
                    .await;
                if checked.is_err()
                    && let Some(first_failed) = first_failed
                {
                    first_failed.fetch_min(position, Ordering::AcqRel);
                }
                checked
            };
            done.push((resource_type, resource, checked));
        }
        ValidatedChunk { items: done, log }
    }

    /// [`Self::prepare_write`] for every resource of one bulk-import batch
    /// (`$bulk-submit` ingestion), each judged on its own: the outcome of
    /// each write, in order, instead of a Bundle's first failure.
    ///
    /// Every resource is validated and cleaned exactly as a REST write of it
    /// to the current endpoint would be — same mode, required profiles,
    /// terminology, stored profiles and empty-element handling — and the
    /// issues that do not reject a write are logged once for the batch,
    /// through the same rate-limited log. The chunks run on the validation
    /// thread pool, so a batch shares the pool's bound on concurrency with
    /// the REST writes. A chunk that panicked leaves its resources failed
    /// (`InternalError`), never accepted.
    pub async fn prepare_import_writes(
        self: &Arc<Self>,
        tenant: &str,
        version: FhirVersion,
        mut writes: Vec<PendingWrite<'_>>,
    ) -> Vec<Result<(), RestError>> {
        let count = writes.len();
        let mode = self.effective_mode();
        if mode != ValidationMode::Enforce {
            for write in &mut writes {
                drop_empty_elements(write.resource);
            }
        }
        if mode == ValidationMode::Off || count == 0 {
            return (0..count).map(|_| Ok(())).collect();
        }
        let cleaned = mode != ValidationMode::Enforce;
        let mut log = IssueBatch::default();
        if !crate::validation_pool::enabled() {
            let mut results = Vec::with_capacity(count);
            for write in &mut writes {
                results.push(
                    self.validate_pending(
                        tenant,
                        version,
                        &write.resource_type,
                        write.resource,
                        &write.parse_issues,
                        cleaned,
                        &mut log,
                    )
                    .await,
                );
            }
            self.issue_log.record(log);
            return results;
        }

        let endpoint = crate::endpoint::current();
        let chunk_size = crate::validation_pool::chunk_size(count);
        let mut jobs = Vec::with_capacity(count.div_ceil(chunk_size));
        for (chunk_index, chunk) in writes.chunks_mut(chunk_size).enumerate() {
            let items: Vec<ChunkItem> = chunk
                .iter_mut()
                .enumerate()
                .map(|(offset, write)| {
                    (
                        chunk_index * chunk_size + offset,
                        std::mem::take(&mut write.resource_type),
                        std::mem::take(write.resource),
                        std::mem::take(&mut write.parse_issues),
                    )
                })
                .collect();
            let service = Arc::clone(self);
            let tenant = tenant.to_string();
            let work = async move {
                service
                    .validate_chunk(&tenant, version, items, cleaned, None)
                    .await
            };
            let endpoint = endpoint.clone();
            jobs.push(crate::validation_pool::run(async move {
                match endpoint {
                    Some(endpoint) => crate::endpoint::scope(endpoint, work).await,
                    None => work.await,
                }
            }));
        }
        let outcomes = futures::future::join_all(jobs).await;

        let mut results = Vec::with_capacity(count);
        for (chunk_index, outcome) in outcomes.into_iter().enumerate() {
            let start = chunk_index * chunk_size;
            let len = chunk_size.min(count - start);
            match outcome {
                Some(chunk) => {
                    log.merge(chunk.log);
                    for ((resource_type, resource, checked), slot) in
                        chunk.items.into_iter().zip(&mut writes[start..start + len])
                    {
                        slot.resource_type = resource_type;
                        *slot.resource = resource;
                        results.push(checked);
                    }
                }
                None => {
                    // The job panicked (logged by the pool): its resources
                    // are gone with it, and must not be written.
                    for _ in 0..len {
                        results.push(Err(RestError::InternalError {
                            message: "write-path validation failed unexpectedly".to_string(),
                        }));
                    }
                }
            }
        }
        self.issue_log.record(log);
        results
    }

    /// One resource of [`Self::prepare_writes`]: [`Self::prepare_write`]'s
    /// steps, minus the cleanup when the caller already did it.
    #[allow(clippy::too_many_arguments)]
    async fn validate_pending(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &mut Value,
        parse_issues: &[ValidationError],
        cleaned: bool,
        log: &mut IssueBatch,
    ) -> Result<(), RestError> {
        if !cleaned {
            return self
                .prepare_write_collect(tenant, version, resource_type, resource, parse_issues, log)
                .await;
        }
        let started = std::time::Instant::now();
        let result = self
            .check_write_collect(tenant, version, resource_type, resource, parse_issues, log)
            .await;
        debug!(
            target: "helios_fhir_validator::timing",
            resource_type = %resource_type,
            elapsed_us = started.elapsed().as_micros() as u64,
            "write-path validation (prepare_write)"
        );
        result
    }

    /// [`Self::prepare_write`], with the issues to log added to `log`
    /// instead of written: the caller records them once for its request, so
    /// the entries of one Bundle share their lines.
    async fn prepare_write_collect(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &mut Value,
        parse_issues: &[ValidationError],
        log: &mut IssueBatch,
    ) -> Result<(), RestError> {
        let started = std::time::Instant::now();
        let result = if self.effective_mode() == ValidationMode::Enforce {
            let checked = self
                .check_write_collect(tenant, version, resource_type, resource, parse_issues, log)
                .await;
            if checked.is_ok() {
                drop_empty_elements(resource);
            }
            checked
        } else {
            drop_empty_elements(resource);
            self.check_write_collect(tenant, version, resource_type, resource, parse_issues, log)
                .await
        };
        debug!(
            target: "helios_fhir_validator::timing",
            resource_type = %resource_type,
            elapsed_us = started.elapsed().as_micros() as u64,
            "write-path validation (prepare_write)"
        );
        result
    }

    /// Write-path gate. `Ok(())` = proceed with the write; `Err` = reject
    /// (enforce mode with error-severity issues → `422` carrying the full
    /// OperationOutcome).
    ///
    /// A client-supplied body goes through [`Self::prepare_write`] instead;
    /// this is called directly only for content the server already cleaned,
    /// such as a PATCH result.
    ///
    /// Issues that do not reject the write (`log` mode; the warnings of an
    /// `enforce` write that passes) are logged through the rate limiter of
    /// [`crate::validation_log`] and counted in
    /// `hfs_validation_log_issues_total`.
    pub async fn check_write(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &Value,
    ) -> Result<(), RestError> {
        let mut log = IssueBatch::default();
        let result = self
            .check_write_collect(tenant, version, resource_type, resource, &[], &mut log)
            .await;
        self.issue_log.record(log);
        result
    }

    /// [`Self::check_write`], with the issues to log added to `log`;
    /// `parse_issues` ([`PendingWrite::parse_issues`]) come first.
    async fn check_write_collect(
        &self,
        tenant: &str,
        version: FhirVersion,
        resource_type: &str,
        resource: &Value,
        parse_issues: &[ValidationError],
        log: &mut IssueBatch,
    ) -> Result<(), RestError> {
        // FHIR server manager: the endpoint's mode and required profiles.
        let endpoint = self.endpoint_override(version);
        let mode = endpoint.as_ref().map_or(self.mode, |e| e.mode);
        if mode == ValidationMode::Off {
            return Ok(());
        }
        let required: Vec<String> = endpoint
            .map(|e| {
                e.required_profiles
                    .into_iter()
                    .filter(|r| r.resource_type == resource_type)
                    .map(|r| r.profile)
                    .collect()
            })
            .unwrap_or_default();
        // The findings file (`HFS_VALIDATION_LOG_FILE`) names the profiles
        // the resource was checked against.
        let required_for_file = if self.issue_log.findings_enabled() {
            Some(required.clone())
        } else {
            None
        };
        let validated = self
            .validate_resource(version, resource, required, Some(tenant))
            .await;
        let issues = if parse_issues.is_empty() {
            validated
        } else {
            self.xml_parse_issues(parse_issues.to_vec())
                .into_iter()
                .chain(validated)
                .collect()
        };
        if issues.is_empty() {
            return Ok(());
        }
        let rejected = mode == ValidationMode::Enforce && has_errors(&issues);
        if let Some(required) = required_for_file {
            log.add_findings(
                !rejected,
                tenant,
                resource_type,
                resource,
                &required,
                &issues,
            );
        }
        match mode {
            ValidationMode::Off => Ok(()),
            ValidationMode::Log => {
                log.add_issues(IssueSource::LogMode, tenant, resource_type, &issues);
                Ok(())
            }
            ValidationMode::Enforce => {
                if rejected {
                    debug!(
                        tenant = %tenant,
                        resource_type = %resource_type,
                        issues = issues.len(),
                        "rejecting write: validation failed"
                    );
                    Err(RestError::ValidationFailed {
                        outcome: validation_outcome(&issues),
                    })
                } else {
                    // Warnings only: proceed, but leave a trace.
                    log.add_issues(IssueSource::EnforceWarning, tenant, resource_type, &issues);
                    Ok(())
                }
            }
        }
    }

    /// Fold a stored StructureDefinition into the tenant's profile registry
    /// (called after successful StructureDefinition writes). Conversion
    /// failures are logged, never fatal — the write itself already
    /// succeeded.
    ///
    /// Registration rules (#H4):
    /// - A canonical URL the embedded core pack already defines is **not**
    ///   registered unless `HFS_VALIDATION_SHADOW_CORE=true`: importing
    ///   `hl7.fhir.r4.core` must not replace the base types and core
    ///   profiles the validator shipped with.
    /// - Profiles and extensions (`derivation: constraint`) are indexed by
    ///   URL only. Nothing references a profile by *name*, while element
    ///   `type`s resolve base types by name — so a `name` alias would let
    ///   `rendering-xhtml` (`name: "xhtml"`) shadow the primitive `xhtml`.
    /// - Other definitions (specializations, logical models) keep their
    ///   name alias unless that name is already a core type.
    ///
    /// Returns `true` when the definition ended up in the registry.
    pub fn upsert_stored_profile(&self, tenant: &str, version: FhirVersion, sd: &Value) -> bool {
        if self.tenant_profiles.is_none() {
            return false;
        }
        let schema = prepare_stored_profile(self.shadow_core, tenant, version, sd);
        let registered = match &schema {
            Some(schema) => self.install_profile(tenant, version, schema.clone()),
            None => false,
        };
        // Index it for the compiled-profile cache. The body handed to the
        // write path carries no server `meta`, so the stamp has no version:
        // the next start re-reads this row once and records the real one.
        if let Some(stamp) = crate::validation_cache::RowStamp::of(sd) {
            let url = sd.get("url").and_then(Value::as_str).map(str::to_string);
            self.stored_index
                .lock()
                .expect("stored profile index lock")
                .put(crate::validation_cache::StoredProfile {
                    tenant: tenant.to_string(),
                    fhir_version: version,
                    stamp,
                    url,
                    schema: schema.filter(|_| registered),
                    seq: 0,
                    confirmed: true,
                    live: true,
                });
            self.cache_dirty.notify_one();
        }
        registered
    }

    /// `schema` with its unversioned binding value sets pinned to the
    /// versions its package context names (see [`crate::packages::pins`]).
    fn pin_bindings(
        &self,
        tenant: &str,
        schema: helios_fhir_validator::FhirSchema,
    ) -> helios_fhir_validator::FhirSchema {
        let Some(url) = schema.url.as_deref() else {
            return schema;
        };
        let pins = {
            let all = self.binding_pins.read().expect("binding pins lock");
            all.get(tenant).and_then(|t| {
                t.get(&crate::packages::pins::profile_key(
                    url,
                    schema.version.as_deref(),
                ))
                .or_else(|| t.get(url))
                .cloned()
            })
        };
        match pins {
            Some(pins) => helios_fhir_validator::schema::pin_binding_versions(&schema, &pins)
                .unwrap_or(schema),
            None => schema,
        }
    }

    /// Replace `tenant`'s binding version pins and re-register its stored
    /// profiles under them (after a package install or uninstall; at start
    /// the pins are set before the profiles are registered).
    pub fn set_binding_pins(&self, tenant: &str, pins: crate::packages::pins::ProfilePins) {
        // Called after every package install and uninstall: the terminology
        // server's content changed with it.
        if let Some(terminology) = &self.terminology {
            terminology.invalidate();
        }
        let changed = {
            let mut all = self.binding_pins.write().expect("binding pins lock");
            let new = Arc::new(pins);
            let changed = all.get(tenant).is_none_or(|old| **old != *new);
            all.insert(tenant.to_string(), new);
            changed
        };
        if changed {
            self.reapply_binding_pins(tenant);
        }
    }

    /// Re-register `tenant`'s stored profiles under the current pins.
    pub fn reapply_binding_pins(&self, tenant: &str) {
        let mut entries: Vec<(u64, FhirVersion, helios_fhir_validator::FhirSchema)> = self
            .stored_index
            .lock()
            .expect("stored profile index lock")
            .entries
            .values()
            .filter(|p| p.tenant == tenant)
            .filter_map(|p| p.schema.clone().map(|s| (p.seq, p.fhir_version, s)))
            .collect();
        entries.sort_by_key(|(seq, _, _)| *seq);
        let n = entries.len();
        for (_, version, schema) in entries {
            self.install_profile(tenant, version, schema);
        }
        debug!(tenant = %tenant, profiles = n, "binding version pins updated; stored profiles re-registered");
    }

    /// Insert a converted stored definition into the tenant registry under
    /// the registration rules of [`Self::upsert_stored_profile`]. Returns
    /// `false` when the schema has no URL.
    fn install_profile(
        &self,
        tenant: &str,
        version: FhirVersion,
        schema: helios_fhir_validator::FhirSchema,
    ) -> bool {
        let Some(registries) = &self.tenant_profiles else {
            return false;
        };
        let schema = self.pin_bindings(tenant, schema);
        let core = helios_fhir_validator::packs::core_registry(version);
        let url = schema.url.clone();
        let is_constraint = schema.derivation.as_deref() == Some("constraint")
            || schema.kind.as_deref() == Some(helios_fhir_validator::schema::kind::EXTENSION);
        let name_is_core_type = schema
            .name
            .as_deref()
            .is_some_and(|name| core.resolve(name).is_some());
        let registry = registries
            .entry((tenant.to_string(), version))
            .or_insert_with(|| Arc::new(RwLock::new(SchemaRegistry::new())))
            .clone();
        let mut registry = registry.write().expect("tenant profile registry lock");
        let inserted = if is_constraint || name_is_core_type {
            if name_is_core_type && !is_constraint {
                warn!(
                    tenant = %tenant,
                    url = ?url,
                    name = ?schema.name,
                    "stored StructureDefinition is named like a core type; registered by url only"
                );
            }
            registry.insert_by_url(schema)
        } else {
            registry.insert(schema)
        };
        if inserted {
            debug!(tenant = %tenant, url = ?url, "tenant profile registered");
        } else {
            warn!(tenant = %tenant, "stored StructureDefinition has no url; not registered");
        }
        inserted
    }

    /// Drop a stored StructureDefinition from the tenant's profile registry
    /// (called after a successful StructureDefinition delete). Returns `true`
    /// if a definition under `url` was registered.
    pub fn remove_stored_profile(&self, tenant: &str, version: FhirVersion, url: &str) -> bool {
        let Some(registries) = &self.tenant_profiles else {
            return false;
        };
        // `url` may carry `|version` (one release of several); the index
        // keys stored profiles by bare canonical.
        let reference = url;
        let url = url.split('|').next().unwrap_or(url);
        {
            let mut index = self.stored_index.lock().expect("stored profile index lock");
            let before = index.entries.len();
            index.entries.retain(|(t, _), p| {
                !(t == tenant && p.fhir_version == version && p.url.as_deref() == Some(url))
            });
            if index.entries.len() != before {
                self.cache_dirty.notify_one();
            }
        }
        let Some(registry) = registries.get(&(tenant.to_string(), version)) else {
            return false;
        };
        let removed = registry
            .write()
            .expect("tenant profile registry lock")
            .remove(reference);
        if removed {
            debug!(tenant = %tenant, url = %url, "tenant profile unregistered");
        }
        removed
    }

    /// Keep the validation registries current after a successful write of
    /// `resource`: a StructureDefinition goes into the tenant's profile
    /// registry, an ImplementationGuide's `global` profiles into its global
    /// profile list. Any other resource type is ignored.
    pub fn record_stored_resource(&self, tenant: &str, version: FhirVersion, resource: &Value) {
        match resource.get("resourceType").and_then(Value::as_str) {
            Some("StructureDefinition") => {
                self.upsert_stored_profile(tenant, version, resource);
            }
            Some("ImplementationGuide") => {
                self.upsert_implementation_guide(tenant, version, resource);
            }
            _ => {}
        }
    }

    /// Record the `global` profiles of a stored ImplementationGuide (replacing
    /// what an earlier version of the same logical id declared). Returns the
    /// number of global profiles now recorded for it.
    pub fn upsert_implementation_guide(
        &self,
        tenant: &str,
        version: FhirVersion,
        ig: &Value,
    ) -> usize {
        let Some(map) = &self.global_profiles else {
            return 0;
        };
        let Some(id) = ig.get("id").and_then(Value::as_str) else {
            return 0;
        };
        let globals = implementation_guide_globals(ig);
        let count = globals.len();
        let mut entry = map.entry((tenant.to_string(), version)).or_default();
        if globals.is_empty() {
            entry.remove(id);
        } else {
            debug!(tenant = %tenant, ig = %id, globals = count, "ImplementationGuide global profiles recorded");
            entry.insert(id.to_string(), globals);
        }
        count
    }

    /// Forget the `global` profiles of a deleted ImplementationGuide.
    pub fn remove_implementation_guide(&self, tenant: &str, version: FhirVersion, id: &str) {
        if let Some(map) = &self.global_profiles
            && let Some(mut entry) = map.get_mut(&(tenant.to_string(), version))
        {
            entry.remove(id);
        }
    }

    /// The `(resource type, profile)` pairs the tenant's stored
    /// ImplementationGuides declare global, deduplicated, in IG id order.
    pub fn global_profiles_for(
        &self,
        tenant: Option<&str>,
        version: FhirVersion,
    ) -> Vec<(String, String)> {
        let (Some(map), Some(tenant)) = (&self.global_profiles, tenant) else {
            return Vec::new();
        };
        let Some(entry) = map.get(&(tenant.to_string(), version)) else {
            return Vec::new();
        };
        let mut out: Vec<(String, String)> = Vec::new();
        for pair in entry.values().flatten() {
            if !out.contains(pair) {
                out.push(pair.clone());
            }
        }
        out
    }

    /// Re-applies one stored StructureDefinition after a write that another
    /// cluster instance (or any other writer) committed — the cluster change
    /// feed's consumer. `current` is the row as it is now (`None` when it was
    /// deleted). Idempotent: applying the same state twice changes nothing.
    ///
    /// Returns `true` when the registry changed.
    pub fn apply_profile_change(
        &self,
        tenant: &str,
        id: &str,
        current: Option<(FhirVersion, &Value)>,
    ) -> bool {
        if self.tenant_profiles.is_none() {
            return false;
        }
        let previous = self
            .stored_index
            .lock()
            .expect("stored profile index lock")
            .entries
            .get(&(tenant.to_string(), id.to_string()))
            .map(|p| (p.fhir_version, p.url.clone()));
        let mut changed = false;
        let new_url = current
            .as_ref()
            .and_then(|(_, sd)| sd.get("url").and_then(Value::as_str));
        if let Some((old_version, Some(old_url))) = &previous
            && (current.is_none() || new_url != Some(old_url.as_str()))
        {
            // Forget only this row (`remove_stored_profile` drops every row
            // under the canonical, which would lose a sibling release).
            self.stored_index
                .lock()
                .expect("stored profile index lock")
                .entries
                .remove(&(tenant.to_string(), id.to_string()));
            self.cache_dirty.notify_one();
            if let Some(registries) = &self.tenant_profiles
                && let Some(registry) = registries.get(&(tenant.to_string(), *old_version))
            {
                changed |= registry
                    .write()
                    .expect("tenant profile registry lock")
                    .remove(old_url);
            }
            // Another stored row may carry the same canonical (one release of
            // several): put it back now that this one is gone.
            let survivor = self
                .stored_index
                .lock()
                .expect("stored profile index lock")
                .entries
                .values()
                .filter(|p| {
                    p.tenant == tenant
                        && p.fhir_version == *old_version
                        && p.url.as_deref() == Some(old_url.as_str())
                })
                .max_by_key(|p| p.seq)
                .and_then(|p| p.schema.clone());
            if let Some(schema) = survivor {
                self.install_profile(tenant, *old_version, schema);
            }
        }
        if let Some((version, sd)) = current {
            changed |= self.upsert_stored_profile(tenant, version, sd);
        }
        changed
    }

    /// Announce that a startup rehydration pass is about to run. Until
    /// [`Self::rehydrate_stored_profiles`] has registered the stored
    /// profiles (from the compiled-profile cache when there is one, else
    /// from storage), a validation that needs a definition the registries
    /// cannot resolve yet waits for it (at most
    /// `HFS_VALIDATION_REHYDRATE_WAIT_MS`) instead of answering from a
    /// half-filled registry: a `$validate` right after a restart would
    /// otherwise report the profile as not found, and an enforce-mode
    /// write claiming a stored profile would be accepted unchecked.
    /// Validations that resolve everything they need never wait.
    pub fn begin_rehydration(&self) {
        if self.tenant_profiles.is_some() {
            self.rehydrating.send_replace(true);
        }
    }

    /// Whether a startup rehydration pass is announced and not yet finished.
    pub fn is_rehydrating(&self) -> bool {
        *self.rehydrating.borrow()
    }

    async fn await_rehydration(&self) {
        if !self.is_rehydrating() {
            return;
        }
        let mut rx = self.rehydrating.subscribe();
        if tokio::time::timeout(self.rehydrate_wait, rx.wait_for(|busy| !*busy))
            .await
            .is_err()
        {
            warn!(
                wait_ms = self.rehydrate_wait.as_millis() as u64,
                "profile rehydration still running; validating against the profiles registered so far"
            );
        }
    }

    /// Whether stored StructureDefinitions feed profile registries at all
    /// (`HFS_VALIDATION_STORED_PROFILES`).
    pub fn stored_profiles_enabled(&self) -> bool {
        self.tenant_profiles.is_some()
    }

    /// Replay every stored StructureDefinition into the profile registries
    /// — the startup mirror of the write-handler path. Before this existed
    /// the registries were in-memory only, so every restart silently
    /// forgot every uploaded profile until it was re-written.
    ///
    /// With a compiled-profile cache ([`crate::validation_cache`]) the
    /// cached schemas are registered first and validation stops waiting;
    /// the storage scan then only converts rows whose `meta.versionId` /
    /// `meta.lastUpdated` changed, and drops cached rows that are gone.
    ///
    /// Pages through storage with [`ExportDataProvider::fetch_export_batch`]
    /// (the one enumeration primitive every backend implements, deleted
    /// resources already filtered out) for the default tenant plus every
    /// registered tenant, then reads the changed rows back through
    /// [`ResourceStorage::read_batch`] so each definition is registered
    /// under the FHIR version it was stored with — exactly as the write path
    /// did. Conversion runs on blocking threads, in parallel.
    ///
    /// Errors are absorbed and counted, never propagated: one tenant's
    /// storage failure must not stop the others, one malformed
    /// StructureDefinition must not stop the scan.
    pub async fn rehydrate_stored_profiles<S>(
        &self,
        storage: &S,
        default_tenant: &str,
        batch_size: u32,
    ) -> ProfileRehydrationReport
    where
        S: ResourceStorage + ExportDataProvider + ?Sized,
    {
        let started = Instant::now();
        let mut report = ProfileRehydrationReport::default();
        if self.tenant_profiles.is_none() {
            debug!("stored profiles disabled; skipping profile rehydration");
            self.rehydrating.send_replace(false);
            return report;
        }
        // Released however the pass ends, so a waiting request never hangs
        // on a pass that panicked or returned early.
        struct Done<'a>(&'a tokio::sync::watch::Sender<bool>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.send_replace(false);
            }
        }
        let _done = Done(&self.rehydrating);
        let batch_size = batch_size.max(1);

        self.load_profile_cache(&mut report).await;
        if report.cached > 0 {
            report.ready_after = started.elapsed();
            self.rehydrating.send_replace(false);
        }

        let mut tenants: BTreeSet<String> = BTreeSet::new();
        tenants.insert(default_tenant.to_string());
        if storage.supports_tenant_registry() {
            match storage.list_tenants().await {
                Ok(records) => tenants.extend(records.into_iter().map(|r| r.id)),
                Err(e) => {
                    warn!(error = %e, "listing tenants for profile rehydration failed; default tenant only");
                    report.storage_errors += 1;
                }
            }
        }
        report.tenants = tenants.len();

        for tenant_id in &tenants {
            self.rehydrate_tenant_profiles(storage, tenant_id, batch_size, &mut report)
                .await;
            self.rehydrate_tenant_globals(storage, tenant_id, batch_size, &mut report)
                .await;
        }
        // Rows that are gone are only known for certain after a clean scan.
        if report.storage_errors == 0 {
            self.prune_unconfirmed_profiles(&mut report);
        }
        if report.cached == 0 {
            report.ready_after = started.elapsed();
        }
        self.rehydrating.send_replace(false);
        // A warm start that found nothing to change leaves the file as is.
        if report.cached == 0 || report.converted > 0 || report.removed > 0 {
            self.save_profile_cache().await;
        }

        report.elapsed = started.elapsed();
        if report.storage_errors == 0 {
            info!(
                tenants = report.tenants,
                registered = report.registered,
                skipped = report.skipped,
                cached = report.cached,
                converted = report.converted,
                removed = report.removed,
                implementation_guides = report.implementation_guides,
                ready_ms = report.ready_after.as_millis() as u64,
                elapsed_ms = report.elapsed.as_millis() as u64,
                "stored StructureDefinitions rehydrated into the profile registry"
            );
        } else {
            warn!(
                tenants = report.tenants,
                registered = report.registered,
                skipped = report.skipped,
                cached = report.cached,
                converted = report.converted,
                storage_errors = report.storage_errors,
                elapsed_ms = report.elapsed.as_millis() as u64,
                "profile rehydration incomplete; some stored profiles may not resolve until re-written"
            );
        }
        report
    }

    /// Register the compiled-profile cache's entries (warm start).
    async fn load_profile_cache(&self, report: &mut ProfileRehydrationReport) {
        let Some(cache) = self.profile_cache.clone() else {
            return;
        };
        let started = Instant::now();
        let entries = match tokio::task::spawn_blocking(move || cache.load()).await {
            Ok(Ok(Some(entries))) => entries,
            Ok(Ok(None)) => {
                debug!("no compiled-profile cache for this build; converting every stored profile");
                return;
            }
            Ok(Err(e)) => {
                warn!(error = %e, "compiled-profile cache unreadable; converting every stored profile");
                return;
            }
            Err(e) => {
                warn!(error = %e, "loading the compiled-profile cache failed");
                return;
            }
        };
        for mut entry in entries {
            let key = (entry.tenant.clone(), entry.stamp.id.clone());
            if self
                .stored_index
                .lock()
                .expect("stored profile index lock")
                .entries
                .get(&key)
                .is_some_and(|e| e.live)
            {
                continue; // written since this process started: newer
            }
            if let Some(schema) = entry.schema.clone() {
                self.install_profile(&entry.tenant, entry.fhir_version, schema);
            }
            entry.confirmed = false;
            entry.live = false;
            self.stored_index
                .lock()
                .expect("stored profile index lock")
                .put(entry);
            report.cached += 1;
        }
        info!(
            cached = report.cached,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "compiled-profile cache loaded; validation no longer waits for rehydration"
        );
    }

    /// Drop cached entries the storage scan did not see (deleted while the
    /// server was down), re-registering any other row that shares the URL.
    fn prune_unconfirmed_profiles(&self, report: &mut ProfileRehydrationReport) {
        let stale: Vec<crate::validation_cache::StoredProfile> = {
            let mut index = self.stored_index.lock().expect("stored profile index lock");
            let keys: Vec<(String, String)> = index
                .entries
                .iter()
                .filter(|(_, p)| !p.confirmed && !p.live)
                .map(|(k, _)| k.clone())
                .collect();
            keys.iter()
                .filter_map(|k| index.entries.remove(k))
                .collect()
        };
        for gone in stale {
            report.removed += 1;
            let Some(url) = gone.url.as_deref() else {
                continue;
            };
            if gone.schema.is_some()
                && let Some(registries) = &self.tenant_profiles
                && let Some(registry) = registries.get(&(gone.tenant.clone(), gone.fhir_version))
            {
                registry
                    .write()
                    .expect("tenant profile registry lock")
                    .remove(url);
            }
            let survivor = self
                .stored_index
                .lock()
                .expect("stored profile index lock")
                .entries
                .values()
                .filter(|p| {
                    p.tenant == gone.tenant
                        && p.fhir_version == gone.fhir_version
                        && p.url.as_deref() == Some(url)
                })
                .max_by_key(|p| p.seq)
                .and_then(|p| p.schema.clone());
            if let Some(schema) = survivor {
                self.install_profile(&gone.tenant, gone.fhir_version, schema);
            }
        }
        if report.removed > 0 {
            debug!(
                removed = report.removed,
                "dropped cached profiles no longer in storage"
            );
        }
    }

    /// Write the compiled-profile cache (no-op without one).
    pub async fn save_profile_cache(&self) {
        let Some(cache) = self.profile_cache.clone() else {
            return;
        };
        let entries = self
            .stored_index
            .lock()
            .expect("stored profile index lock")
            .ordered();
        let started = Instant::now();
        match tokio::task::spawn_blocking(move || cache.save(entries)).await {
            Ok(Ok(count)) => debug!(
                entries = count,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "compiled-profile cache written"
            ),
            Ok(Err(e)) => warn!(error = %e, "writing the compiled-profile cache failed"),
            Err(e) => warn!(error = %e, "writing the compiled-profile cache failed"),
        }
    }

    /// Keep the compiled-profile cache current after StructureDefinition
    /// writes: rewritten at most every few seconds while writes continue
    /// (an IG install), never during a rehydration pass (which writes it
    /// when done).
    pub fn spawn_profile_cache_writer(self: &Arc<Self>) {
        if self.profile_cache.is_none() {
            return;
        }
        // The service lives as long as the server; the task with it.
        let svc = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                svc.cache_dirty.notified().await;
                tokio::time::sleep(Duration::from_secs(10)).await;
                if !svc.is_rehydrating() {
                    svc.save_profile_cache().await;
                }
            }
        });
    }

    async fn rehydrate_tenant_profiles<S>(
        &self,
        storage: &S,
        tenant_id: &str,
        batch_size: u32,
        report: &mut ProfileRehydrationReport,
    ) where
        S: ResourceStorage + ExportDataProvider + ?Sized,
    {
        use crate::validation_cache::{RowStamp, StoredProfile};
        const TYPE: &str = "StructureDefinition";

        let tenant = TenantContext::new(TenantId::new(tenant_id), TenantPermissions::full_access());
        let mut request = ExportRequest::system();
        request.resource_types = vec![TYPE.to_string()];
        request.batch_size = batch_size;

        let mut cursor: Option<String> = None;
        for page in 0.. {
            if page >= MAX_REHYDRATION_PAGES {
                warn!(tenant = %tenant_id, pages = page, "stopping profile rehydration at the page backstop");
                report.storage_errors += 1;
                return;
            }
            let batch = match storage
                .fetch_export_batch(&tenant, &request, TYPE, cursor.as_deref(), batch_size)
                .await
            {
                Ok(batch) => batch,
                Err(e) => {
                    warn!(tenant = %tenant_id, error = %e, "paging stored StructureDefinitions failed");
                    report.storage_errors += 1;
                    return;
                }
            };
            // Rows whose cached entry is still current are kept as they are.
            let mut changed: std::collections::HashMap<String, RowStamp> =
                std::collections::HashMap::new();
            {
                let mut index = self.stored_index.lock().expect("stored profile index lock");
                for stamp in batch.lines.iter().filter_map(|l| RowStamp::of_line(l)) {
                    match index
                        .entries
                        .get_mut(&(tenant_id.to_string(), stamp.id.clone()))
                    {
                        Some(entry)
                            if entry.live
                                || (entry.stamp == stamp && stamp.version_id.is_some()) =>
                        {
                            entry.confirmed = true;
                            if entry.schema.is_some() {
                                report.registered += 1;
                            } else {
                                report.skipped += 1;
                            }
                        }
                        _ => {
                            changed.insert(stamp.id.clone(), stamp);
                        }
                    }
                }
            }
            if !changed.is_empty() {
                let id_refs: Vec<&str> = changed.keys().map(String::as_str).collect();
                match storage.read_batch(&tenant, TYPE, &id_refs).await {
                    Ok(stored) => {
                        let items: Vec<(FhirVersion, Value)> = stored
                            .into_iter()
                            .map(|sd| (sd.fhir_version(), sd.into_content()))
                            .collect();
                        let shadow_core = self.shadow_core;
                        let owner = tenant_id.to_string();
                        let converted = match tokio::task::spawn_blocking(move || {
                            prepare_stored_profiles(shadow_core, &owner, items)
                        })
                        .await
                        {
                            Ok(converted) => converted,
                            Err(e) => {
                                warn!(tenant = %tenant_id, error = %e, "converting stored StructureDefinitions failed");
                                report.storage_errors += 1;
                                return;
                            }
                        };
                        for (version, content, schema) in converted {
                            report.converted += 1;
                            let Some(id) = content.get("id").and_then(Value::as_str) else {
                                report.skipped += 1;
                                continue;
                            };
                            let key = (tenant_id.to_string(), id.to_string());
                            if self
                                .stored_index
                                .lock()
                                .expect("stored profile index lock")
                                .entries
                                .get(&key)
                                .is_some_and(|e| e.live)
                            {
                                report.registered += 1;
                                continue; // a live write already registered a newer one
                            }
                            let registered = match &schema {
                                Some(schema) => {
                                    self.install_profile(tenant_id, version, schema.clone())
                                }
                                None => false,
                            };
                            if registered {
                                report.registered += 1;
                            } else {
                                report.skipped += 1;
                            }
                            let stamp = changed
                                .remove(id)
                                .or_else(|| RowStamp::of(&content))
                                .expect("row has an id");
                            self.stored_index
                                .lock()
                                .expect("stored profile index lock")
                                .put(StoredProfile {
                                    tenant: tenant_id.to_string(),
                                    fhir_version: version,
                                    stamp,
                                    url: content
                                        .get("url")
                                        .and_then(Value::as_str)
                                        .map(str::to_string),
                                    schema: schema.filter(|_| registered),
                                    seq: 0,
                                    confirmed: true,
                                    live: false,
                                });
                        }
                    }
                    Err(e) => {
                        warn!(tenant = %tenant_id, error = %e, "reading stored StructureDefinitions failed");
                        report.storage_errors += 1;
                        return;
                    }
                }
            }
            match batch.next_cursor {
                Some(next) if !batch.is_last => cursor = Some(next),
                _ => return,
            }
        }
    }

    /// Read the tenant's stored ImplementationGuides and record their
    /// `global` profiles (a handful of rows, read in full every start).
    async fn rehydrate_tenant_globals<S>(
        &self,
        storage: &S,
        tenant_id: &str,
        batch_size: u32,
        report: &mut ProfileRehydrationReport,
    ) where
        S: ResourceStorage + ExportDataProvider + ?Sized,
    {
        const TYPE: &str = "ImplementationGuide";
        if self.global_profiles.is_none() {
            return;
        }
        let tenant = TenantContext::new(TenantId::new(tenant_id), TenantPermissions::full_access());
        let mut request = ExportRequest::system();
        request.resource_types = vec![TYPE.to_string()];
        request.batch_size = batch_size;
        let mut cursor: Option<String> = None;
        for page in 0.. {
            if page >= MAX_REHYDRATION_PAGES {
                report.storage_errors += 1;
                return;
            }
            let batch = match storage
                .fetch_export_batch(&tenant, &request, TYPE, cursor.as_deref(), batch_size)
                .await
            {
                Ok(batch) => batch,
                Err(e) => {
                    warn!(tenant = %tenant_id, error = %e, "paging stored ImplementationGuides failed");
                    report.storage_errors += 1;
                    return;
                }
            };
            // Only IGs that declare `global` need their FHIR version, which
            // the export line does not carry: read those rows.
            let ids: Vec<String> = batch
                .lines
                .iter()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|ig| !implementation_guide_globals(ig).is_empty())
                .filter_map(|ig| ig.get("id").and_then(Value::as_str).map(str::to_string))
                .collect();
            if !ids.is_empty() {
                let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
                match storage.read_batch(&tenant, TYPE, &id_refs).await {
                    Ok(stored) => {
                        for ig in stored {
                            if self.upsert_implementation_guide(
                                tenant_id,
                                ig.fhir_version(),
                                ig.content(),
                            ) > 0
                            {
                                report.implementation_guides += 1;
                            }
                        }
                    }
                    Err(e) => {
                        warn!(tenant = %tenant_id, error = %e, "reading stored ImplementationGuides failed");
                        report.storage_errors += 1;
                        return;
                    }
                }
            }
            match batch.next_cursor {
                Some(next) if !batch.is_last => cursor = Some(next),
                _ => return,
            }
        }
    }

    fn tenant_overlay(
        &self,
        tenant: Option<&str>,
        version: FhirVersion,
    ) -> Option<Arc<dyn SchemaResolver>> {
        let registries = self.tenant_profiles.as_ref()?;
        let tenant = tenant?;
        let registry = registries.get(&(tenant.to_string(), version))?.clone();
        Some(Arc::new(LockedRegistryResolver(registry)))
    }
}

/// Every live validation service of this process (one per endpoint with the
/// FHIR server manager), so a UI can follow the same stored profiles writes
/// are validated against without holding a request's state.
static SHARED_SERVICES: std::sync::Mutex<Vec<std::sync::Weak<ValidationService>>> =
    std::sync::Mutex::new(Vec::new());

/// Registers `service` for [`stored_profile_resolver`]. `build_app` calls it
/// for every application state it builds.
pub fn register_shared(service: &Arc<ValidationService>) {
    let mut services = SHARED_SERVICES.lock().unwrap_or_else(|e| e.into_inner());
    services.retain(|weak| weak.strong_count() > 0);
    if !services
        .iter()
        .any(|weak| std::ptr::eq(weak.as_ptr(), Arc::as_ptr(service)))
    {
        services.push(Arc::downgrade(service));
    }
}

/// The stored StructureDefinitions (and loaded packages) of `tenant` for
/// `version`, as the validator layers them over the core pack — the resolver
/// the resource editor walks a `meta.profile` with. `None` when no
/// registered service holds profiles for that tenant.
pub fn stored_profile_resolver(
    tenant: Option<&str>,
    version: FhirVersion,
) -> Option<Arc<dyn SchemaResolver>> {
    let services: Vec<Arc<ValidationService>> = SHARED_SERVICES
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(std::sync::Weak::upgrade)
        .collect();
    services
        .iter()
        .find_map(|service| service.tenant_overlay(tenant, version))
}

/// Resolver adapter over a shared, mutable registry.
struct LockedRegistryResolver(Arc<RwLock<SchemaRegistry>>);

impl SchemaResolver for LockedRegistryResolver {
    fn resolve(&self, reference: &str) -> Option<Arc<helios_fhir_validator::FhirSchema>> {
        self.0
            .read()
            .expect("tenant profile registry lock")
            .resolve(reference)
    }
}

/// Resolver adapter that notes whether any lookup came back empty — how a
/// validation running during a cold rehydration learns that it needed a
/// definition the registries do not have yet.
struct MissRecorder {
    inner: Arc<dyn SchemaResolver>,
    missed: Arc<std::sync::atomic::AtomicBool>,
}

impl SchemaResolver for MissRecorder {
    fn resolve(&self, reference: &str) -> Option<Arc<helios_fhir_validator::FhirSchema>> {
        let found = self.inner.resolve(reference);
        if found.is_none() {
            self.missed
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        found
    }
}

/// The pure half of registering a stored StructureDefinition: the
/// core-canonical check and the conversion. `None` = not registered.
fn prepare_stored_profile(
    shadow_core: bool,
    tenant: &str,
    version: FhirVersion,
    sd: &Value,
) -> Option<helios_fhir_validator::FhirSchema> {
    let url = sd.get("url").and_then(Value::as_str);
    if !shadow_core
        && let Some(url) = url
        && helios_fhir_validator::packs::core_registry(version)
            .resolve(url)
            .is_some()
    {
        debug!(
            tenant = %tenant,
            url = %url,
            "stored StructureDefinition matches an embedded core definition; not registered \
             (set HFS_VALIDATION_SHADOW_CORE=true to override core definitions)"
        );
        return None;
    }
    match helios_fhir_validator::converter::convert(sd) {
        Ok(conversion) => {
            for w in &conversion.warnings {
                warn!(tenant = %tenant, "profile conversion warning: {w}");
            }
            Some(conversion.schema)
        }
        Err(e) => {
            warn!(tenant = %tenant, "stored StructureDefinition failed to convert: {e}");
            None
        }
    }
}

/// [`prepare_stored_profile`] over a page of rows, spread across threads
/// (blocking context). Output order follows input order.
fn prepare_stored_profiles(
    shadow_core: bool,
    tenant: &str,
    items: Vec<(FhirVersion, Value)>,
) -> Vec<(
    FhirVersion,
    Value,
    Option<helios_fhir_validator::FhirSchema>,
)> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 16)
        .min(items.len().max(1));
    if threads <= 1 {
        return items
            .into_iter()
            .map(|(v, sd)| {
                let schema = prepare_stored_profile(shadow_core, tenant, v, &sd);
                (v, sd, schema)
            })
            .collect();
    }
    let chunk = items.len().div_ceil(threads);
    let mut chunks: Vec<Vec<(FhirVersion, Value)>> = Vec::with_capacity(threads);
    let mut rest = items;
    while !rest.is_empty() {
        let tail = rest.split_off(chunk.min(rest.len()));
        chunks.push(rest);
        rest = tail;
    }
    std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|part| {
                scope.spawn(move || {
                    part.into_iter()
                        .map(|(v, sd)| {
                            let schema = prepare_stored_profile(shadow_core, tenant, v, &sd);
                            (v, sd, schema)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("profile conversion thread"))
            .collect()
    })
}

// ---------------------------------------------------------------------
// Remote terminology provider
// ---------------------------------------------------------------------

/// `TerminologyProvider` backed by a FHIR terminology server's
/// `ValueSet/$validate-code`, with a small in-memory TTL cache (neither the
/// fhirpath nor the search terminology clients cache).
pub struct RemoteTerminologyProvider {
    /// The terminology server's base URL, or a label for the embedded service.
    base_url: String,
    /// The server's terminology service (embedded in-process, or remote).
    service: Arc<dyn helios_terminology::TerminologyService>,
    /// Its change feed (embedded): every cached answer is dropped as soon
    /// as the terminology changes, here or on another instance (design §4.5).
    changes: Option<std::sync::Mutex<tokio::sync::watch::Receiver<u64>>>,
    /// The per-check timeout; a batch of n checks gets n times it (capped
    /// at [`MAX_BATCH_TIMEOUT`]).
    timeout: Duration,
    /// Check key (value set + coded value, or code system + coding) →
    /// verdict, cached for [`CACHE_TTL`].
    cache: DashMap<String, (TxVerdict, Instant)>,
    /// ValueSets the server answered "not found" for, cached for
    /// [`UNKNOWN_VALUE_SET_TTL`] so one missing IG value set costs one
    /// round-trip per TTL instead of one per coded element.
    unknown_value_sets: DashMap<String, Instant>,
    /// Code system url → what the server holds for it: (no content to
    /// check codes against — absent, or only `content: not-present` stubs;
    /// a `complete` version).
    contentless_systems: DashMap<String, ((bool, bool), Instant)>,
    /// ValueSet canonical → its `compose` (`Value::Null` when the server
    /// does not return one).
    value_set_composes: DashMap<String, (Value, Instant)>,
    /// Check key → "cannot be checked" message (a negative answer over a
    /// code system without content), cached like verdicts so a resource
    /// using such a system does not cost a round trip on every validation.
    unverifiable: DashMap<String, (String, Instant)>,
}

/// Upper bound on the entries of each answer cache (design §8.2 measure 4).
/// A full cache drops its expired entries, then (still full) everything:
/// cheap, and a terminology server answers a refill quickly.
pub const CACHE_MAX_ENTRIES: usize = 50_000;

/// Make room in `map` before an insert (see [`CACHE_MAX_ENTRIES`]).
fn make_room<V>(map: &DashMap<String, V>, fresh: impl Fn(&V) -> bool) {
    if map.len() < CACHE_MAX_ENTRIES {
        return;
    }
    map.retain(|_, v| fresh(v));
    if map.len() >= CACHE_MAX_ENTRIES {
        map.clear();
    }
}

/// The ServiceTerminologyProvider name for the provider over the
/// [`helios_terminology::TerminologyService`] (design §4.3): the same type,
/// which serves the embedded service and remote servers alike.
pub type ServiceTerminologyProvider = RemoteTerminologyProvider;

/// How long `$validate-code` verdicts are cached.
const CACHE_TTL: Duration = Duration::from_secs(300);

/// An HTTP status that may clear on retry: a timeout, rate limit or
/// server-side failure.
fn transient(status: u16) -> bool {
    status == 408 || status == 429 || status >= 500
}

/// A refusal that means the request never reached a terminology service
/// willing to answer it: the server's Host allow-list (`421 Misdirected
/// Request`, e.g. `HTS_ALLOWED_HOSTS` without the name HFS calls it by) or
/// its credentials check (`401`, `407`). Like a transient failure it is
/// nothing known about any code, and nothing to remember.
fn misdirected(status: u16) -> bool {
    matches!(status, 401 | 407 | 421)
}

/// Whether `body` is a FHIR resource (an OperationOutcome, Parameters ...):
/// an answer of the terminology server itself rather than of whatever sits
/// at the address (a proxy's or router's bare `404`).
fn fhir_body(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .is_ok_and(|v| v.get("resourceType").and_then(Value::as_str).is_some())
}

/// A non-2xx answer to a `$validate-code` call that is no answer about the
/// code: [`misdirected`], a `403` (the operation itself is off limits), or a
/// `404` / `405` without a FHIR body (no terminology endpoint at this
/// address). An outage under `HFS_VALIDATION_TERMINOLOGY_FAIL`, never a
/// verdict, never cached.
fn endpoint_failure(status: u16, body: &str) -> bool {
    misdirected(status) || status == 403 || (matches!(status, 404 | 405) && !fhir_body(body))
}

/// What an operator should check after an [`endpoint_failure`].
fn endpoint_failure_hint(status: u16) -> &'static str {
    match status {
        421 => {
            "the terminology server does not answer to the host name it is called by: \
             add that name (the host of HFS_TERMINOLOGY_SERVER, e.g. `hts`) to its Host \
             allow-list (HTS_ALLOWED_HOSTS)"
        }
        401 | 407 => {
            "the terminology server refused the credentials: check HFS_TERMINOLOGY_SERVER_TOKEN"
        }
        403 => {
            "the terminology server refused access: check HFS_TERMINOLOGY_SERVER_TOKEN and \
             its access policy"
        }
        _ => "no terminology endpoint at this address: check HFS_TERMINOLOGY_SERVER",
    }
}

/// Code systems defined by a grammar (UCUM, media types, language tags): a
/// terminology server judges their codes by form, whatever CodeSystem
/// resource (often a `content: not-present` stub) it holds.
fn grammar_system(system: &str) -> bool {
    matches!(
        system,
        "http://unitsofmeasure.org" | "urn:ietf:bcp:13" | "urn:ietf:bcp:47"
    )
}

/// A code-system or value-set lookup behind a negative `$validate-code`
/// failed, so whether that "no" is real is not known.
#[derive(Debug)]
struct ProbeFailed;
/// How long a "ValueSet not found" answer is remembered.
const UNKNOWN_VALUE_SET_TTL: Duration = Duration::from_secs(60);

/// Splits a canonical `url|version` reference into its parts. HL7's own
/// StructureDefinitions bind to versioned canonicals
/// (`…/ValueSet/observation-status|4.0.1`); a server matching `url` literally
/// would never find them.
pub fn split_canonical(reference: &str) -> (&str, Option<&str>) {
    match reference.split_once('|') {
        Some((url, version)) if !version.is_empty() => (url, Some(version)),
        Some((url, _)) => (url, None),
        None => (reference, None),
    }
}

/// Checks per terminology batch request. A large Bundle's checks go out
/// in several batches, a few at a time, rather than one request the
/// server may not finish within the timeout.
const BATCH_CHUNK: usize = 25;
/// Batch requests in flight at once for one resource.
const BATCH_CONCURRENCY: usize = 2;
/// Single requests in flight at once when the server refuses batches.
const SINGLE_CONCURRENCY: usize = 8;
/// Upper bound of a batch request's timeout.
const MAX_BATCH_TIMEOUT: Duration = Duration::from_secs(60);

impl RemoteTerminologyProvider {
    /// `base_url` is the terminology server root (e.g. `http://hts:8090`).
    pub fn new(base_url: String, timeout: Duration) -> Self {
        let base_url = base_url.trim_end_matches('/').to_string();
        let service = crate::terminology::remote_service(&base_url, None);
        Self::from_service(base_url, service, timeout)
    }

    /// A provider over `service` (the server's embedded or remote
    /// terminology); `label` names it in messages.
    pub fn from_service(
        label: String,
        service: Arc<dyn helios_terminology::TerminologyService>,
        timeout: Duration,
    ) -> Self {
        let changes = service.changes().map(std::sync::Mutex::new);
        Self {
            base_url: label,
            timeout,
            service,
            changes,
            cache: DashMap::new(),
            unknown_value_sets: DashMap::new(),
            contentless_systems: DashMap::new(),
            value_set_composes: DashMap::new(),
            unverifiable: DashMap::new(),
        }
    }

    /// Run one request, retrying once when it never reached the server
    /// (a broken pooled connection). Not retried on a timeout — the server
    /// may still be working on it.
    async fn send(
        &self,
        request: helios_terminology::TxRequest,
    ) -> Result<helios_terminology::TxResponse, helios_terminology::TxError> {
        match self.service.call(request.clone()).await {
            Err(helios_terminology::TxError::Unavailable(e)) => {
                debug!(error = %redact_urls_in(&e), "terminology request failed before an answer; retrying once");
                self.service.call(request).await
            }
            other => other,
        }
    }

    /// Drop everything when the terminology changed since the last look.
    fn sync_changes(&self) {
        let Some(changes) = &self.changes else {
            return;
        };
        let mut rx = changes.lock().unwrap_or_else(|e| e.into_inner());
        if rx.has_changed().unwrap_or(false) {
            rx.borrow_and_update();
            drop(rx);
            self.clear_all();
        }
    }

    fn clear_all(&self) {
        self.cache.clear();
        self.unknown_value_sets.clear();
        self.contentless_systems.clear();
        self.value_set_composes.clear();
        self.unverifiable.clear();
    }

    /// Cached entries across the five answer caches (tests, metrics).
    pub fn cached_entries(&self) -> usize {
        self.cache.len()
            + self.unknown_value_sets.len()
            + self.contentless_systems.len()
            + self.value_set_composes.len()
            + self.unverifiable.len()
    }

    /// The code systems a coded value names (none for a bare `code`).
    fn coded_systems(coded: &CodedValue) -> Vec<String> {
        let system = |c: &Value| c.get("system").and_then(Value::as_str).map(str::to_string);
        match coded {
            CodedValue::Code(_) => Vec::new(),
            CodedValue::Coding(coding) => system(coding).into_iter().collect(),
            CodedValue::CodeableConcept(concept) => concept
                .get("coding")
                .and_then(Value::as_array)
                .map(|codings| codings.iter().filter_map(system).collect())
                .unwrap_or_default(),
        }
    }

    /// The canonical a `$validate-code` answer blames on an unknown code
    /// system (`x-caused-by-unknown-system` / `x-unknown-system`).
    fn caused_by_unknown_system(body: &Value) -> Option<String> {
        body.get("parameter")?.as_array()?.iter().find_map(|p| {
            let name = p.get("name")?.as_str()?;
            if name != "x-caused-by-unknown-system" && name != "x-unknown-system" {
                return None;
            }
            p.get("valueCanonical")
                .or_else(|| p.get("valueUri"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
    }

    /// Whether every CodeSystem the server holds for `system` is a
    /// `content: not-present` stub (or there is none). `None` when the server
    /// could not be asked — the caller then keeps the server's verdict.
    async fn system_has_no_content(&self, system: &str) -> Option<bool> {
        self.system_content(system)
            .await
            .map(|(contentless, _)| contentless)
    }

    /// Whether the server holds a `content: complete` version of `system`:
    /// only then does "unknown code" mean the code does not exist.
    async fn system_is_complete(&self, system: &str) -> Option<bool> {
        self.system_content(system)
            .await
            .map(|(_, complete)| complete)
    }

    /// `(contentless, complete)` for `system` (see `contentless_systems`).
    async fn system_content(&self, system: &str) -> Option<(bool, bool)> {
        // Code systems defined by a grammar (UCUM, media types, language
        // tags): the server judges a code by its form whatever its
        // CodeSystem resource says (the FHIR packages ship media types as a
        // `content: not-present` stub), so its "no" stands ("xml" is no
        // media type), as with tx.fhir.org and the HL7 validator.
        if grammar_system(system) {
            return Some((false, true));
        }
        if let Some(entry) = self.contentless_systems.get(system)
            && entry.1.elapsed() < CACHE_TTL
        {
            return Some(entry.0);
        }
        let response = self
            .send(
                helios_terminology::TxRequest::get("CodeSystem")
                    .with_query_param("url", system)
                    .with_query_param("_elements", "url,version,content")
                    .with_query_param("_count", "50")
                    .with_timeout(self.timeout),
            )
            .await
            .ok()?;
        if !response.is_success() {
            // A server that does not offer the search (404, 405, 403…)
            // gives a lasting "cannot say", as if the system had content
            // but was not complete; a transient failure, or a refusal of
            // the caller (421 Host allow-list, 401), gives nothing.
            return (!transient(response.status) && !misdirected(response.status))
                .then_some((false, false));
        }
        let bundle: Value = serde_json::from_slice(&response.body).ok()?;
        if bundle.get("resourceType").and_then(Value::as_str) != Some("Bundle") {
            return None;
        }
        // A searchset may omit `entry` when nothing matched: no CodeSystem.
        let entries = bundle
            .get("entry")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let content = |e: &Value| {
            e.pointer("/resource/content")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let contentless = entries
            .iter()
            .all(|e| content(e).as_deref() == Some("not-present"));
        let complete = entries
            .iter()
            .any(|e| content(e).as_deref() == Some("complete"));
        make_room(&self.contentless_systems, |v| v.1.elapsed() < CACHE_TTL);
        self.contentless_systems.insert(
            system.to_string(),
            ((contentless, complete), Instant::now()),
        );
        Some((contentless, complete))
    }

    /// Whether the server does not know code system `system` at all
    /// (`CodeSystem/$validate-code` for `code` answers UNKNOWN_CODESYSTEM).
    /// `None` when the server could not be asked.
    async fn system_unknown(&self, system: &str, code: &str) -> Option<bool> {
        let coding = json!({ "system": system, "code": code });
        let check = TxCheck::Coding(&coding);
        let key = Self::cache_key(&check, None);
        if let Some(Ok(cached)) = self.cached(&check, &key) {
            return Some(cached.unknown_system);
        }
        let (op, payload) = Self::request(&check, None);
        let response = self
            .send(
                helios_terminology::TxRequest::post_json(op.to_string(), &payload)
                    .with_timeout(self.timeout),
            )
            .await
            .ok()?;
        if !response.is_success() {
            // A refusal (4xx) is no "unknown system"; a transient failure,
            // or a refusal of the caller (421, 401), is nothing known.
            return (!transient(response.status) && !misdirected(response.status)).then_some(false);
        }
        let body: Value = serde_json::from_slice(&response.body).ok()?;
        let verdict = Self::read_verdict(&check, &body).ok()?;
        self.remember(key, verdict.clone());
        Some(verdict.unknown_system)
    }

    /// The `compose` of `value_set` (`url|version` honoured when the server
    /// returns several versions). `None` when the server could not be asked.
    async fn value_set_compose(&self, value_set: &str) -> Option<Value> {
        if let Some(entry) = self.value_set_composes.get(value_set)
            && entry.1.elapsed() < CACHE_TTL
        {
            return Some(entry.0.clone());
        }
        let (canonical, version) = split_canonical(value_set);
        let response = self
            .send(
                helios_terminology::TxRequest::get("ValueSet")
                    .with_query_param("url", canonical)
                    .with_query_param("_count", "50")
                    .with_timeout(self.timeout),
            )
            .await
            .ok()?;
        if !response.is_success() {
            // No search here (a lasting answer: no compose to go by), or a
            // transient failure or refusal of the caller (nothing known).
            return (!transient(response.status) && !misdirected(response.status))
                .then_some(Value::Null);
        }
        let bundle: Value = serde_json::from_slice(&response.body).ok()?;
        let entries = bundle.get("entry").and_then(Value::as_array)?;
        let pick = entries
            .iter()
            .find(|e| {
                version.is_some()
                    && e.pointer("/resource/version").and_then(Value::as_str) == version
            })
            .or_else(|| entries.first());
        let compose = pick
            .and_then(|e| e.pointer("/resource/compose"))
            .cloned()
            .unwrap_or(Value::Null);
        make_room(&self.value_set_composes, |v| v.1.elapsed() < CACHE_TTL);
        self.value_set_composes
            .insert(value_set.to_string(), (compose.clone(), Instant::now()));
        Some(compose)
    }

    /// After a negative `$validate-code`: the code system to blame when the
    /// "not in the value set" answer only reflects that the server cannot
    /// check the code at all — the server said so (`x-caused-by-unknown-system`),
    /// or every code system of the coded value has no content on the server
    /// while the value set takes that system wholesale or by filter (an
    /// enumerated `include.concept` list is still a real membership answer).
    /// A bare `code` names no system, so there the systems the value set
    /// takes wholesale are the ones that count: one without content on the
    /// server leaves membership open.
    async fn unverifiable_system(
        &self,
        value_set: &str,
        coded: &CodedValue,
        body: &Value,
    ) -> Result<Option<String>, ProbeFailed> {
        if let Some(system) = Self::caused_by_unknown_system(body) {
            // An unknown code system the value set does not draw on makes
            // the code plainly not a member (as the HL7 validator says);
            // only one the value set includes leaves membership open.
            let named_only = body
                .get("parameter")
                .and_then(Value::as_array)
                .is_some_and(|ps| {
                    !ps.iter().any(|p| {
                        p.get("name").and_then(Value::as_str) == Some("x-caused-by-unknown-system")
                    })
                });
            if named_only
                && let Some(compose) = self.value_set_compose(value_set).await
                && let Some(includes) = compose.get("include").and_then(Value::as_array)
                && !includes.iter().any(|inc| {
                    inc.get("system").and_then(Value::as_str) == Some(system.as_str())
                        || inc.get("valueSet").is_some()
                })
            {
                return Ok(None);
            }
            return Ok(Some(system));
        }
        let systems = Self::coded_systems(coded);
        if systems.is_empty() {
            // A bare `code` (`Money.currency`, bound to `currencies`) names
            // no system: the server infers it from the value set. When the
            // value set takes a code system wholesale (or by filter) and the
            // server has no content for it — ISO 4217 is in no FHIR package —
            // the inference finds nothing and the answer is `false` for
            // every code, `USD` included. That is "cannot check" too.
            if !matches!(coded, CodedValue::Code(_)) {
                return Ok(None);
            }
            let compose = self.value_set_compose(value_set).await.ok_or(ProbeFailed)?;
            let Some(includes) = compose.get("include").and_then(Value::as_array) else {
                return Ok(None);
            };
            for include in includes {
                let Some(system) = include.get("system").and_then(Value::as_str) else {
                    continue;
                };
                let enumerated = include
                    .get("concept")
                    .and_then(Value::as_array)
                    .is_some_and(|c| !c.is_empty());
                if enumerated {
                    continue;
                }
                if grammar_system(system) {
                    // Taken on trust above (judged by its grammar), unless
                    // the server says it does not know the system at all:
                    // then its "no" for every language tag is no answer.
                    if let CodedValue::Code(code) = coded
                        && self.system_unknown(system, code).await.ok_or(ProbeFailed)?
                    {
                        return Ok(Some(system.to_string()));
                    }
                    continue;
                }
                if self
                    .system_has_no_content(system)
                    .await
                    .ok_or(ProbeFailed)?
                {
                    return Ok(Some(system.to_string()));
                }
            }
            return Ok(None);
        }
        // A Coding of a grammar system the server does not know at all,
        // which the value set takes wholesale.
        if let CodedValue::Coding(coding) = coded
            && let (Some(system), Some(code)) = (
                coding.get("system").and_then(Value::as_str),
                coding.get("code").and_then(Value::as_str),
            )
            && grammar_system(system)
        {
            let compose = self.value_set_compose(value_set).await.ok_or(ProbeFailed)?;
            let wholesale = compose
                .get("include")
                .and_then(Value::as_array)
                .is_some_and(|includes| {
                    includes.iter().any(|inc| {
                        inc.get("system").and_then(Value::as_str) == Some(system)
                            && inc
                                .get("concept")
                                .and_then(Value::as_array)
                                .is_none_or(|c| c.is_empty())
                    })
                });
            if !wholesale {
                return Ok(None);
            }
            let unknown = self.system_unknown(system, code).await.ok_or(ProbeFailed)?;
            return Ok(unknown.then(|| system.to_string()));
        }
        for system in &systems {
            if !self
                .system_has_no_content(system)
                .await
                .ok_or(ProbeFailed)?
            {
                return Ok(None);
            }
        }
        let compose = self.value_set_compose(value_set).await.ok_or(ProbeFailed)?;
        let Some(includes) = compose.get("include").and_then(Value::as_array) else {
            return Ok(None);
        };
        let unenumerated = |system: &str| {
            includes.iter().any(|inc| {
                inc.get("system").and_then(Value::as_str) == Some(system)
                    && inc
                        .get("concept")
                        .and_then(Value::as_array)
                        .is_none_or(|c| c.is_empty())
            })
        };
        Ok(systems
            .iter()
            .all(|s| unenumerated(s))
            .then(|| systems[0].clone()))
    }

    /// The `$validate-code` Parameters for one check: `url` (version
    /// stripped) plus `valueSetVersion` when the binding named one, and the
    /// coded value in its own shape.
    fn payload(value_set: &str, coded: &CodedValue) -> Value {
        let (url, version) = split_canonical(value_set);
        let mut parameter = vec![json!({ "name": "url", "valueUri": url })];
        if let Some(version) = version {
            parameter.push(json!({ "name": "valueSetVersion", "valueString": version }));
        }
        match coded {
            CodedValue::Code(code) => {
                parameter.push(json!({ "name": "inferSystem", "valueBoolean": true }));
                parameter.push(json!({ "name": "code", "valueCode": code }));
            }
            CodedValue::Coding(coding) => {
                parameter.push(json!({ "name": "coding", "valueCoding": coding }));
            }
            CodedValue::CodeableConcept(concept) => {
                parameter
                    .push(json!({ "name": "codeableConcept", "valueCodeableConcept": concept }));
            }
        }
        json!({ "resourceType": "Parameters", "parameter": parameter })
    }

    /// Classifies a non-2xx answer: an [`endpoint_failure`] (421 from the
    /// Host allow-list, 401/403, a bare 404 with no FHIR body) is the
    /// service being unavailable, with what to check; a `404`, or an
    /// OperationOutcome whose issue says `not-found`, means the server does
    /// not know the value set; anything else is treated as the service being
    /// unavailable.
    fn classify_failure(url: &str, status: reqwest::StatusCode, body: &str) -> TerminologyError {
        let mut message = format!("{} returned {status}", redact_url(url));
        // What the server said, when it answered with an OperationOutcome
        // ("could not determine the code system", "value set not found"):
        // the reason belongs in the warning, not only the status.
        let said = Self::outcome_text(body);
        if !said.is_empty() {
            message = format!("{message}: {said}");
        }
        if endpoint_failure(status.as_u16(), body) {
            return TerminologyError::new(format!(
                "{message} ({})",
                endpoint_failure_hint(status.as_u16())
            ));
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return TerminologyError::unknown_value_set(message);
        }
        if status.is_client_error()
            && let Ok(outcome) = serde_json::from_str::<Value>(body)
            && outcome
                .get("issue")
                .and_then(Value::as_array)
                .is_some_and(|issues| {
                    issues
                        .iter()
                        .any(|i| i.get("code").and_then(Value::as_str) == Some("not-found"))
                })
        {
            return TerminologyError::unknown_value_set(message);
        }
        TerminologyError::new(message)
    }

    /// The issue texts of an OperationOutcome body (`details.text`, else
    /// `diagnostics`), joined with `; `: at most three, each at most 300
    /// characters. Empty when the body is not an OperationOutcome or says
    /// nothing.
    fn outcome_text(body: &str) -> String {
        const MAX_ISSUES: usize = 3;
        const MAX_CHARS: usize = 300;
        let Ok(outcome) = serde_json::from_str::<Value>(body) else {
            return String::new();
        };
        if outcome.get("resourceType").and_then(Value::as_str) != Some("OperationOutcome") {
            return String::new();
        }
        outcome
            .get("issue")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|i| {
                i.pointer("/details/text")
                    .and_then(Value::as_str)
                    .or_else(|| i.get("diagnostics").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .take(MAX_ISSUES)
            .map(|t| {
                if t.chars().count() > MAX_CHARS {
                    let cut: String = t.chars().take(MAX_CHARS).collect();
                    format!("{cut}...")
                } else {
                    t.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

impl RemoteTerminologyProvider {
    fn cache_key(check: &TxCheck<'_>, language: Option<&str>) -> String {
        match check {
            TxCheck::InValueSet(value_set, coded) => format!("{value_set}|{coded:?}"),
            TxCheck::Coding(coding) => format!(
                "cs|{}|{}|{}|{}|{}",
                coding
                    .get("system")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                coding
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                coding
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                coding
                    .get("display")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
                language.unwrap_or_default(),
            ),
        }
    }

    /// The operation and Parameters for one check.
    fn request(check: &TxCheck<'_>, language: Option<&str>) -> (&'static str, Value) {
        match check {
            TxCheck::InValueSet(value_set, coded) => {
                ("ValueSet/$validate-code", Self::payload(value_set, coded))
            }
            TxCheck::Coding(coding) => (
                "CodeSystem/$validate-code",
                Self::coding_payload(coding, language),
            ),
        }
    }

    /// `CodeSystem/$validate-code` Parameters for one Coding: the system as
    /// `url`, the code, and the display and version when the Coding has them;
    /// `displayLanguage` is the language of the resource, when it declares
    /// one (a display is judged against the designations in that language).
    fn coding_payload(coding: &Value, language: Option<&str>) -> Value {
        let text = |k: &str| coding.get(k).and_then(Value::as_str);
        let mut parameter = vec![
            json!({ "name": "url", "valueUri": text("system").unwrap_or_default() }),
            json!({ "name": "code", "valueCode": text("code").unwrap_or_default() }),
        ];
        if let Some(version) = text("version") {
            parameter.push(json!({ "name": "version", "valueString": version }));
        }
        if let Some(display) = text("display") {
            parameter.push(json!({ "name": "display", "valueString": display }));
            if let Some(language) = language {
                parameter.push(json!({ "name": "displayLanguage", "valueCode": language }));
            }
        }
        json!({ "resourceType": "Parameters", "parameter": parameter })
    }

    /// A still-fresh cached verdict (or remembered unknown value set).
    fn cached(
        &self,
        check: &TxCheck<'_>,
        key: &str,
    ) -> Option<Result<TxVerdict, TerminologyError>> {
        self.sync_changes();
        if let Some(entry) = self.cache.get(key) {
            let (verdict, at) = &*entry;
            if at.elapsed() < CACHE_TTL {
                return Some(Ok(verdict.clone()));
            }
        }
        if let Some(entry) = self.unverifiable.get(key) {
            let (message, at) = &*entry;
            if at.elapsed() < CACHE_TTL {
                return Some(Err(TerminologyError::unknown_code_system(message.clone())));
            }
        }
        if let TxCheck::InValueSet(value_set, _) = check
            && let Some(at) = self.unknown_value_sets.get(*value_set)
            && at.elapsed() < UNKNOWN_VALUE_SET_TTL
        {
            return Some(Err(TerminologyError::unknown_value_set(format!(
                "value set '{value_set}' is not known to the terminology server (cached)"
            ))));
        }
        None
    }

    /// The `issues` OperationOutcome issues of a `$validate-code` answer.
    fn answer_issues(body: &Value) -> Vec<&Value> {
        body.get("parameter")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| p.get("name").and_then(Value::as_str) == Some("issues"))
            .filter_map(|p| p.pointer("/resource/issue").and_then(Value::as_array))
            .flatten()
            .collect()
    }

    /// The `tx-issue-type` code of an issue (`invalid-display`, `not-found`, ...).
    fn tx_issue_type(issue: &Value) -> Option<&str> {
        issue
            .pointer("/details/coding")
            .and_then(Value::as_array)?
            .iter()
            .find(|c| {
                c.get("system").and_then(Value::as_str)
                    == Some("http://hl7.org/fhir/tools/CodeSystem/tx-issue-type")
            })?
            .get("code")
            .and_then(Value::as_str)
    }

    /// A wrong display: `invalid-display`, or a display that is no longer
    /// correct (`display-comment`, INACTIVE_DISPLAY_FOUND — a deprecated or
    /// withdrawn designation, an error unless validation is lenient).
    fn is_display_issue(issue: &Value) -> bool {
        matches!(
            Self::tx_issue_type(issue),
            Some("invalid-display" | "display-comment")
        )
    }

    /// The `operationoutcome-message-id` of an issue, when present.
    fn message_id(issue: &Value) -> Option<&str> {
        issue
            .get("extension")
            .and_then(Value::as_array)?
            .iter()
            .find(|e| {
                e.get("url")
                    .and_then(Value::as_str)
                    .is_some_and(|u| u.ends_with("/operationoutcome-message-id"))
            })
            .and_then(|e| e.get("valueString"))
            .and_then(Value::as_str)
    }

    /// Read the verdict out of a successful `$validate-code` answer.
    ///
    /// A wrong display never makes the code itself invalid: a `false` whose
    /// only error issues are `invalid-display` counts as valid (the HL7
    /// validator reports the display separately, as a display issue). For a
    /// Coding check the display issue text and an unknown code system are
    /// carried in the verdict.
    fn read_verdict(check: &TxCheck<'_>, body: &Value) -> Result<TxVerdict, TerminologyError> {
        let result = body
            .get("parameter")
            .and_then(Value::as_array)
            .and_then(|params| {
                params
                    .iter()
                    .find(|p| p.get("name").and_then(Value::as_str) == Some("result"))
            })
            .and_then(|p| p.get("valueBoolean"))
            .and_then(Value::as_bool)
            .ok_or_else(|| TerminologyError::new("no boolean 'result' parameter in response"))?;
        let issues = Self::answer_issues(body);
        let display_only = !result
            && issues.iter().any(|i| Self::is_display_issue(i))
            && issues
                .iter()
                .filter(|i| i.get("severity").and_then(Value::as_str) == Some("error"))
                .all(|i| Self::is_display_issue(i));
        match check {
            TxCheck::InValueSet(..) => Ok(TxVerdict::member(result || display_only)),
            TxCheck::Coding(_) => {
                // An information-level display note ("no valid display
                // names for language 'L'; it is valid for the default
                // language") is no wrong display.
                let wrong_display = issues
                    .iter()
                    .filter(|i| i.get("severity").and_then(Value::as_str) != Some("information"))
                    .find(|i| Self::is_display_issue(i))
                    .and_then(|i| i.pointer("/details/text").and_then(Value::as_str))
                    .map(str::to_string);
                let unknown_system = Self::caused_by_unknown_system(body).is_some()
                    || issues.iter().any(|i| {
                        i.pointer("/extension/0/valueString")
                            .and_then(Value::as_str)
                            == Some("UNKNOWN_CODESYSTEM")
                    });
                // A known system that does not define the code.
                let unknown_code = (!result && !unknown_system)
                    .then(|| {
                        issues.iter().find(|i| {
                            i.get("severity").and_then(Value::as_str) == Some("error")
                                && (Self::tx_issue_type(i) == Some("invalid-code")
                                    // a supplement used as Coding.system
                                    || Self::message_id(i) == Some("CODESYSTEM_CS_NO_SUPPLEMENT"))
                        })
                    })
                    .flatten()
                    .and_then(|i| i.pointer("/details/text").and_then(Value::as_str))
                    .map(str::to_string);
                Ok(TxVerdict {
                    valid: true,
                    wrong_display,
                    unknown_system,
                    unknown_code,
                })
            }
        }
    }

    /// Interpret one `$validate-code` answer (plain or batch entry) and
    /// cache what it says.
    fn settle(
        &self,
        check: &TxCheck<'_>,
        key: String,
        url: &str,
        status: reqwest::StatusCode,
        body: Option<&Value>,
        raw: &str,
    ) -> Result<TxVerdict, TerminologyError> {
        // A code-system check the server refuses (unknown version such as a
        // SNOMED US edition URI, malformed system ...) can produce no issue;
        // remember it as "nothing to report" so it is not asked again on
        // every validation.
        // A refusal of the call itself (the Host allow-list's 421, 401/403,
        // no endpoint at the address) is no such answer: an outage, not
        // remembered — remembering it made every code "valid" for minutes.
        if matches!(check, TxCheck::Coding(_))
            && status.is_client_error()
            && !endpoint_failure(status.as_u16(), raw)
        {
            let verdict = TxVerdict::valid();
            self.remember(key, verdict.clone());
            return Ok(verdict);
        }
        if !status.is_success() {
            let error = Self::classify_failure(url, status, raw);
            if let TxCheck::InValueSet(value_set, _) = check
                && error.kind() == helios_fhir_validator::TerminologyErrorKind::UnknownValueSet
            {
                make_room(&self.unknown_value_sets, |at| {
                    at.elapsed() < UNKNOWN_VALUE_SET_TTL
                });
                self.unknown_value_sets
                    .insert(value_set.to_string(), Instant::now());
            }
            return Err(error);
        }
        let verdict = Self::read_verdict(check, body.unwrap_or(&Value::Null))?;
        // A "no" (not a member, unknown code) may only mean the server cannot
        // check the code: it is remembered once `check_unverifiable` has
        // confirmed it, never before — a concurrent validation must not read
        // the unconfirmed "no" from the cache in between (Money.currency
        // drew "not in currencies" errors when two validations raced).
        let provisional = match check {
            TxCheck::InValueSet(..) => !verdict.valid,
            TxCheck::Coding(_) => verdict.unknown_code.is_some(),
        };
        if !provisional {
            self.remember(key, verdict.clone());
        }
        Ok(verdict)
    }

    /// Cache a verdict (bounded, see [`CACHE_MAX_ENTRIES`]).
    fn remember(&self, key: String, verdict: TxVerdict) {
        make_room(&self.cache, |v| v.1.elapsed() < CACHE_TTL);
        self.cache.insert(key, (verdict, Instant::now()));
    }

    /// One check, one request.
    async fn check_one(
        &self,
        check: &TxCheck<'_>,
        language: Option<&str>,
    ) -> Result<TxVerdict, TerminologyError> {
        let key = Self::cache_key(check, language);
        if let Some(cached) = self.cached(check, &key) {
            return cached;
        }
        let (op, payload) = Self::request(check, language);
        let url = format!("{}/{op}", self.base_url);
        let started = Instant::now();
        let response = self
            .send(
                helios_terminology::TxRequest::post_json(op.to_string(), &payload)
                    .with_timeout(self.timeout),
            )
            .await
            .map_err(|e| {
                let detail = redact_urls_in(&crate::terminology::tx_error_text(&e));
                let url = redact_url(&url);
                warn!(url = %url, elapsed_ms = started.elapsed().as_millis() as u64, error = %detail,
                      "terminology request failed");
                TerminologyError::new(format!("request to {url} failed: {detail}"))
            })?;
        let status = reqwest::StatusCode::from_u16(response.status)
            .unwrap_or(reqwest::StatusCode::BAD_GATEWAY);
        if !status.is_success() {
            let body = String::from_utf8_lossy(&response.body).into_owned();
            return self.settle(check, key, &url, status, None, &body);
        }
        let body: Value = serde_json::from_slice(&response.body).map_err(|e| {
            TerminologyError::new(format!(
                "invalid $validate-code response: {}",
                redact_urls_in(&e.to_string())
            ))
        })?;
        let verdict = self.settle(check, key, &url, status, Some(&body), "");
        self.check_unverifiable(check, &body, verdict, language)
            .await
    }

    /// Several uncached checks in one FHIR `batch` Bundle (`POST [base]`,
    /// one `POST ValueSet/$validate-code` or `CodeSystem/$validate-code`
    /// entry each). `None` when the server did not answer the batch as a
    /// whole, so the caller can fall back to single requests.
    async fn check_batch(
        &self,
        checks: &[TxCheck<'_>],
        language: Option<&str>,
    ) -> Option<Vec<Result<TxVerdict, TerminologyError>>> {
        let entries: Vec<Value> = checks
            .iter()
            .map(|check| {
                let (op, payload) = Self::request(check, language);
                json!({
                    "request": {"method": "POST", "url": op},
                    "resource": payload,
                })
            })
            .collect();
        let bundle = json!({"resourceType": "Bundle", "type": "batch", "entry": entries});
        let url = format!("{}/", self.base_url);
        let started = Instant::now();
        let timeout = self
            .timeout
            .saturating_mul(checks.len().max(1) as u32)
            .min(MAX_BATCH_TIMEOUT)
            .max(self.timeout);
        let response = match self
            .send(helios_terminology::TxRequest::post_json("", &bundle).with_timeout(timeout))
            .await
        {
            Ok(r) => r,
            Err(e @ helios_terminology::TxError::Timeout(_)) => {
                // The server is overloaded or slow on these checks: asking
                // them again one by one would only add to its load. Each
                // check is reported as not performed.
                let detail = redact_urls_in(&crate::terminology::tx_error_text(&e));
                let url = redact_url(&url);
                warn!(entries = checks.len(), elapsed_ms = started.elapsed().as_millis() as u64,
                      error = %detail, "terminology batch timed out");
                return Some(
                    checks
                        .iter()
                        .map(|_| {
                            Err(TerminologyError::new(format!(
                                "request to {url} timed out after {} ms ({} checks in the batch): {detail}",
                                timeout.as_millis(),
                                checks.len()
                            )))
                        })
                        .collect(),
                );
            }
            Err(e) => {
                warn!(entries = checks.len(), elapsed_ms = started.elapsed().as_millis() as u64,
                      error = %redact_urls_in(&crate::terminology::tx_error_text(&e)), "terminology batch failed; checking one by one");
                return None;
            }
        };
        if !response.is_success() {
            debug!(
                status = response.status,
                "terminology server refused a batch; checking one by one"
            );
            return None;
        }
        let body: Value = match serde_json::from_slice(&response.body) {
            Ok(b) => b,
            Err(e) => {
                warn!(entries = checks.len(), error = %e, "unreadable terminology batch answer; checking one by one");
                return None;
            }
        };
        debug!(
            entries = checks.len(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "terminology batch answered"
        );
        let answers = body.get("entry").and_then(Value::as_array)?;
        if answers.len() != checks.len() {
            warn!(
                asked = checks.len(),
                answered = answers.len(),
                "terminology batch answer count differs; checking one by one"
            );
            return None;
        }
        let mut out = Vec::with_capacity(checks.len());
        for (check, answer) in checks.iter().zip(answers) {
            let status = answer
                .pointer("/response/status")
                .and_then(Value::as_str)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|code| code.parse::<u16>().ok())
                .and_then(|code| reqwest::StatusCode::from_u16(code).ok())
                .unwrap_or(reqwest::StatusCode::BAD_GATEWAY);
            let resource = answer.get("resource");
            let raw = resource.map(Value::to_string).unwrap_or_default();
            let op_url = format!("{}/{}", self.base_url, Self::request(check, language).0);
            let verdict = self.settle(
                check,
                Self::cache_key(check, language),
                &op_url,
                status,
                resource,
                &raw,
            );
            // A `false` may only mean the code system has no content on the
            // server; that check stays per verdict (rare: only on failures).
            let body = resource.cloned().unwrap_or(Value::Null);
            out.push(
                self.check_unverifiable(check, &body, verdict, language)
                    .await,
            );
        }
        Some(out)
    }

    /// One chunk as a batch; when the server will not take it as one, its
    /// checks one by one, SINGLE_CONCURRENCY at a time.
    async fn check_chunk(
        &self,
        chunk: &[TxCheck<'_>],
        language: Option<&str>,
    ) -> Vec<Result<TxVerdict, TerminologyError>> {
        if let Some(verdicts) = self.check_batch(chunk, language).await {
            return verdicts;
        }
        let mut out = Vec::with_capacity(chunk.len());
        for part in chunk.chunks(SINGLE_CONCURRENCY) {
            out.extend(
                futures::future::join_all(part.iter().map(|c| self.check_one(c, language))).await,
            );
        }
        out
    }

    /// N's rule: a negative membership verdict over a code system the
    /// server has no content for is "cannot check", not "invalid" (and is
    /// not cached).
    async fn check_unverifiable(
        &self,
        check: &TxCheck<'_>,
        body: &Value,
        verdict: Result<TxVerdict, TerminologyError>,
        language: Option<&str>,
    ) -> Result<TxVerdict, TerminologyError> {
        if let (TxCheck::Coding(coding), Ok(v)) = (check, &verdict)
            && v.unknown_code.is_some()
        {
            // "Unknown code" from a fragment, example or stub code system
            // proves nothing about the code.
            let system = coding
                .get("system")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let complete = self.system_is_complete(system).await;
            let Some(complete) = complete else {
                // Whether the "unknown code" is real is itself unknown (the
                // code-system lookup failed): an outage under the failure
                // policy, as for value-set answers, and not remembered.
                self.cache.remove(&Self::cache_key(check, language));
                return Err(TerminologyError::new(format!(
                    "could not confirm that '{system}' does not define the code: a lookup on \
                     the terminology server {} failed",
                    redact_url(&self.base_url)
                )));
            };
            if !complete {
                let mut v = v.clone();
                v.unknown_code = None;
                // The server said the system is not complete: remembered.
                self.remember(Self::cache_key(check, language), v.clone());
                return Ok(v);
            }
            // Confirmed: the code system is complete and lacks the code.
            self.remember(Self::cache_key(check, language), v.clone());
            return verdict;
        }
        let TxCheck::InValueSet(value_set, coded) = check else {
            return verdict;
        };
        if !matches!(&verdict, Ok(v) if !v.valid) {
            return verdict;
        }
        let unverifiable = match self.unverifiable_system(value_set, coded, body).await {
            Ok(found) => found,
            Err(ProbeFailed) => {
                // Whether the "no" only means "cannot check" is itself
                // unknown (the code-system or value-set lookup failed): an
                // outage, under the terminology failure policy, and not a
                // "no" remembered for minutes.
                self.cache.remove(&Self::cache_key(check, None));
                return Err(TerminologyError::new(format!(
                    "could not confirm the answer for '{value_set}': a lookup on the terminology server {} failed",
                    redact_url(&self.base_url)
                )));
            }
        };
        if let Some(system) = unverifiable {
            let key = Self::cache_key(check, None);
            self.cache.remove(&key);
            let message = format!(
                "code system '{system}' has no content on the terminology server \
                 (unknown, or a content=not-present stub), so the code cannot be checked"
            );
            make_room(&self.unverifiable, |v| v.1.elapsed() < CACHE_TTL);
            self.unverifiable
                .insert(key, (message.clone(), Instant::now()));
            return Err(TerminologyError::unknown_code_system(message));
        }
        // Confirmed: a real "not a member".
        if let Ok(v) = &verdict {
            self.remember(Self::cache_key(check, None), v.clone());
        }
        verdict
    }
}

#[async_trait]
impl TerminologyProvider for RemoteTerminologyProvider {
    /// Drop every cached answer (verdicts, unknown value sets, code-system
    /// content, composes): after a package install an "unknown code system"
    /// answered minutes ago may be wrong now (mCODE's
    /// us-core-observation-category arrives with US Core 5.0.1).
    fn invalidate(&self) {
        self.clear_all();
    }

    async fn validate_code(
        &self,
        value_set: &str,
        coded: &CodedValue,
    ) -> Result<bool, TerminologyError> {
        self.check_one(&TxCheck::InValueSet(value_set, coded), None)
            .await
            .map(|v| v.valid)
    }

    async fn validate_codes(
        &self,
        checks: &[(&str, &CodedValue)],
    ) -> Vec<Result<bool, TerminologyError>> {
        let checks: Vec<TxCheck<'_>> = checks
            .iter()
            .map(|(value_set, coded)| TxCheck::InValueSet(value_set, coded))
            .collect();
        self.check(&checks)
            .await
            .into_iter()
            .map(|v| v.map(|v| v.valid))
            .collect()
    }

    /// One round trip per resource: cached verdicts answer locally,
    /// duplicates are asked once, the rest go out as one batch Bundle
    /// (single requests, concurrently, if the server rejects batches).
    async fn check(&self, checks: &[TxCheck<'_>]) -> Vec<Result<TxVerdict, TerminologyError>> {
        self.check_in_language(checks, None).await
    }

    /// [`Self::check`], judging displays in `language` (the resource's).
    async fn check_in_language(
        &self,
        checks: &[TxCheck<'_>],
        language: Option<&str>,
    ) -> Vec<Result<TxVerdict, TerminologyError>> {
        let mut out: Vec<Option<Result<TxVerdict, TerminologyError>>> = vec![None; checks.len()];
        // Distinct uncached checks, each with the positions it answers.
        let mut pending: Vec<(TxCheck<'_>, Vec<usize>)> = Vec::new();
        let mut by_key: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (i, check) in checks.iter().enumerate() {
            let key = Self::cache_key(check, language);
            if let Some(cached) = self.cached(check, &key) {
                out[i] = Some(cached);
                continue;
            }
            match by_key.get(&key) {
                Some(&slot) => pending[slot].1.push(i),
                None => {
                    by_key.insert(key, pending.len());
                    pending.push((*check, vec![i]));
                }
            }
        }
        if !pending.is_empty() {
            let requests: Vec<TxCheck<'_>> = pending.iter().map(|(c, _)| *c).collect();
            let verdicts: Vec<Result<TxVerdict, TerminologyError>> = if requests.len() == 1 {
                vec![self.check_one(&requests[0], language).await]
            } else {
                // Batches of BATCH_CHUNK, BATCH_CONCURRENCY in flight.
                let mut all = Vec::with_capacity(requests.len());
                for group in requests.chunks(BATCH_CHUNK * BATCH_CONCURRENCY) {
                    let parts = futures::future::join_all(
                        group
                            .chunks(BATCH_CHUNK)
                            .map(|chunk| self.check_chunk(chunk, language)),
                    )
                    .await;
                    all.extend(parts.into_iter().flatten());
                }
                all
            };
            for ((_, positions), verdict) in pending.iter().zip(verdicts) {
                for &i in positions {
                    out[i] = Some(verdict.clone());
                }
            }
        }
        out.into_iter()
            .map(|v| v.unwrap_or_else(|| Err(TerminologyError::new("no verdict"))))
            .collect()
    }
}

// ---------------------------------------------------------------------
// OperationOutcome mapping
// ---------------------------------------------------------------------

/// Map one validator issue onto an OperationOutcome issue.
pub fn to_outcome_issue(error: &ValidationError) -> Issue {
    let code = match error.kind {
        ErrorKind::Required => IssueType::Required,
        ErrorKind::FixedValue | ErrorKind::PatternValue | ErrorKind::PrimitiveValue => {
            IssueType::Value
        }
        ErrorKind::FhirpathConstraint => IssueType::Invariant,
        // A known extension outside its declared context (#615): invalid
        // content by placement, not a structural malformation.
        ErrorKind::ExtensionContext => IssueType::Invalid,
        // An HL7-namespace extension nobody defines.
        ErrorKind::UnknownExtension => IssueType::Structure,
        // A batch/transaction entry filed under the wrong resource type.
        ErrorKind::BundleEntryMismatch => IssueType::Invalid,
        // A malformed or wrongly-typed reference.
        ErrorKind::ReferenceInvalid => IssueType::Invalid,
        // A Bundle-internal URN reference no entry provides.
        ErrorKind::ReferenceUnresolved => IssueType::NotFound,
        ErrorKind::TerminologyBinding | ErrorKind::DisplayMismatch => IssueType::CodeInvalid,
        // The terminology server could not answer (down, misrouted,
        // refused): an outage, not invalid data.
        ErrorKind::TerminologyUnavailable => IssueType::Exception,
        // An HL7-namespace code system nobody defines, a narrative link to
        // nothing, a best-practice recommendation: invalid content.
        ErrorKind::UnknownCodeSystem
        | ErrorKind::Narrative
        | ErrorKind::BestPractice
        | ErrorKind::DuplicateId
        | ErrorKind::ResourceRule
        | ErrorKind::Signature
        | ErrorKind::UrlUnresolved => IssueType::Invalid,
        // An XML child element out of order (HL7 validator
        // Validation_VAL_Profile_OutOfOrder: `invalid`).
        ErrorKind::ElementOrder => IssueType::Invalid,
        ErrorKind::UnknownSchema | ErrorKind::UnknownProfile => IssueType::NotSupported,
        // Everything structural: unknown-element, shape, cardinality,
        // slicing, choices, wrong container type.
        ErrorKind::UnknownElement
        | ErrorKind::NotArray
        | ErrorKind::NotSingular
        | ErrorKind::Type
        | ErrorKind::Excluded
        | ErrorKind::Min
        | ErrorKind::Max
        | ErrorKind::SliceCardinality
        | ErrorKind::SliceUnmatched
        | ErrorKind::SliceOrder
        | ErrorKind::Choice
        | ErrorKind::ChoiceExcluded
        | ErrorKind::EmptyObject => IssueType::Structure,
    };
    let severity = match error.severity {
        Severity::Error => IssueSeverity::Error,
        Severity::Warning => IssueSeverity::Warning,
        Severity::Information => IssueSeverity::Information,
    };
    // The profile behind the rule, as the HL7 validator names it.
    let text = error.hl7_message.as_deref().unwrap_or(&error.message);
    let message = match &error.source {
        Some(source) => format!("{text} (from {source})"),
        None => text.to_string(),
    };
    Issue::new(severity, code, message).with_expression(dotted_to_fhirpath(&error.path))
}

/// Build the `$validate` OperationOutcome: the mapped issues, or the
/// canonical all-clear information issue when there are none.
pub fn validation_outcome(errors: &[ValidationError]) -> Value {
    let mut builder = OperationOutcomeBuilder::new();
    if errors.is_empty() {
        builder = builder.information(IssueType::Informational, "Validation successful");
    } else {
        for error in errors {
            builder = builder.add_issue(to_outcome_issue(error));
        }
    }
    builder.build()
}

/// Whether any issue is error severity (drives `$validate` reporting and
/// enforce-mode rejection).
pub fn has_errors(errors: &[ValidationError]) -> bool {
    errors.iter().any(|e| e.severity == Severity::Error)
}

#[cfg(test)]
mod remote_provider_tests {
    use super::*;

    fn names_and_values(payload: &Value) -> Vec<(String, Value)> {
        payload["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let name = p["name"].as_str().unwrap().to_string();
                let value = p
                    .as_object()
                    .unwrap()
                    .iter()
                    .find(|(k, _)| k.starts_with("value"))
                    .map(|(_, v)| v.clone())
                    .unwrap();
                (name, value)
            })
            .collect()
    }

    #[test]
    fn split_canonical_separates_url_and_version() {
        assert_eq!(
            split_canonical("http://hl7.org/fhir/ValueSet/observation-status|4.0.1"),
            (
                "http://hl7.org/fhir/ValueSet/observation-status",
                Some("4.0.1")
            )
        );
        assert_eq!(
            split_canonical("http://hl7.org/fhir/ValueSet/observation-status"),
            ("http://hl7.org/fhir/ValueSet/observation-status", None)
        );
        assert_eq!(split_canonical("http://x/vs|"), ("http://x/vs", None));
    }

    #[test]
    fn payload_sends_version_as_value_set_version() {
        let payload = RemoteTerminologyProvider::payload(
            "http://hl7.org/fhir/ValueSet/observation-status|4.0.1",
            &CodedValue::Code("final".into()),
        );
        assert_eq!(
            names_and_values(&payload),
            vec![
                (
                    "url".into(),
                    json!("http://hl7.org/fhir/ValueSet/observation-status")
                ),
                ("valueSetVersion".into(), json!("4.0.1")),
                ("inferSystem".into(), json!(true)),
                ("code".into(), json!("final")),
            ]
        );

        let payload = RemoteTerminologyProvider::payload(
            "http://example.org/ValueSet/plain",
            &CodedValue::Coding(json!({ "system": "http://s", "code": "c" })),
        );
        assert_eq!(
            names_and_values(&payload),
            vec![
                ("url".into(), json!("http://example.org/ValueSet/plain")),
                (
                    "coding".into(),
                    json!({ "system": "http://s", "code": "c" })
                ),
            ]
        );
    }

    fn answer(result: bool, issues: Vec<Value>, extra: Vec<Value>) -> Value {
        let mut parameter = vec![json!({"name": "result", "valueBoolean": result})];
        if !issues.is_empty() {
            parameter.push(json!({"name": "issues", "resource": {
                "resourceType": "OperationOutcome", "issue": issues}}));
        }
        parameter.extend(extra);
        json!({"resourceType": "Parameters", "parameter": parameter})
    }

    fn issue(severity: &str, tx_type: &str, text: &str, message_id: Option<&str>) -> Value {
        let mut i = json!({"severity": severity, "code": "invalid",
            "details": {"coding": [{"system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                "code": tx_type}], "text": text}});
        if let Some(id) = message_id {
            i["extension"] = json!([{"url": "http://hl7.org/fhir/StructureDefinition/operationoutcome-message-id",
                "valueString": id}]);
        }
        i
    }

    /// fhir-test-cases `supplement-1`: HTS refuses a supplement as
    /// Coding.system (CODESYSTEM_CS_NO_SUPPLEMENT, tx type invalid-data);
    /// the coding is reported like an unknown code.
    #[test]
    fn a_supplement_as_coding_system_is_reported() {
        let coding =
            json!({"system": "http://hl7.org/fhir/test/CodeSystem/supplement-cs", "code": "test"});
        let check = TxCheck::Coding(&coding);
        let text = "CodeSystem http://hl7.org/fhir/test/CodeSystem/supplement-cs|1.0 is a supplement, so can't be used as a value in Coding.system";
        let verdict = RemoteTerminologyProvider::read_verdict(
            &check,
            &answer(
                false,
                vec![issue(
                    "error",
                    "invalid-data",
                    text,
                    Some("CODESYSTEM_CS_NO_SUPPLEMENT"),
                )],
                vec![],
            ),
        )
        .unwrap();
        assert_eq!(verdict.unknown_code.as_deref(), Some(text));
        assert!(!verdict.unknown_system);
    }

    /// A `false` whose only error is a wrong display is a valid code — the
    /// NGS specimen types (`LP7057-5` "Bld") must not fail their binding.
    #[test]
    fn a_wrong_display_never_makes_a_code_invalid() {
        let coded = CodedValue::Coding(
            json!({"system": "http://loinc.org", "code": "LP7057-5", "display": "Bld"}),
        );
        let vs = TxCheck::InValueSet("http://example.org/vs", &coded);
        let display = issue("error", "invalid-display", "Wrong Display Name 'Bld'", None);
        let verdict = RemoteTerminologyProvider::read_verdict(
            &vs,
            &answer(false, vec![display.clone()], vec![]),
        )
        .unwrap();
        assert!(verdict.valid);

        // Another error next to the display one: really not in the set.
        let not_in = issue("error", "not-in-vs", "not in the value set", None);
        let verdict = RemoteTerminologyProvider::read_verdict(
            &vs,
            &answer(false, vec![display.clone(), not_in], vec![]),
        )
        .unwrap();
        assert!(!verdict.valid);

        // So is a display that is no longer correct (a withdrawn designation).
        let inactive_display = issue(
            "error",
            "display-comment",
            "'2nd Code' is no longer considered a correct display for code 'code2' (status = withdrawn). The correct display is 'Display 2'",
            Some("INACTIVE_DISPLAY_FOUND"),
        );
        let verdict = RemoteTerminologyProvider::read_verdict(
            &vs,
            &answer(false, vec![inactive_display], vec![]),
        )
        .unwrap();
        assert!(verdict.valid);

        // A plain `false` without issues stays invalid.
        let verdict =
            RemoteTerminologyProvider::read_verdict(&vs, &answer(false, vec![], vec![])).unwrap();
        assert!(!verdict.valid);
    }

    #[test]
    fn coding_checks_carry_display_and_unknown_system() {
        let coding = json!({"system": "http://loinc.org", "code": "787-2", "display": "MCV"});
        let check = TxCheck::Coding(&coding);
        let text = "Wrong Display Name 'MCV' for http://loinc.org#787-2. Valid display is 'MCV [Entitic mean volume] in Red Blood Cells by Automated count'";
        let verdict = RemoteTerminologyProvider::read_verdict(
            &check,
            &answer(
                false,
                vec![issue(
                    "error",
                    "invalid-display",
                    text,
                    Some("Display_Name_for__should_be_one_of__instead_of"),
                )],
                vec![],
            ),
        )
        .unwrap();
        assert!(verdict.valid);
        assert_eq!(verdict.wrong_display.as_deref(), Some(text));
        assert!(!verdict.unknown_system);

        let unknown = issue(
            "error",
            "not-found",
            "A definition for CodeSystem 'http://terminology.hl7.org/CodeSystem/v3-ActEncounterCode' could not be found",
            Some("UNKNOWN_CODESYSTEM"),
        );
        let verdict =
            RemoteTerminologyProvider::read_verdict(&check, &answer(false, vec![unknown], vec![]))
                .unwrap();
        assert!(verdict.unknown_system);
        assert!(verdict.wrong_display.is_none());

        let verdict = RemoteTerminologyProvider::read_verdict(
            &check,
            &answer(
                false,
                vec![],
                vec![json!({"name": "x-unknown-system", "valueCanonical": "http://x"})],
            ),
        )
        .unwrap();
        assert!(verdict.unknown_system);

        // An information-level display note is no wrong display.
        let verdict = RemoteTerminologyProvider::read_verdict(
            &check,
            &answer(
                true,
                vec![issue(
                    "information",
                    "invalid-display",
                    "There are no valid display names found for the code x for language(s) 'en-US'. The display is 'MCV' which is a valid display for the default language",
                    Some("NO_VALID_DISPLAY_FOUND_NONE_FOR_LANG_OK"),
                )],
                vec![],
            ),
        )
        .unwrap();
        assert!(verdict.wrong_display.is_none());

        let payload = RemoteTerminologyProvider::coding_payload(&coding, None);
        assert_eq!(
            names_and_values(&payload),
            vec![
                ("url".into(), json!("http://loinc.org")),
                ("code".into(), json!("787-2")),
                ("display".into(), json!("MCV")),
            ]
        );
        // A resource language is the display language of the check.
        let payload = RemoteTerminologyProvider::coding_payload(&coding, Some("zh-TW"));
        assert_eq!(
            names_and_values(&payload).last(),
            Some(&("displayLanguage".into(), json!("zh-TW")))
        );
        assert_ne!(
            RemoteTerminologyProvider::cache_key(&check, Some("zh-TW")),
            RemoteTerminologyProvider::cache_key(&check, None)
        );
    }

    #[test]
    fn failures_are_classified() {
        use helios_fhir_validator::TerminologyErrorKind;
        let url = "http://hts/ValueSet/$validate-code";
        // A bare 404 (no FHIR body) is no terminology server's answer: no
        // endpoint at this address, an outage. HTS answers an unknown value
        // set with an OperationOutcome.
        let bare =
            RemoteTerminologyProvider::classify_failure(url, reqwest::StatusCode::NOT_FOUND, "");
        assert_eq!(bare.kind(), TerminologyErrorKind::Unavailable);
        assert!(
            bare.to_string()
                .contains("no terminology endpoint at this address"),
            "{bare}"
        );
        let with_outcome = json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found" }]
        })
        .to_string();
        assert_eq!(
            RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::NOT_FOUND,
                &with_outcome
            )
            .kind(),
            TerminologyErrorKind::UnknownValueSet
        );
        // A refusal of the caller is an outage whatever its body says: the
        // Host allow-list (421, its OperationOutcome says `forbidden`), the
        // credentials (401) or the access policy (403).
        let refusal = json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "forbidden",
                        "diagnostics": "list the host in HTS_ALLOWED_HOSTS to allow it" }]
        })
        .to_string();
        for (status, hint) in [
            (421, "HTS_ALLOWED_HOSTS"),
            (401, "HFS_TERMINOLOGY_SERVER_TOKEN"),
            (403, "HFS_TERMINOLOGY_SERVER_TOKEN"),
        ] {
            let error = RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::from_u16(status).unwrap(),
                &refusal,
            );
            assert_eq!(error.kind(), TerminologyErrorKind::Unavailable, "{status}");
            assert!(error.to_string().contains(hint), "{status}: {error}");
            assert!(
                error.to_string().contains("http://hts/"),
                "{status}: {error}"
            );
        }
        let outcome = json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found" }]
        })
        .to_string();
        assert_eq!(
            RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::UNPROCESSABLE_ENTITY,
                &outcome
            )
            .kind(),
            TerminologyErrorKind::UnknownValueSet
        );
        assert_eq!(
            RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::INTERNAL_SERVER_ERROR,
                &outcome
            )
            .kind(),
            TerminologyErrorKind::Unavailable
        );
        assert_eq!(
            RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::BAD_REQUEST,
                "not json"
            )
            .kind(),
            TerminologyErrorKind::Unavailable
        );
    }

    #[test]
    fn failure_messages_carry_the_servers_issue_text() {
        use helios_fhir_validator::TerminologyErrorKind;
        let url = "http://hts/ValueSet/$validate-code";
        let outcome = json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found",
                        "details": { "text": "could not determine the code system" } }]
        })
        .to_string();
        let error = RemoteTerminologyProvider::classify_failure(
            url,
            reqwest::StatusCode::NOT_FOUND,
            &outcome,
        );
        assert_eq!(error.kind(), TerminologyErrorKind::UnknownValueSet);
        let text = error.to_string();
        assert!(text.contains("returned 404 Not Found"), "{text}");
        assert!(
            text.contains("could not determine the code system"),
            "{text}"
        );
        // `diagnostics` when there is no `details.text`; a body that is not an
        // OperationOutcome adds nothing.
        let diagnostics = json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": "not-found", "diagnostics": "no such value set" }]
        })
        .to_string();
        assert!(
            RemoteTerminologyProvider::classify_failure(
                url,
                reqwest::StatusCode::NOT_FOUND,
                &diagnostics
            )
            .to_string()
            .ends_with(": no such value set")
        );
        // A proxy's HTML 404: no endpoint here, an outage with what to check.
        let html = RemoteTerminologyProvider::classify_failure(
            url,
            reqwest::StatusCode::NOT_FOUND,
            "<html>",
        );
        assert_eq!(html.kind(), TerminologyErrorKind::Unavailable);
        assert!(
            html.to_string().ends_with(
                "returned 404 Not Found (no terminology endpoint at this address: check \
                 HFS_TERMINOLOGY_SERVER)"
            ),
            "{html}"
        );
    }
}

#[cfg(test)]
mod cluster_profile_change_tests {
    use super::*;
    use serde_json::json;

    fn sd(id: &str, url: &str) -> Value {
        json!({
            "resourceType": "StructureDefinition",
            "id": id,
            "meta": {"versionId": "1", "lastUpdated": "2026-11-15T00:00:00Z"},
            "url": url,
            "name": "ClusterProfile",
            "status": "active",
            "kind": "resource",
            "abstract": false,
            "type": "Patient",
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
            "derivation": "constraint",
            "differential": {"element": [
                {"id": "Patient", "path": "Patient"},
                {"id": "Patient.birthDate", "path": "Patient.birthDate", "min": 1}
            ]}
        })
    }

    fn resolves(svc: &ValidationService, tenant: &str, url: &str) -> bool {
        svc.tenant_overlay(Some(tenant), FhirVersion::default())
            .is_some_and(|r| r.resolve(url).is_some())
    }

    /// The change-feed consumer: a profile another instance created appears,
    /// a canonical change drops the old URL, and a delete removes it.
    #[test]
    fn remote_profile_changes_follow_the_stored_row() {
        let svc = ValidationService::new();
        let (a, b) = (
            "http://example.org/StructureDefinition/cluster-a",
            "http://example.org/StructureDefinition/cluster-b",
        );
        let v = FhirVersion::default();

        assert!(svc.apply_profile_change("t1", "p1", Some((v, &sd("p1", a)))));
        assert!(resolves(&svc, "t1", a));
        assert!(!resolves(&svc, "t2", a), "tenant isolation");

        // Same row, new canonical: the old URL must not linger.
        svc.apply_profile_change("t1", "p1", Some((v, &sd("p1", b))));
        assert!(resolves(&svc, "t1", b));
        assert!(!resolves(&svc, "t1", a), "renamed canonical is dropped");

        // Deleted on another instance.
        svc.apply_profile_change("t1", "p1", None);
        assert!(!resolves(&svc, "t1", b));
        // Applying the same deletion again is a no-op.
        assert!(!svc.apply_profile_change("t1", "p1", None));
    }

    /// Two rows sharing a canonical: deleting one re-exposes the other.
    #[test]
    fn deleting_one_of_two_rows_with_one_canonical_keeps_the_other() {
        let svc = ValidationService::new();
        let url = "http://example.org/StructureDefinition/shared";
        let v = FhirVersion::default();
        svc.apply_profile_change("t1", "x1", Some((v, &sd("x1", url))));
        svc.apply_profile_change("t1", "x2", Some((v, &sd("x2", url))));
        svc.apply_profile_change("t1", "x2", None);
        assert!(
            resolves(&svc, "t1", url),
            "the surviving row still resolves"
        );
    }
}

#[cfg(test)]
mod binding_pin_tests {
    use super::*;
    use serde_json::json;

    fn binding_of(service: &ValidationService, url: &str) -> Option<String> {
        let resolver = service.tenant_overlay(Some("default"), FhirVersion::R4)?;
        let schema = resolver.resolve(url)?;
        let code = schema.elements.as_ref()?.get("code")?.clone();
        code.binding.as_ref().map(|b| b.value_set.clone())
    }

    /// A stored profile's unversioned binding is sent with the version its
    /// package context names, whether the pins arrive before or after the
    /// profile is registered.
    #[test]
    fn stored_profiles_get_their_package_binding_versions() {
        let service = ValidationService::new();
        let sd = json!({
            "resourceType": "StructureDefinition", "id": "tobacco",
            "url": "http://ips.test/StructureDefinition/tobacco", "version": "1.1.0",
            "name": "Tobacco", "status": "active", "kind": "resource", "abstract": false,
            "type": "Observation",
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Observation",
            "derivation": "constraint",
            "differential": {"element": [
                {"id": "Observation", "path": "Observation"},
                {"id": "Observation.code", "path": "Observation.code",
                 "binding": {"strength": "required",
                             "valueSet": "http://ips.test/ValueSet/smoking"}}
            ]}
        });
        assert!(service.upsert_stored_profile("default", FhirVersion::R4, &sd));
        let url = "http://ips.test/StructureDefinition/tobacco";
        assert_eq!(
            binding_of(&service, url).as_deref(),
            Some("http://ips.test/ValueSet/smoking")
        );
        let mut pins = crate::packages::pins::Pins::new();
        pins.insert("http://ips.test/ValueSet/smoking".into(), "1.1.0".into());
        let mut profile_pins = crate::packages::pins::ProfilePins::new();
        profile_pins.insert(format!("{url}|1.1.0"), Arc::new(pins));
        service.set_binding_pins("default", profile_pins);
        assert_eq!(
            binding_of(&service, url).as_deref(),
            Some("http://ips.test/ValueSet/smoking|1.1.0"),
            "re-registered under the new pins"
        );
        // A later write of the same profile keeps the pin.
        assert!(service.upsert_stored_profile("default", FhirVersion::R4, &sd));
        assert_eq!(
            binding_of(&service, url).as_deref(),
            Some("http://ips.test/ValueSet/smoking|1.1.0")
        );
        // Pins removed (package uninstalled): back to unversioned.
        service.set_binding_pins("default", Default::default());
        assert_eq!(
            binding_of(&service, url).as_deref(),
            Some("http://ips.test/ValueSet/smoking")
        );
    }
}

#[cfg(test)]
mod large_resource_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn patient(contacts: usize) -> Value {
        let contacts: Vec<_> = (0..contacts)
            .map(|i| {
                json!({
                    "name": {"family": format!("c{i}"), "given": ["a"]},
                    "telecom": [{"system": "phone", "value": "555"}],
                    "address": {"line": ["1 Main St"], "city": "X"},
                    "period": {"start": "2020-01-01"}
                })
            })
            .collect();
        json!({"resourceType": "Patient", "contact": contacts})
    }

    /// The configured budget reaches the evaluator: a resource that runs it
    /// out is reported invalid, with the constraints that did not run.
    #[tokio::test]
    async fn a_resource_that_runs_out_the_constraint_budget_is_an_error() {
        let config = ValidationConfig {
            constraint_budget_ms: 1,
            ..Default::default()
        };
        let service = ValidationService::from_config(&config, None, FhirVersion::R4);
        let issues = service
            .validate_resource(FhirVersion::R4, &patient(3000), Vec::new(), None)
            .await;

        assert!(has_errors(&issues), "{issues:?}");
        assert!(
            issues.iter().any(|issue| {
                issue.path == "Patient"
                    && issue
                        .message
                        .contains("FHIRPath constraints were not evaluated")
                    && issue.message.contains("(1 ms)")
            }),
            "{issues:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn only_a_large_resource_leaves_the_worker() {
        assert!(!runs_off_the_async_workers(&patient(10)));
        assert!(runs_off_the_async_workers(&patient(1000)));
    }

    #[tokio::test]
    async fn nothing_leaves_a_current_thread_runtime() {
        assert!(!runs_off_the_async_workers(&patient(1000)));
    }

    /// With one worker, a task validating a large resource used to be the
    /// only thing that worker did until it finished (#3207). Another task
    /// now keeps running meanwhile.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn other_tasks_run_while_a_large_resource_is_validated() {
        let service = Arc::new(ValidationService::new());
        let ticks = Arc::new(AtomicUsize::new(0));
        let ticker = tokio::spawn({
            let ticks = Arc::clone(&ticks);
            async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    ticks.fetch_add(1, Ordering::Relaxed);
                }
            }
        });

        let resource = patient(1500);
        let (issues, took, ticked) = tokio::spawn({
            let ticks = Arc::clone(&ticks);
            async move {
                let before = ticks.load(Ordering::Relaxed);
                let started = Instant::now();
                let issues = service
                    .validate_resource(FhirVersion::R4, &resource, Vec::new(), None)
                    .await;
                let took = started.elapsed();
                (issues, took, ticks.load(Ordering::Relaxed) - before)
            }
        })
        .await
        .unwrap();
        ticker.abort();

        assert_eq!(issues, vec![], "the resource is valid");
        assert!(
            took < Duration::from_millis(20) || ticked > 0,
            "no other task ran in the {took:?} the validation took"
        );
    }
}

#[cfg(test)]
mod remote_terminology_redaction_tests {
    use super::*;

    /// A terminology-server failure reaches the client in the validation
    /// OperationOutcome, so its message must not carry the configured URL's
    /// credentials or query (#2149).
    fn assert_redacted(message: &str, host: &str) {
        assert!(!message.contains("SECRET"), "credential leaked: {message}");
        assert!(message.contains(host), "host missing: {message}");
    }

    #[tokio::test]
    async fn unreachable_server_error_omits_the_url_credentials() {
        // Port 1 on loopback refuses the connection immediately.
        let provider = RemoteTerminologyProvider::new(
            "http://tx:PASS-SECRET@127.0.0.1:1?token=QUERY-SECRET".to_string(),
            Duration::from_secs(5),
        );
        let err = provider
            .validate_code(
                "http://hl7.org/fhir/ValueSet/administrative-gender",
                &CodedValue::Code("male".to_string()),
            )
            .await
            .expect_err("nothing listens on port 1");
        assert_redacted(err.message(), "127.0.0.1:1");
    }

    #[tokio::test]
    async fn error_status_message_omits_the_url_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app =
            axum::Router::new().fallback(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE });
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let provider = RemoteTerminologyProvider::new(
            format!("http://tx:PASS-SECRET@{addr}/fhir"),
            Duration::from_secs(5),
        );
        let err = provider
            .validate_code(
                "http://hl7.org/fhir/ValueSet/administrative-gender",
                &CodedValue::Code("male".to_string()),
            )
            .await
            .expect_err("the server answers 503");
        assert_redacted(err.message(), &addr.to_string());
        assert!(err.message().contains("503"), "{}", err.message());
    }
}

#[cfg(test)]
mod xml_element_order_tests {
    use super::*;

    /// `HFS_VALIDATION_XML_ELEMENT_ORDER` sets the severity of the XML
    /// reader's out-of-order issues (`off` drops them) and touches no other
    /// issue.
    #[test]
    fn the_setting_decides_the_severity_of_order_issues() {
        let issues = || {
            vec![
                ValidationError::new(
                    ErrorKind::ElementOrder,
                    "Patient.name.0".into(),
                    "Element 'name' is out of order (found after gender)".into(),
                ),
                ValidationError::new(
                    ErrorKind::PrimitiveValue,
                    "Patient.birthDate".into(),
                    "not a date".into(),
                ),
            ]
        };
        let severities = |order: &str| {
            let config = ValidationConfig {
                xml_element_order: order.into(),
                terminology: "off".into(),
                ..Default::default()
            };
            ValidationService::from_config(&config, None, FhirVersion::R4)
                .xml_parse_issues(issues())
                .into_iter()
                .map(|i| (i.kind, i.severity))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            severities("error"),
            [
                (ErrorKind::ElementOrder, Severity::Error),
                (ErrorKind::PrimitiveValue, Severity::Error)
            ]
        );
        assert_eq!(
            severities("warning"),
            [
                (ErrorKind::ElementOrder, Severity::Warning),
                (ErrorKind::PrimitiveValue, Severity::Error)
            ]
        );
        assert_eq!(
            severities("off"),
            [(ErrorKind::PrimitiveValue, Severity::Error)]
        );
        // The service's own default is the HL7 validator's: an error.
        assert_eq!(
            ValidationService::default()
                .xml_parse_issues(issues())
                .into_iter()
                .map(|i| i.severity)
                .collect::<Vec<_>>(),
            [Severity::Error, Severity::Error]
        );
    }
}
