//! The package manager: plans, installs and removes FHIR packages.
//!
//! # Where resources go
//!
//! | Resources | Target |
//! |---|---|
//! | CodeSystem, ValueSet, ConceptMap | the terminology server's `/import` when `HFS_TERMINOLOGY_SERVER` is set (option `terminology: hfs` keeps them here, `both` writes both), else this server |
//! | everything else (StructureDefinition, SearchParameter, CapabilityStatement, OperationDefinition, ImplementationGuide, Questionnaire, NamingSystem, StructureMap, …) | this server's storage |
//! | examples (`package/example/`, or IG-declared) | skipped unless `includeExamples` |
//!
//! StructureDefinitions are registered in the validator's profile registry
//! as they are written (and replayed from storage at every start, like any
//! stored profile), so `$validate` against an installed profile works
//! immediately and after a restart. SearchParameters become active through
//! storage's own registry hook; existing data needs `$reindex` to be
//! searchable by them, which the install report says.
//!
//! # Ownership
//!
//! Every written resource is recorded against the package
//! ([`PackageStore`]). A key another package also wrote is *shared*; a key
//! that existed before any package touched it is *pre-existing* — except
//! that on this server a stored resource with the package resource's own
//! canonical url and version is the same artifact (loaded by hand earlier)
//! and is adopted, while on the terminology server anything already loaded
//! under the same url|version stays pre-existing. Uninstall
//! deletes only keys that are neither, unregisters deleted profiles (and
//! re-registers another package's profile with the same canonical), and
//! deletes the package's terminology from the terminology server.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures::StreamExt;
use helios_audit::{AuditAction, AuditEventBuilder, AuditSink};
use helios_fhir::FhirVersion;
use helios_persistence::core::{
    OwnedPackageResource, PackageRecord, PackageResourceRecord, PackageStore, ResourceStorage,
    ResourceWrite, TARGET_HFS, TARGET_HTS, WriteEvent, WriteObserver, WriteObservers,
};
use helios_persistence::error::{ResourceError, StorageError};
use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{info, warn};

use super::hts::{HtsClient, ImportOutcome};
use super::jobs::{DiscardRefusal, Job, JobKind, JobStatus, JobTable, JobView, PreviewEnd};
use super::registry::{Registry, RegistrySource};
use super::resolver::{InstallMode, NodeAction, Plan, PlanNode, PlanRequest, resolve};
use super::tarball::{Limits, Manifest, PackageEntry, ParsedPackage, parse_package};
use super::version::{DependencyPolicy, Range};
use crate::config::{PackageConfig, ServerConfig};
use crate::explain::{ErrorCode, Explained, ReleaseFit};
use crate::validation::ValidationService;

/// Terminology resource types (routed to the terminology server).
const TERMINOLOGY_TYPES: &[&str] = &["CodeSystem", "ValueSet", "ConceptMap"];
/// Ownership rows buffered before a registry write.
const ROW_FLUSH: usize = 250;
/// Resources per terminology `/import` call.
const HTS_CHUNK_RESOURCES: usize = 200;
/// Bytes per terminology `/import` call.
const HTS_CHUNK_BYTES: usize = 8 * 1024 * 1024;
/// Conflicts listed per package in a plan report.
const MAX_CONFLICTS: usize = 200;

/// Where terminology resources are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TerminologyTarget {
    /// The terminology server when configured, else this server.
    #[default]
    Auto,
    /// Always this server.
    Hfs,
    /// The terminology server and this server.
    Both,
}

/// What [`PackageManager::ensure_core_terminology`] did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoreTerminologyReport {
    /// `name#version` of the core package.
    pub package: String,
    /// Its terminology resources.
    pub total: usize,
    /// Resources sent (those the terminology server did not have).
    pub sent: usize,
    /// Per-resource errors the terminology server reported.
    pub errors: Vec<String>,
}

/// Install options.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InstallOptions {
    /// Also write example resources.
    pub include_examples: bool,
    /// Resolve and install dependencies.
    pub include_dependencies: bool,
    /// Upgrade (replace installed versions) or side by side.
    pub mode: InstallMode,
    /// How dependency versions are matched.
    pub dependency_policy: DependencyPolicy,
    /// Dependencies not to install.
    pub skip: Vec<String>,
    /// Where terminology goes.
    pub terminology: TerminologyTarget,
    /// Retry: only these items of these packages (`name#version` → the
    /// package paths of the items; an empty list = the whole package).
    /// Set by `POST /admin/packages/jobs/{id}/retry`; empty for a normal
    /// install.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub retry_only: BTreeMap<String, Vec<String>>,
}

impl Default for InstallOptions {
    fn default() -> Self {
        Self {
            include_examples: false,
            include_dependencies: true,
            mode: InstallMode::Upgrade,
            dependency_policy: DependencyPolicy::Newer,
            skip: Vec::new(),
            terminology: TerminologyTarget::Auto,
            retry_only: BTreeMap::new(),
        }
    }
}

/// `POST /admin/packages` body.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    /// `name#version`, or just `name` for the latest.
    #[serde(default)]
    pub package: Option<String>,
    /// Package name (alternative to `package`).
    #[serde(default)]
    pub name: Option<String>,
    /// Version (alternative to `package`).
    #[serde(default)]
    pub version: Option<String>,
    /// Plan only.
    #[serde(default)]
    pub dry_run: bool,
    /// Options.
    #[serde(default)]
    pub options: InstallOptions,
    /// The preview (plan job) this install continues, when it came from
    /// one: an install from a discarded preview is refused
    /// ([`ErrorCode::PreviewDiscarded`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_job: Option<String>,
}

impl InstallRequest {
    /// `(name, version)` from either form.
    pub fn target(&self) -> Result<(String, Option<String>), String> {
        if let Some(spec) = self.package.as_deref().filter(|s| !s.trim().is_empty()) {
            return parse_spec(spec);
        }
        match self.name.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(name) => {
                let version = self
                    .version
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(str::to_string);
                check_spec(name.trim(), version.as_deref())?;
                Ok((name.trim().to_string(), version))
            }
            None => Err("name the package: `package: \"name#version\"` or `name`/`version`".into()),
        }
    }
}

/// Parses `name#version`, `name@version` or `name`.
pub fn parse_spec(spec: &str) -> Result<(String, Option<String>), String> {
    let spec = spec.trim();
    let (name, version) = match spec.split_once(['#', '@']) {
        Some((n, v)) => (n.trim(), Some(v.trim()).filter(|v| !v.is_empty())),
        None => (spec, None),
    };
    check_spec(name, version)?;
    Ok((name.to_string(), version.map(str::to_string)))
}

fn check_spec(name: &str, version: Option<&str>) -> Result<(), String> {
    if !super::tarball::valid_package_name(name) {
        return Err(format!("invalid package name '{name}'"));
    }
    if let Some(v) = version
        && !super::tarball::valid_package_version(v)
    {
        return Err(format!("invalid package version '{v}'"));
    }
    Ok(())
}

/// Why a request was refused before a job started.
#[derive(Debug, Clone, PartialEq)]
pub enum ManagerError {
    /// Bad input (400).
    Invalid(String),
    /// Unknown package (404).
    NotFound(String),
    /// Refused because of state (409): dependents, a running job.
    Conflict(String),
    /// Refused because of state (409), with the cause explained (code and
    /// details on the OperationOutcome issue): a discarded preview.
    Refused(String, Explained),
    /// Storage or I/O failure (500).
    Internal(String),
}

impl std::fmt::Display for ManagerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m)
            | Self::NotFound(m)
            | Self::Conflict(m)
            | Self::Refused(m, _)
            | Self::Internal(m) => f.write_str(m),
        }
    }
}

/// The refusal for continuing or retrying the preview `view` that is over:
/// discarded, installed from (consumed) or replaced (superseded).
fn closed_error(view: &JobView) -> ManagerError {
    let (code, by_key, by, at) = if let Some(by) = &view.consumed_by {
        (
            ErrorCode::PreviewConsumed,
            "consumedBy",
            by,
            view.consumed_at,
        )
    } else if let Some(by) = &view.superseded_by {
        (
            ErrorCode::PreviewSuperseded,
            "supersededBy",
            by,
            view.superseded_at,
        )
    } else {
        return discarded_error(view);
    };
    let mut explained = Explained::new(code)
        .with("package", view.package.as_str())
        .with(by_key, by.as_str());
    if let Some(at) = at {
        explained = explained.with(
            "at",
            at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                .as_str(),
        );
    }
    let what = if code == ErrorCode::PreviewConsumed {
        "was already installed from (install job"
    } else {
        "was replaced by a newer preview (job"
    };
    ManagerError::Refused(
        format!(
            "the preview of {} (job {}) {what} {by}); nothing more can be installed from it — \
             start a new preview instead",
            view.package, view.id
        ),
        explained,
    )
}

/// `name#version` (or `name`) → (name, version).
fn split_label(label: &str) -> (&str, Option<&str>) {
    match label.split_once('#') {
        Some((n, v)) if !v.is_empty() => (n, Some(v)),
        Some((n, _)) => (n, None),
        None => (label, None),
    }
}

/// The package a plan resolved to: its root (`result.plan.root`) when known,
/// else its label.
fn plan_target(view: &JobView) -> (String, Option<String>) {
    let root = view
        .result
        .as_ref()
        .and_then(|r| r.pointer("/plan/root"))
        .and_then(Value::as_str)
        .unwrap_or(view.package.as_str());
    let (n, v) = split_label(root);
    let (ln, lv) = split_label(&view.package);
    let name = if n.is_empty() { ln } else { n };
    (name.to_string(), v.or(lv).map(str::to_string))
}

/// Whether the plan `plan` previews an install of `name` (`version`, when
/// both sides know it).
fn plan_matches(plan: &JobView, name: &str, version: Option<&str>) -> bool {
    let (n, v) = plan_target(plan);
    n == name && (v.is_none() || version.is_none() || v.as_deref() == version)
}

/// The refusal for continuing or retrying the discarded preview `view`.
fn discarded_error(view: &JobView) -> ManagerError {
    let when = view
        .discarded_at
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default();
    let mut explained =
        Explained::new(ErrorCode::PreviewDiscarded).with("package", view.package.as_str());
    if !when.is_empty() {
        explained = explained.with("discardedAt", when.as_str());
    }
    if let Some(by) = &view.discarded_by {
        explained = explained.with("discardedBy", by.as_str());
    }
    ManagerError::Refused(
        format!(
            "the preview of {} (job {}) was discarded{}; nothing can be installed from it — \
             start a new preview instead",
            view.package,
            view.id,
            if when.is_empty() {
                String::new()
            } else {
                format!(" at {when}")
            }
        ),
        explained,
    )
}

impl From<StorageError> for ManagerError {
    fn from(e: StorageError) -> Self {
        Self::Internal(e.to_string())
    }
}

/// Everything the manager needs from the server.
pub struct ManagerDeps {
    /// Resource storage.
    pub storage: Arc<dyn ResourceStorage>,
    /// Registry persistence.
    pub store: Arc<dyn PackageStore>,
    /// Validator (profile registry).
    pub validation: Arc<ValidationService>,
    /// Post-commit write observers (dashboard counters).
    pub observers: Arc<WriteObservers>,
    /// Audit sink, when auditing is on.
    pub audit: Option<Arc<dyn AuditSink>>,
    /// AuditEvent source observer.
    pub audit_source: String,
}

/// The package manager.
pub struct PackageManager {
    deps: ManagerDeps,
    registry: Registry,
    hts: Option<HtsClient>,
    /// The server's default FHIR release: what a tenant without an endpoint
    /// installs into, and the release of the core terminology.
    fhir_version: FhirVersion,
    /// The endpoints, to install into the FHIR release of the endpoint that
    /// owns a tenant (FHIR server manager).
    endpoints: Option<Arc<helios_endpoints::EndpointRegistry>>,
    default_tenant: String,
    config: PackageConfig,
    jobs: Arc<JobTable>,
    install_lock: tokio::sync::Mutex<()>,
    /// Cluster-wide install lock and job mirror (shared database), when the
    /// storage backend provides one.
    coordinator: Option<Arc<dyn helios_persistence::core::package_jobs::PackageJobCoordinator>>,
    /// `true` once the core terminology is known to be on the terminology
    /// server (see [`PackageManager::ensure_core_terminology`]); the lock
    /// keeps the startup sync and an install from sending it twice.
    core_synced: tokio::sync::Mutex<bool>,
}

/// The cache directory for a server configuration.
pub fn cache_dir(config: &ServerConfig) -> std::path::PathBuf {
    if let Some(dir) = &config.packages.cache_dir {
        return dir.clone();
    }
    if let Some(url) = config.database_url.as_deref()
        && config.storage_backend.starts_with("sqlite")
        && !url.contains("://")
        && url != ":memory:"
        && let Some(parent) = std::path::Path::new(url).parent()
    {
        let base = if parent.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            parent
        };
        return base.join("packages");
    }
    // No SQLite file to sit next to (PostgreSQL etc.): the container images
    // mount their writable volume at `/data`; `./data` is under the read-only
    // `/app` there.
    config
        .data_dir
        .clone()
        .unwrap_or_else(|| {
            let volume = std::path::Path::new("/data");
            if volume.is_dir() {
                volume.to_path_buf()
            } else {
                std::path::PathBuf::from("./data")
            }
        })
        .join("packages")
}

/// The package manager's terminology client: the server's installed
/// terminology service (embedded, or remote with its token), else the
/// remote `HFS_TERMINOLOGY_SERVER` with `HFS_TERMINOLOGY_SERVER_TOKEN`.
fn package_terminology(config: &ServerConfig) -> Option<HtsClient> {
    let installed = crate::terminology::server_terminology().is_some();
    crate::terminology::terminology_for(
        config.terminology_server.as_deref(),
        crate::terminology::TxCaller::Packages,
    )
    .map(|(label, service)| {
        if installed
            && (config.terminology_server.is_none()
                || crate::terminology::server_terminology_url().as_deref()
                    == config.terminology_server.as_deref())
        {
            HtsClient::from_service(label, service)
        } else {
            HtsClient::new(&label).with_token(config.packages.terminology_token.as_ref())
        }
    })
}

impl PackageManager {
    /// The installed-package registry (which resources each package wrote).
    pub fn package_store(&self) -> Arc<dyn PackageStore> {
        Arc::clone(&self.deps.store)
    }

    /// Builds the manager for a server configuration.
    pub fn new(config: &ServerConfig, deps: ManagerDeps) -> Self {
        let limits = Limits {
            max_compressed: config.packages.max_size,
            max_unpacked: config.packages.max_unpacked,
            max_entry: config.packages.max_entry,
            ..Limits::default()
        };
        let marketplace = config
            .packages
            .registry
            .is_online()
            .then(|| config.packages.marketplace_url.clone())
            .flatten();
        Self {
            registry: Registry::new(
                config.packages.registry.clone(),
                marketplace,
                cache_dir(config),
                limits,
            ),
            hts: package_terminology(config),
            fhir_version: config.default_fhir_version,
            endpoints: None,
            default_tenant: config.default_tenant.clone(),
            config: config.packages.clone(),
            deps,
            jobs: Arc::new(JobTable::default()),
            install_lock: tokio::sync::Mutex::new(()),
            coordinator: None,
            core_synced: tokio::sync::Mutex::new(false),
        }
    }

    /// Installs into the FHIR release of the endpoint that owns the tenant
    /// (a tenant no endpoint owns uses the server default).
    pub fn with_endpoints(mut self, registry: Arc<helios_endpoints::EndpointRegistry>) -> Self {
        self.endpoints = Some(registry);
        self
    }

    /// The FHIR release packages of `tenant` install into: its endpoint's
    /// release when this binary has it, else the server default.
    pub fn fhir_version_for(&self, tenant: &str) -> FhirVersion {
        self.endpoints
            .as_ref()
            .and_then(|registry| {
                let snapshot = registry.snapshot();
                snapshot
                    .by_tenant(tenant)
                    .and_then(|e| crate::endpoint::fhir_version_of(e.spec.fhir_version))
            })
            .unwrap_or(self.fhir_version)
    }

    /// Coordinates package jobs with the other instances of a cluster through
    /// the shared database: one install at a time cluster-wide, and every
    /// job visible (and cancellable) from every instance.
    pub fn with_coordinator(
        mut self,
        coordinator: Arc<dyn helios_persistence::core::package_jobs::PackageJobCoordinator>,
        instance_id: String,
    ) -> Self {
        self.jobs
            .attach_mirror(Arc::clone(&coordinator), instance_id);
        self.coordinator = Some(coordinator);
        self
    }

    /// Takes the cluster-wide install lock `key` (no-op on one instance). A
    /// failure to take it is logged and the job proceeds on the per-process
    /// lock alone, as before clustering.
    async fn cluster_lock(
        &self,
        job: Option<&Job>,
        key: i32,
    ) -> Option<Box<dyn helios_persistence::core::package_jobs::InstallLockGuard>> {
        let coordinator = self.coordinator.as_ref()?;
        match coordinator.lock_installs(key).await {
            Ok(guard) => Some(guard),
            Err(e) => {
                warn!(error = %e, "cluster package lock unavailable; serializing on this instance only");
                if let Some(job) = job {
                    job.log(format!("cluster package lock unavailable: {e}"));
                }
                None
            }
        }
    }

    /// The registry client.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Whether the admin API and page are enabled (`HFS_ADMIN_UI`).
    pub fn admin_enabled(&self) -> bool {
        self.config.admin_ui
    }

    /// The default tenant.
    pub fn default_tenant(&self) -> &str {
        &self.default_tenant
    }

    /// The job table.
    pub fn jobs(&self) -> &JobTable {
        &self.jobs
    }

    /// The public configuration summary (`GET /admin/packages/config`).
    pub fn config_view(&self) -> Value {
        json!({
            "adminEnabled": self.config.admin_ui,
            "registry": self.registry.mode().label(),
            "registrySources": self.registry.mode().sources(),
            "online": self.registry.mode().is_online(),
            "marketplace": self.registry.marketplace_enabled(),
            "terminologyServer": self.hts.as_ref().map(|h| h.base().to_string()),
            "fhirVersion": self.fhir_version.as_str(),
            "supportedFhirVersions": helios_fhir::FhirVersion::enabled_versions()
                .iter()
                .map(|v| v.as_str())
                .collect::<Vec<_>>(),
            "maxSize": self.config.max_size,
            "maxUnpacked": self.config.max_unpacked,
            "startupPackages": self.config.startup,
            "cacheDir": self.registry.cache_dir().display().to_string(),
        })
    }

    fn release(&self) -> String {
        release_of(self.fhir_version)
    }

    fn ctx(tenant: &str) -> TenantContext {
        TenantContext::new(TenantId::new(tenant), TenantPermissions::full_access())
    }

    // ---------------------------------------------------------------- reads

    /// Installed packages with their counts.
    pub async fn list(&self, tenant: &str) -> Result<Vec<Value>, ManagerError> {
        let packages = self.deps.store.list_packages(tenant).await?;
        let all = self.deps.store.package_resources(tenant, None).await?;
        let mut owned: HashMap<(String, String), usize> = HashMap::new();
        for r in &all {
            *owned
                .entry((r.package_name.clone(), r.package_version.clone()))
                .or_default() += 1;
        }
        let dependents = dependents_index(&packages);
        Ok(packages
            .iter()
            .map(|p| {
                let key = format!("{}#{}", p.name, p.version);
                package_json(
                    p,
                    owned
                        .get(&(p.name.clone(), p.version.clone()))
                        .copied()
                        .unwrap_or(0),
                    dependents.get(&key).cloned().unwrap_or_default(),
                )
            })
            .collect())
    }

    /// One package with its resources grouped by type.
    pub async fn detail(
        &self,
        tenant: &str,
        name: &str,
        version: &str,
        with_resources: bool,
    ) -> Result<Value, ManagerError> {
        let Some(p) = self.deps.store.get_package(tenant, name, version).await? else {
            return Err(ManagerError::NotFound(format!(
                "{name}#{version} is not installed"
            )));
        };
        let packages = self.deps.store.list_packages(tenant).await?;
        let all = self.deps.store.package_resources(tenant, None).await?;
        let mut owners: HashMap<(String, String, String), Vec<String>> = HashMap::new();
        for r in &all {
            owners
                .entry(r.resource.key())
                .or_default()
                .push(format!("{}#{}", r.package_name, r.package_version));
        }
        let mine: Vec<&OwnedPackageResource> = all
            .iter()
            .filter(|r| r.package_name == name && r.package_version == version)
            .collect();
        let key = format!("{name}#{version}");
        let dependents = dependents_index(&packages).remove(&key).unwrap_or_default();
        let mut out = package_json(&p, mine.len(), dependents);
        let mut by_type: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut summary: BTreeMap<String, BTreeMap<&str, u64>> = BTreeMap::new();
        for r in &mine {
            let row = &r.resource;
            let shared_with: Vec<String> = owners
                .get(&row.key())
                .map(|o| o.iter().filter(|k| **k != key).cloned().collect())
                .unwrap_or_default();
            *summary
                .entry(row.resource_type.clone())
                .or_default()
                .entry(row.target.as_str())
                .or_default() += 1;
            if with_resources {
                by_type
                    .entry(row.resource_type.clone())
                    .or_default()
                    .push(json!({
                        "target": row.target,
                        "id": if row.target == TARGET_HFS { Value::from(row.resource_id.clone()) } else { Value::Null },
                        "url": row.url,
                        "version": row.version,
                        "preexisting": row.preexisting,
                        "sharedWith": shared_with,
                    }));
            }
        }
        out["resourceSummary"] = json!(summary);
        if with_resources {
            out["resources"] = json!(by_type);
        }
        Ok(out)
    }

    // ---------------------------------------------------------------- jobs

    /// Starts a plan (dry run) or install job.
    pub fn start_install(
        self: &Arc<Self>,
        tenant: &str,
        request: InstallRequest,
        requested_by: Option<String>,
    ) -> Result<Arc<Job>, ManagerError> {
        let (name, version) = request.target().map_err(ManagerError::Invalid)?;
        let label = match &version {
            Some(v) => format!("{name}#{v}"),
            None => name.clone(),
        };
        let kind = if request.dry_run {
            JobKind::Plan
        } else {
            JobKind::Install
        };
        let job = self.jobs.create(
            kind,
            &label,
            tenant,
            serde_json::to_value(&request).unwrap_or(Value::Null),
            requested_by.clone(),
        );
        let fhir = self.fhir_version_for(tenant);
        let plan_job = request.plan_job.clone().filter(|id| !id.is_empty());
        job.update(|s| {
            s.fhir_version = Some(fhir.as_str().to_string());
            s.plan_job = plan_job.clone();
        });
        // The previews this job ends: a re-plan replaces the preview it
        // names; an install consumes the preview it continues and replaces
        // every other open preview of the same package of the tenant.
        let mut ends: Vec<(String, PreviewEnd)> = Vec::new();
        if let Some(id) = &plan_job {
            ends.push((
                id.clone(),
                if kind == JobKind::Plan {
                    PreviewEnd::Superseded
                } else {
                    PreviewEnd::Consumed
                },
            ));
        }
        if kind == JobKind::Install {
            let me = job.view().id;
            for other in self.jobs.list() {
                if other.kind == JobKind::Plan
                    && other.id != me
                    && other.tenant == tenant
                    && other.status.is_terminal()
                    && !other.preview_closed()
                    && plan_job.as_deref() != Some(other.id.as_str())
                    && plan_matches(&other, &name, version.as_deref())
                {
                    ends.push((other.id, PreviewEnd::Superseded));
                }
            }
        }
        let me = job.view().id;
        let mut remote = Vec::new();
        for (id, end) in ends {
            // Superseded by the preview this install continues, when there
            // is one; else by the new job itself.
            let by = match (end, &plan_job) {
                (PreviewEnd::Superseded, Some(p)) if kind == JobKind::Install => p.clone(),
                _ => me.clone(),
            };
            match self.jobs.get(&id) {
                Some(local) => {
                    local.end_preview(end, &by);
                }
                None => remote.push((id, end, by)),
            }
        }
        let this = Arc::clone(self);
        let tenant = tenant.to_string();
        let handle = Arc::clone(&job);
        tokio::spawn(async move {
            for (id, end, by) in remote {
                this.jobs.end_preview_shared(&id, end, &by).await;
            }
            if kind == JobKind::Plan {
                this.run_plan(&handle, &tenant, fhir, &name, version, &request.options)
                    .await;
            } else {
                this.run_install(
                    &handle,
                    &tenant,
                    fhir,
                    &name,
                    version,
                    &request.options,
                    requested_by,
                )
                .await;
            }
        });
        Ok(job)
    }

    /// Starts a job that tries the failed items of job `id` again: for each
    /// package, only the items that failed for a cause another attempt can
    /// fix (an outage of the registry, the terminology server or the
    /// database); a package that failed as a whole is installed again. The
    /// other failures (content problems) stay as they were.
    pub fn start_retry(
        self: &Arc<Self>,
        id: &str,
        requested_by: Option<String>,
    ) -> Result<Arc<Job>, ManagerError> {
        let Some(previous) = self.jobs.get(id).map(|j| j.view()) else {
            return Err(ManagerError::NotFound(format!("no package job {id}")));
        };
        if !previous.status.is_terminal() {
            return Err(ManagerError::Conflict(format!(
                "package job {id} is still running"
            )));
        }
        if previous.preview_closed() {
            return Err(closed_error(&previous));
        }
        let mut request: InstallRequest = serde_json::from_value(previous.request.clone())
            .map_err(|e| ManagerError::Invalid(format!("job {id} cannot be retried: {e}")))?;
        if previous.kind == JobKind::Plan {
            // A plan has no items: plan again.
            return self.start_install(&previous.tenant, request, requested_by);
        }
        if previous.kind != JobKind::Install {
            return Err(ManagerError::Invalid(format!(
                "only plan and install jobs can be retried (job {id} is {:?})",
                previous.kind
            )));
        }
        let retry = retry_set(&previous);
        if retry.is_empty() {
            return Err(ManagerError::Conflict(format!(
                "job {id} has no failures another attempt could fix"
            )));
        }
        request.dry_run = false;
        request.options.retry_only = retry;
        let job = self.start_install(&previous.tenant, request, requested_by)?;
        job.update(|s| s.retry_of = Some(id.to_string()));
        Ok(job)
    }

    /// Every job (as [`JobTable::list_shared`]), with the previews left
    /// over from before plans were linked to their installs read as over: a
    /// finished, open preview whose package version a later install of the
    /// same tenant finished (succeeded or with errors), or that is installed
    /// now, reads as consumed. Read time only; nothing is rewritten.
    pub async fn jobs_listed(&self) -> Vec<JobView> {
        let mut views = self.jobs.list_shared().await;
        let mut installed: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let installs: Vec<JobView> = views
            .iter()
            .filter(|v| {
                v.kind == JobKind::Install
                    && matches!(
                        v.status,
                        JobStatus::Succeeded | JobStatus::CompletedWithErrors
                    )
            })
            .cloned()
            .collect();
        for view in views.iter_mut() {
            if view.kind != JobKind::Plan || !view.status.is_terminal() || view.preview_closed() {
                continue;
            }
            let (name, version) = plan_target(view);
            let later = installs.iter().filter(|i| {
                i.tenant == view.tenant && i.created_at > view.created_at && {
                    let (n, v) = split_label(&i.package);
                    n == name && (version.is_none() || v.is_none() || v == version.as_deref())
                }
            });
            // The earliest such install is the one that followed it.
            if let Some(install) = later.min_by_key(|i| i.created_at) {
                view.consumed_by = Some(install.id.clone());
                view.consumed_at = Some(install.created_at);
                continue;
            }
            let Some(version) = version else { continue };
            if !installed.contains_key(&view.tenant) {
                let pairs = self.installed_pairs(&view.tenant).await.unwrap_or_default();
                installed.insert(view.tenant.clone(), pairs);
            }
            if installed[&view.tenant]
                .iter()
                .any(|(n, v)| *n == name && *v == version)
            {
                // Installed, by a job this server no longer lists.
                view.consumed_by = Some(String::new());
                view.consumed_at = view.finished_at.or(Some(view.created_at));
            }
        }
        views
    }

    /// Refuses an install that continues a discarded preview
    /// (`request.planJob`). A preview this server no longer knows (evicted,
    /// or from before a restart) does not block: the request names the
    /// package and options itself.
    pub async fn ensure_continuable(&self, request: &InstallRequest) -> Result<(), ManagerError> {
        let Some(id) = request.plan_job.as_deref().filter(|id| !id.is_empty()) else {
            return Ok(());
        };
        if request.dry_run {
            return Ok(());
        }
        match self.jobs.view_fresh(id).await {
            Some(view) if view.kind != JobKind::Plan => Err(ManagerError::Invalid(format!(
                "planJob {id} is not a preview (plan job)"
            ))),
            Some(view) if view.preview_closed() => Err(closed_error(&view)),
            _ => Ok(()),
        }
    }

    /// Discards the finished preview (plan job) `id`: it stays in the job
    /// list, marked `discardedAt`, and can no longer be continued or
    /// retried. Nothing is deleted — a plan wrote nothing. Idempotent;
    /// audited the first time. Install and uninstall jobs, and plans still
    /// running, are refused (`409`).
    pub async fn discard_preview(
        &self,
        id: &str,
        requested_by: Option<String>,
    ) -> Result<JobView, ManagerError> {
        match self.jobs.discard_shared(id, requested_by.as_deref()).await {
            None => Err(ManagerError::NotFound(format!("no package job {id}"))),
            Some(Err(DiscardRefusal::Running)) => Err(ManagerError::Conflict(format!(
                "the preview {id} is still being planned; cancel it (DELETE \
                 /admin/packages/jobs/{id}) or wait for it to finish"
            ))),
            Some(Err(DiscardRefusal::NotAPreview(kind))) => {
                let kind = serde_json::to_value(kind)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                Err(ManagerError::Conflict(format!(
                    "only a preview (plan job) can be discarded; job {id} is an {kind} job, \
                     whose changes are in the package registry — remove the package to undo \
                     an install"
                )))
            }
            Some(Ok((view, now))) => {
                if now {
                    let fhir = self.fhir_version_for(&view.tenant);
                    info!(job = %view.id, package = %view.package, "package preview discarded");
                    self.audit(
                        &view.tenant,
                        fhir,
                        AuditAction::Delete,
                        "0",
                        format!(
                            "Discarded the install preview of FHIR package {} (job {}; nothing \
                             was installed)",
                            view.package, view.id
                        ),
                        &view.package,
                        requested_by.as_deref(),
                    )
                    .await;
                }
                Ok(view)
            }
        }
    }

    /// Discards every finished, not yet discarded preview (of `tenant`, when
    /// given). Returns the previews discarded now.
    pub async fn discard_previews(
        &self,
        tenant: Option<&str>,
        requested_by: Option<String>,
    ) -> Vec<JobView> {
        let mut out = Vec::new();
        for view in self.jobs.list_shared().await {
            if view.kind != JobKind::Plan
                || !view.status.is_terminal()
                || view.preview_closed()
                || tenant.is_some_and(|t| t != view.tenant)
            {
                continue;
            }
            if let Ok(view) = self.discard_preview(&view.id, requested_by.clone()).await {
                out.push(view);
            }
        }
        out
    }

    /// Starts an uninstall job after checking dependents.
    pub async fn start_uninstall(
        self: &Arc<Self>,
        tenant: &str,
        name: &str,
        version: &str,
        requested_by: Option<String>,
    ) -> Result<Arc<Job>, ManagerError> {
        if self
            .deps
            .store
            .get_package(tenant, name, version)
            .await?
            .is_none()
        {
            return Err(ManagerError::NotFound(format!(
                "{name}#{version} is not installed"
            )));
        }
        let packages = self.deps.store.list_packages(tenant).await?;
        let key = format!("{name}#{version}");
        if let Some(dependents) = dependents_index(&packages).get(&key)
            && !dependents.is_empty()
        {
            return Err(ManagerError::Conflict(format!(
                "{key} is required by {}; remove those first",
                dependents.join(", ")
            )));
        }
        let job = self.jobs.create(
            JobKind::Uninstall,
            &key,
            tenant,
            json!({"package": key}),
            requested_by.clone(),
        );
        let fhir = self.fhir_version_for(tenant);
        job.update(|s| s.fhir_version = Some(fhir.as_str().to_string()));
        let this = Arc::clone(self);
        let (tenant, name, version) = (tenant.to_string(), name.to_string(), version.to_string());
        let handle = Arc::clone(&job);
        tokio::spawn(async move {
            this.run_uninstall(&handle, &tenant, fhir, &name, &version, requested_by)
                .await;
        });
        Ok(job)
    }

    /// Stores an uploaded archive in the cache.
    pub fn accept_upload(&self, bytes: &[u8]) -> Result<Manifest, ManagerError> {
        // A full read validates every entry (paths, sizes, JSON) before the
        // archive is kept.
        let parsed = parse_package(bytes, self.registry.limits())
            .map_err(|e| ManagerError::Invalid(e.to_string()))?;
        self.registry
            .store(bytes)
            .map_err(ManagerError::Internal)
            .map(|_| parsed.manifest)
    }

    async fn installed_pairs(&self, tenant: &str) -> Result<Vec<(String, String)>, String> {
        Ok(self
            .deps
            .store
            .list_packages(tenant)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| p.status == "installed")
            .map(|p| (p.name, p.version))
            .collect())
    }

    async fn make_plan(
        &self,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: Option<String>,
        options: &InstallOptions,
    ) -> Result<Plan, String> {
        let installed = self.installed_pairs(tenant).await?;
        let request = PlanRequest {
            name: name.to_string(),
            version,
            mode: options.mode,
            policy: options.dependency_policy,
            include_dependencies: options.include_dependencies,
            skip: options.skip.iter().cloned().collect(),
            fhir_release: release_of(fhir),
        };
        resolve(&request, &installed, &RegistrySource(&self.registry)).await
    }

    fn routes_terminology_to_hts(&self, options: &InstallOptions) -> bool {
        self.hts.is_some() && options.terminology != TerminologyTarget::Hfs
    }

    fn routes_terminology_to_hfs(&self, options: &InstallOptions) -> bool {
        self.hts.is_none() || options.terminology != TerminologyTarget::Auto
    }

    /// Splits a package's entries into HFS writes, terminology-server writes,
    /// skipped examples and resources whose type the endpoint's FHIR release
    /// does not have (skipped with a warning: typically an example or a
    /// comparison artifact for another release, as subscriptions-backport.r4
    /// ships an R4B SubscriptionStatus example).
    fn classify<'a>(
        &self,
        parsed: &'a ParsedPackage,
        options: &InstallOptions,
        fhir: FhirVersion,
    ) -> Classified<'a> {
        let mut out = Classified::default();
        for e in &parsed.entries {
            if e.example && !options.include_examples {
                out.examples.push(e);
                continue;
            }
            if !crate::fhir_types::is_valid_resource_type_for_version(&e.resource_type, fhir) {
                out.other_version.push(e);
                continue;
            }
            let terminology = TERMINOLOGY_TYPES.contains(&e.resource_type.as_str());
            if terminology && self.routes_terminology_to_hts(options) {
                out.hts.push(e);
                if self.routes_terminology_to_hfs(options) {
                    out.hfs.push(e);
                }
            } else {
                out.hfs.push(e);
            }
        }
        // Terminology in dependency order: systems before sets before maps.
        out.hts.sort_by_key(|e| {
            TERMINOLOGY_TYPES
                .iter()
                .position(|t| *t == e.resource_type)
                .unwrap_or(9)
        });
        out
    }

    async fn run_plan(
        &self,
        job: &Job,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: Option<String>,
        options: &InstallOptions,
    ) {
        job.start();
        job.phase("resolving dependencies");
        let plan = match self.make_plan(tenant, fhir, name, version, options).await {
            Ok(plan) => plan,
            Err(e) => {
                job.error_explained(name, "plan", e.clone(), plan_failure(name, &e));
                job.finish(JobStatus::Failed, Some(json!({"error": e})));
                return;
            }
        };
        job.update(|s| s.packages_total = plan.install_order.len() as u64);
        surface_plan_warnings_for(job, &plan, fhir);
        let owners = match self.owner_map(tenant).await {
            Ok(o) => o,
            Err(e) => {
                job.error_explained(
                    name,
                    "plan",
                    e.clone(),
                    Explained::new(ErrorCode::StorageError),
                );
                job.finish(JobStatus::Failed, Some(json!({"error": e})));
                return;
            }
        };
        let mut reports = Vec::new();
        let (mut total_hfs, mut total_hts, mut total_examples, mut total_other) =
            (0u64, 0u64, 0u64, 0u64);
        for key in &plan.install_order {
            let node = plan.node(key).expect("planned node");
            let version = node.version.clone().unwrap_or_default();
            job.update(|s| s.current = Some(key.clone()));
            job.phase(format!("reading {key}"));
            let report = match self.registry.fetch(&node.name, &version).await {
                Ok((bytes, fetch)) => {
                    let limits = *self.registry.limits();
                    match tokio::task::spawn_blocking(move || parse_package(&bytes, &limits)).await
                    {
                        Ok(Ok(parsed)) => {
                            let c = self.classify(&parsed, options, fhir);
                            total_hfs += c.hfs.len() as u64;
                            total_hts += c.hts.len() as u64;
                            total_examples += c.examples.len() as u64;
                            total_other += c.other_version.len() as u64;
                            let conflicts = self
                                .conflicts(tenant, &node.name, &version, &c.hfs, &owners, options)
                                .await;
                            json!({
                                "package": key,
                                "name": node.name,
                                "version": version,
                                "action": node.action,
                                "title": parsed.manifest.title,
                                "fhirVersions": parsed.manifest.fhir_versions,
                                "fhirFit": fit_label(crate::explain::release_fit(&parsed.manifest.fhir_versions, &release_of(fhir))),
                                "size": parsed.size,
                                "sha1": parsed.sha1,
                                "source": fetch.source,
                                "counts": {
                                    "hfs": type_counts(&c.hfs),
                                    "hts": type_counts(&c.hts),
                                    "examplesSkipped": type_counts(&c.examples),
                                    "otherVersionSkipped": type_counts(&c.other_version),
                                },
                                "searchParameters": c.hfs.iter().filter(|e| e.resource_type == "SearchParameter").count(),
                                "unreadable": parsed.skipped.len(),
                                // Kept for older readers: the types skipped
                                // because the endpoint's release lacks them.
                                "unsupportedTypes": c.other_version.iter()
                                    .map(|e| e.resource_type.clone())
                                    .collect::<BTreeSet<_>>(),
                                "otherVersionItems": c.other_version.iter().take(50)
                                    .map(|e| other_version_problem(e, fhir).details_json())
                                    .collect::<Vec<_>>(),
                                "conflicts": conflicts,
                            })
                        }
                        Ok(Err(e)) => {
                            json!({"package": key, "error": e.to_string(), "code": ErrorCode::UnreadableEntry})
                        }
                        Err(e) => {
                            json!({"package": key, "error": e.to_string(), "code": ErrorCode::Unknown})
                        }
                    }
                }
                Err(e) => {
                    json!({"package": key, "error": e, "code": crate::explain::classify_registry_error(&e)})
                }
            };
            if let Some(e) = report.get("error").and_then(Value::as_str) {
                let code =
                    serde_json::from_value(report["code"].clone()).unwrap_or(ErrorCode::Unknown);
                job.error_explained(
                    key,
                    "package",
                    e.to_string(),
                    Explained::new(code).with("package", key.as_str()),
                );
            }
            reports.push(report);
            job.update(|s| s.packages_done += 1);
        }
        let blocked = blocking_fit(&plan, fhir);
        if let Some((message, explained)) = &blocked {
            job.error_explained(&plan.root, "plan", message.clone(), explained.clone());
        }
        let status = if job.view().errors.is_empty() {
            JobStatus::Succeeded
        } else {
            JobStatus::CompletedWithErrors
        };
        job.finish(
            status,
            Some(json!({
                "plan": plan,
                "packages": reports,
                "totals": {
                    "hfs": total_hfs,
                    "hts": total_hts,
                    "examplesSkipped": total_examples,
                    "otherVersionSkipped": total_other,
                },
                "fhirVersion": fhir.as_str(),
                "blocked": blocked.map(|(message, e)| json!({"message": message, "code": e.code, "details": e.details_json()})),
                "terminologyServer": self.hts.as_ref().map(|h| h.base().to_string()),
                "options": options,
            })),
        );
    }

    async fn owner_map(
        &self,
        tenant: &str,
    ) -> Result<HashMap<(String, String, String), Vec<String>>, String> {
        let all = self
            .deps
            .store
            .package_resources(tenant, None)
            .await
            .map_err(|e| e.to_string())?;
        let mut map: HashMap<(String, String, String), Vec<String>> = HashMap::new();
        for r in all {
            map.entry(r.resource.key())
                .or_default()
                .push(format!("{}#{}", r.package_name, r.package_version));
        }
        Ok(map)
    }

    async fn conflicts(
        &self,
        tenant: &str,
        name: &str,
        version: &str,
        hfs: &[&PackageEntry],
        owners: &HashMap<(String, String, String), Vec<String>>,
        options: &InstallOptions,
    ) -> Value {
        let key = format!("{name}#{version}");
        let mut list = Vec::new();
        let mut kinds: BTreeMap<&str, u64> = BTreeMap::new();
        let ctx = Self::ctx(tenant);
        // What is stored under each id now.
        let mut by_type: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for e in hfs {
            if let Some(id) = e.id.as_deref() {
                by_type
                    .entry(e.resource_type.as_str())
                    .or_default()
                    .push(id);
            }
        }
        let mut stored: HashMap<(String, String), Value> = HashMap::new();
        for (resource_type, ids) in by_type {
            for chunk in ids.chunks(100) {
                if let Ok(found) = self
                    .deps
                    .storage
                    .read_batch(&ctx, resource_type, chunk)
                    .await
                {
                    for r in found {
                        stored.insert(
                            (resource_type.to_string(), r.id().to_string()),
                            r.content().clone(),
                        );
                    }
                }
            }
        }
        for e in hfs {
            let Some(id) = e.id.as_deref() else { continue };
            let Some(existing) = stored.get(&(e.resource_type.clone(), id.to_string())) else {
                continue;
            };
            let k = (
                TARGET_HFS.to_string(),
                e.resource_type.clone(),
                id.to_string(),
            );
            let others: Vec<&String> = owners
                .get(&k)
                .map(|by| by.iter().filter(|o| **o != key).collect())
                .unwrap_or_default();
            let url = text_of(existing, "url");
            let kind = if e.url.is_some() && url != e.url {
                "renamed-clash"
            } else if !others.is_empty() {
                let same_name = others
                    .iter()
                    .all(|o| o.split_once('#').is_some_and(|(n, _)| n == name));
                match (same_name, options.mode) {
                    (true, InstallMode::Upgrade) => "replaces-version",
                    (true, InstallMode::SideBySide) => "renamed",
                    (false, _) => "shared",
                }
            } else if owners.contains_key(&k) {
                // Owned only by this very package (a reinstall).
                continue;
            } else if url == e.url && text_of(existing, "version") == e.version {
                "adopts"
            } else {
                "overwrites-unmanaged"
            };
            *kinds.entry(kind).or_default() += 1;
            if kind != "adopts" && list.len() < MAX_CONFLICTS {
                list.push(json!({
                    "kind": kind, "resourceType": e.resource_type, "id": id, "url": e.url,
                    "storedUrl": url, "storedVersion": text_of(existing, "version"), "owners": others,
                }));
            }
        }
        json!({"counts": kinds, "items": list})
    }

    async fn read_content(
        &self,
        ctx: &TenantContext,
        resource_type: &str,
        id: &str,
    ) -> Option<Value> {
        match self.deps.storage.read(ctx, resource_type, id).await {
            Ok(Some(r)) => Some(r.content().clone()),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_install(
        &self,
        job: &Job,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: Option<String>,
        options: &InstallOptions,
        requested_by: Option<String>,
    ) {
        job.phase("waiting for other package jobs");
        let _guard = self.install_lock.lock().await;
        let _cluster_guard = self.cluster_lock(Some(job), 0).await;
        job.start();
        if job.cancelled() {
            // Cancelled while it waited for another job: nothing was written.
            job.log("cancelled before it started; nothing was written");
            job.finish(
                JobStatus::Cancelled,
                Some(json!({"installed": [], "failed": [], "cancelled": {"written": 0, "packages": []}})),
            );
            return;
        }
        let retrying = !options.retry_only.is_empty();
        if self.routes_terminology_to_hts(options) {
            job.phase("checking the core terminology on the terminology server");
            match self.ensure_core_terminology().await {
                Ok(report) if report.sent > 0 => job.log(format!(
                    "core terminology: sent {} of {} {} resources to the terminology server",
                    report.sent, report.total, report.package
                )),
                Ok(_) => {}
                // Not fatal: the IG installs; bindings to core value sets
                // the terminology server lacks are reported as unchecked.
                Err(e) => job.log(format!("core terminology not sent: {e}")),
            }
        }
        job.phase("resolving dependencies");
        // A retry installs exactly the packages it names (the first job
        // planned them); everything else is re-planned as usual.
        let plan = if retrying {
            retry_plan(name, &options.retry_only)
        } else {
            match self.make_plan(tenant, fhir, name, version, options).await {
                Ok(plan) => plan,
                Err(e) => {
                    job.error_explained(name, "plan", e.clone(), plan_failure(name, &e));
                    job.finish(JobStatus::Failed, Some(json!({"error": e})));
                    return;
                }
            }
        };
        job.update(|s| s.packages_total = plan.install_order.len() as u64);
        if !retrying {
            surface_plan_warnings_for(job, &plan, fhir);
            if let Some((message, explained)) = blocking_fit(&plan, fhir) {
                job.error_explained(&plan.root, "plan", message.clone(), explained);
                job.finish(
                    JobStatus::Failed,
                    Some(json!({"error": message, "plan": plan})),
                );
                return;
            }
        }
        let mut installed = Vec::new();
        let mut failed = Vec::new();
        let mut search_parameters = 0u64;
        for key in &plan.install_order {
            if job.cancelled() {
                break;
            }
            let node = plan.node(key).expect("planned node").clone();
            let explicit = *key == plan.root;
            job.update(|s| s.current = Some(key.clone()));
            let only: Option<HashSet<String>> = options
                .retry_only
                .get(key)
                .filter(|paths| !paths.is_empty())
                .map(|paths| paths.iter().cloned().collect());
            match self
                .install_one(
                    job,
                    tenant,
                    fhir,
                    &node.name,
                    node.version.as_deref().unwrap_or_default(),
                    &node.action,
                    explicit,
                    options,
                    requested_by.as_deref(),
                    only.as_ref(),
                )
                .await
            {
                Ok(sp) => {
                    search_parameters += sp;
                    installed.push(key.clone());
                }
                Err(e) => {
                    let code = crate::explain::classify_registry_error(&e);
                    job.error_explained(
                        key,
                        "package",
                        e.clone(),
                        Explained::new(code).with("package", key.as_str()),
                    );
                    job.log(format!("{key}: {e}"));
                    failed.push(json!({"package": key, "error": e, "code": code}));
                }
            }
            job.update(|s| s.packages_done += 1);
        }
        let mut cancelled = Value::Null;
        if job.cancelled() {
            // What was written before the stop stays (recorded against each
            // package, removable by uninstalling it): say so per package.
            let counts = job.view().counts;
            let mut packages = Vec::new();
            let mut total = 0u64;
            for (key, types) in &counts {
                let written: u64 = types.values().map(|c| c.written).sum();
                if written == 0 {
                    continue;
                }
                total += written;
                packages.push(json!({"package": key, "written": written}));
                job.warn_explained(
                    key,
                    "package",
                    format!(
                        "stopped on request after writing {written} resources of {key}; they \
                         stay recorded against the package — remove it to delete them"
                    ),
                    Explained::new(ErrorCode::InstallCancelled)
                        .with("package", key.as_str())
                        .with("written", written),
                );
            }
            cancelled = json!({"written": total, "packages": packages});
        }
        let view = job.view();
        let status = if job.cancelled() {
            JobStatus::Cancelled
        } else if view.errors.is_empty() {
            JobStatus::Succeeded
        } else {
            JobStatus::CompletedWithErrors
        };
        let mut notes = Vec::new();
        if search_parameters > 0 {
            notes.push(format!(
                "{search_parameters} SearchParameters were installed: new searches work for \
                 resources written from now on; run $reindex to index existing data"
            ));
        }
        self.refresh_binding_pins(job, tenant).await;
        let retryable = view.errors.iter().filter(|e| e.retryable).count();
        job.finish(
            status,
            Some(json!({
                "plan": plan,
                "installed": installed,
                "failed": failed,
                "searchParameters": search_parameters,
                "notes": notes,
                "warnings": job.view().warnings,
                "fhirVersion": fhir.as_str(),
                "retryable": retryable,
                "cancelled": cancelled,
            })),
        );
    }

    /// Installs one package; returns the number of SearchParameters written.
    ///
    /// `only` (a retry) limits the writes to the entries at these package
    /// paths and keeps the package's earlier counts: the package is already
    /// recorded, only what failed is sent again.
    #[allow(clippy::too_many_arguments)]
    async fn install_one(
        &self,
        job: &Job,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: &str,
        action: &NodeAction,
        explicit: bool,
        options: &InstallOptions,
        requested_by: Option<&str>,
        only: Option<&HashSet<String>>,
    ) -> Result<u64, String> {
        let key = format!("{name}#{version}");
        job.phase(format!("fetching {key}"));
        let (bytes, fetch) = self.registry.fetch(name, version).await?;
        let limits = *self.registry.limits();
        let parsed = tokio::task::spawn_blocking(move || parse_package(&bytes, &limits))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut c = self.classify(&parsed, options, fhir);
        if let Some(only) = only {
            c.hfs.retain(|e| only.contains(package_path(&e.path)));
            c.hts.retain(|e| only.contains(package_path(&e.path)));
            c.examples.clear();
            c.other_version.clear();
        }
        let Classified {
            hfs,
            hts,
            examples: skipped,
            other_version,
        } = c;
        job.update(|s| s.resources_total += (hfs.len() + hts.len()) as u64);
        for e in &skipped {
            job.count(&key, &e.resource_type, |c| c.skipped += 1);
        }
        for e in &other_version {
            job.count(&key, &e.resource_type, |c| c.skipped += 1);
            let explained = other_version_problem(e, fhir);
            job.warn_explained(
                &key,
                format!("{}/{}", e.resource_type, e.id.as_deref().unwrap_or("?")),
                format!(
                    "skipped {}: {} is not a FHIR {} resource type",
                    package_path(&e.path),
                    e.resource_type,
                    fhir.as_str()
                ),
                explained,
            );
        }
        if only.is_none() {
            for (path, reason) in &parsed.skipped {
                job.error_explained(
                    &key,
                    path.clone(),
                    format!("unreadable: {reason}"),
                    Explained::new(ErrorCode::UnreadableEntry)
                        .with("path", package_path(path))
                        .with("package", key.as_str()),
                );
            }
        }

        let started = Utc::now();
        let mut document = json!({
            "title": parsed.manifest.title,
            "description": parsed.manifest.description,
            "canonical": parsed.manifest.canonical,
            "url": parsed.manifest.url,
            "fhirVersions": parsed.manifest.fhir_versions,
            "type": parsed.manifest.kind,
            "date": parsed.manifest.date,
            "author": parsed.manifest.author,
            "license": parsed.manifest.license,
            "dependencies": parsed.manifest.dependencies,
            "source": fetch.source,
            "shasumVerified": fetch.verified,
            "sha1": parsed.sha1,
            "sha256": parsed.sha256,
            "size": parsed.size,
            "explicit": explicit,
            "options": options,
            "requestedBy": requested_by,
        });
        if only.is_some() {
            document["retried"] = json!(true);
        }
        // Keep an explicit flag once set (a dependency later installed on
        // purpose stays explicit; a re-install as a dependency keeps it).
        let prior = self
            .deps
            .store
            .get_package(tenant, name, version)
            .await
            .ok()
            .flatten();
        if prior
            .as_ref()
            .is_some_and(|p| p.document.get("explicit").and_then(Value::as_bool) == Some(true))
        {
            document["explicit"] = json!(true);
        }
        // A reinstall that is stopped leaves the earlier, complete install
        // in place, so the package stays installed.
        let was_installed = prior.as_ref().is_some_and(|p| p.status == "installed");
        let mut record = PackageRecord {
            name: name.to_string(),
            version: version.to_string(),
            status: "installing".into(),
            installed_at: started,
            document,
        };
        self.deps
            .store
            .put_package(tenant, &record)
            .await
            .map_err(|e| e.to_string())?;

        let owners = self.owner_map(tenant).await?;
        let ctx = Self::ctx(tenant);
        // Side by side when asked, or when another version of this package
        // stays installed: a newer one (the plan never downgrades it), or an
        // older major the plan keeps for the packages built on it (TW NGS
        // 1.0.0 brings genomics-reporting 3.0.0 while mCODE 3.0.0 needs the
        // installed 2.0.0 — writing 3.0.0 under the plain ids replaced 2.0.0's
        // definitions while 2.0.0 stayed listed as installed).
        let replaced: &[String] = match action {
            NodeAction::Upgrade { from } => from,
            _ => &[],
        };
        let side_by_side = options.mode == InstallMode::SideBySide
            || self
                .installed_pairs(tenant)
                .await
                .unwrap_or_default()
                .iter()
                .any(|(n, v)| n == name && v != version && !replaced.contains(v));
        let mut rows: Vec<PackageResourceRecord> = Vec::new();
        let mut written: BTreeMap<String, u64> = BTreeMap::new();
        let mut failures = 0u64;
        let mut search_parameters = 0u64;

        // ---- this server
        job.phase(format!("writing {} resources of {key}", hfs.len()));
        for e in &hfs {
            if job.cancelled() {
                break;
            }
            let resource_label = format!("{}/{}", e.resource_type, e.id.as_deref().unwrap_or("?"));
            let mut id = e.id.clone().unwrap_or_else(|| id_from_path(&e.path));
            if side_by_side
                && owners
                    .get(&(TARGET_HFS.to_string(), e.resource_type.clone(), id.clone()))
                    .is_some_and(|by| {
                        by.iter()
                            .any(|o| o != &key && o.split_once('#').is_some_and(|(n, _)| n == name))
                    })
            {
                id = suffixed_id(&id, version);
            }
            let mut json = match e.json() {
                Ok(v) => v,
                Err(err) => {
                    job.count(&key, &e.resource_type, |c| c.failed += 1);
                    job.error_explained(
                        &key,
                        resource_label,
                        err,
                        entry_facts(ErrorCode::InvalidJson, e, fhir),
                    );
                    failures += 1;
                    job.update(|s| s.resources_done += 1);
                    continue;
                }
            };
            // Identity follows the canonical: a different artifact already
            // stored under this id (another IG's SearchParameter `Condition-code`,
            // say) is never overwritten — this one gets `id-<hash of url>`.
            let mut existing = self.read_content(&ctx, &e.resource_type, &id).await;
            if let (Some(ex), Some(url)) = (&existing, e.url.as_deref())
                && text_of(ex, "url").as_deref() != Some(url)
            {
                id = clash_id(&id, url);
                existing = self.read_content(&ctx, &e.resource_type, &id).await;
            }
            json["id"] = Value::from(id.clone());
            let k = (TARGET_HFS.to_string(), e.resource_type.clone(), id.clone());
            // A stored resource no package owns is the operator's — unless
            // it is this very artifact (same canonical and version, e.g.
            // loaded by a script before the package manager existed), which
            // the package adopts.
            let foreign = !owners.contains_key(&k)
                && existing.as_ref().is_some_and(|ex| {
                    !(text_of(ex, "url") == e.url && text_of(ex, "version") == e.version)
                });
            match self
                .deps
                .storage
                .create_or_update(&ctx, &e.resource_type, &id, json, fhir)
                .await
            {
                Ok((stored, created)) => {
                    let preexisting = !created && foreign;
                    // Stored StructureDefinitions and ImplementationGuides feed the
                    // tenant's profile registry and global profiles.
                    self.deps.validation.record_stored_resource(
                        tenant,
                        stored.fhir_version(),
                        stored.content(),
                    );
                    if e.resource_type == "SearchParameter" {
                        search_parameters += 1;
                    }
                    self.report_write(&ctx, fhir, &e.resource_type, i64::from(created));
                    rows.push(PackageResourceRecord {
                        target: TARGET_HFS.into(),
                        resource_type: e.resource_type.clone(),
                        resource_id: id,
                        url: e.url.clone(),
                        version: e.version.clone(),
                        preexisting,
                    });
                    *written.entry(e.resource_type.clone()).or_default() += 1;
                    job.count(&key, &e.resource_type, |c| c.written += 1);
                }
                Err(err) => {
                    job.count(&key, &e.resource_type, |c| c.failed += 1);
                    let code = crate::explain::classify_storage_error(&err);
                    job.error_explained(
                        &key,
                        resource_label,
                        err.to_string(),
                        entry_facts(code, e, fhir),
                    );
                    failures += 1;
                }
            }
            job.update(|s| s.resources_done += 1);
            if rows.len() >= ROW_FLUSH {
                self.flush_rows(tenant, name, version, &mut rows).await?;
            }
        }
        self.flush_rows(tenant, name, version, &mut rows).await?;

        // ---- terminology server
        if let (Some(client), false) = (&self.hts, hts.is_empty() || job.cancelled()) {
            job.phase(format!(
                "sending {} terminology resources of {key} to {}",
                hts.len(),
                client.base()
            ));
            // Canonicals this install already sent: a later resource of the
            // package with the same url|version (THO 6.1.0 ships two
            // CodeSystems as http://hl7.org/fhir/sid/icd-9-cm|3.0.0) finds it
            // on the server, but it is the package's own, not pre-existing.
            let mut sent: HashSet<(String, String, String)> = HashSet::new();
            let mut start = 0;
            while start < hts.len() && !job.cancelled() {
                let mut end = start;
                let mut bytes = 0usize;
                while end < hts.len()
                    && end - start < HTS_CHUNK_RESOURCES
                    && (end == start || bytes + hts[end].bytes.len() <= HTS_CHUNK_BYTES)
                    // Keep one type per call so systems land before sets.
                    && hts[end].resource_type == hts[start].resource_type
                {
                    bytes += hts[end].bytes.len();
                    end += 1;
                }
                let chunk = &hts[start..end];
                start = end;
                let (ok, failed_n) = self
                    .send_terminology(job, client, &key, chunk, &owners, &mut sent, &mut rows)
                    .await;
                failures += failed_n;
                *written.entry(chunk[0].resource_type.clone()).or_default() += ok;
                job.update(|s| s.resources_done += chunk.len() as u64);
                self.flush_rows(tenant, name, version, &mut rows).await?;
            }
        }

        // ---- finish this package
        let installed_now = self.installed_pairs(tenant).await.unwrap_or_default();
        let mut resolved = BTreeMap::new();
        for (dep, range) in &parsed.manifest.dependencies {
            resolved.insert(
                dep.clone(),
                self.resolve_dependency(
                    dep,
                    range,
                    &installed_now,
                    options.dependency_policy,
                    &release_of(fhir),
                ),
            );
        }
        record.status = if job.cancelled() && !was_installed {
            "cancelled".into()
        } else {
            "installed".into()
        };
        record.installed_at = Utc::now();
        record.document["resolved"] = json!(resolved);
        if let (Some(only), Some(prior)) = (only, prior.as_ref()) {
            // A retry adds to what the first attempt wrote; the items it
            // sent again no longer count as failures unless they failed again.
            let mut counts: BTreeMap<String, u64> = prior
                .document
                .get("counts")
                .and_then(|c| serde_json::from_value(c.clone()).ok())
                .unwrap_or_default();
            for (t, n) in &written {
                *counts.entry(t.clone()).or_default() += n;
            }
            let before = prior
                .document
                .get("failures")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            record.document["counts"] = json!(counts);
            record.document["failures"] =
                json!(before.saturating_sub(only.len() as u64) + failures);
            record.document["examplesSkipped"] = prior
                .document
                .get("examplesSkipped")
                .cloned()
                .unwrap_or(json!(0));
            record.document["otherVersionSkipped"] = prior
                .document
                .get("otherVersionSkipped")
                .cloned()
                .unwrap_or(json!(0));
        } else {
            record.document["counts"] = json!(written);
            record.document["failures"] = json!(failures);
            record.document["examplesSkipped"] = json!(skipped.len());
            record.document["otherVersionSkipped"] = json!(other_version.len());
        }
        record.document["installedAt"] = json!(Utc::now());
        self.deps
            .store
            .put_package(tenant, &record)
            .await
            .map_err(|e| e.to_string())?;

        // ---- upgrade: retire the replaced versions
        if let (NodeAction::Upgrade { from }, false, None) = (action, job.cancelled(), only) {
            for old in from {
                job.phase(format!("removing replaced {name}#{old}"));
                match self.remove_owned(job, tenant, fhir, name, old).await {
                    Ok(report) => {
                        job.log(format!("{name}#{old} replaced: {report}"));
                        let _ = self.deps.store.delete_package(tenant, name, old).await;
                        self.retarget_dependents(tenant, name, old, version).await;
                        self.audit(
                            tenant,
                            fhir,
                            AuditAction::Delete,
                            "0",
                            format!("Removed FHIR package {name}#{old} (upgraded to {version})"),
                            &format!("{name}#{old}"),
                            requested_by,
                        )
                        .await;
                    }
                    Err(e) => job.error(&format!("{name}#{old}"), "upgrade", e),
                }
            }
        }

        let outcome = if failures == 0 { "0" } else { "4" };
        self.audit(
            tenant,
            fhir,
            AuditAction::Create,
            outcome,
            format!(
                "Installed FHIR package {key} ({} resources written, {failures} failed)",
                written.values().sum::<u64>()
            ),
            &key,
            requested_by,
        )
        .await;
        info!(package = %key, written = written.values().sum::<u64>(), failures, "FHIR package installed");
        Ok(search_parameters)
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_terminology(
        &self,
        job: &Job,
        client: &HtsClient,
        key: &str,
        chunk: &[&PackageEntry],
        owners: &HashMap<(String, String, String), Vec<String>>,
        sent: &mut HashSet<(String, String, String)>,
        rows: &mut Vec<PackageResourceRecord>,
    ) -> (u64, u64) {
        // What is already on the terminology server (and neither owned by any
        // package nor sent earlier by this install) is recorded as
        // pre-existing, so an uninstall leaves it.
        let lookups: Vec<_> = chunk
            .iter()
            .map(|e| {
                let client = client.clone();
                let resource_type = e.resource_type.clone();
                let url = e.url.clone();
                let version = e.version.clone();
                async move {
                    match url {
                        Some(url) => client
                            .find(&resource_type, &url, version.as_deref())
                            .await
                            .map(|ids| !ids.is_empty())
                            .unwrap_or(false),
                        None => false,
                    }
                }
            })
            .collect();
        let checks: Vec<bool> = futures::stream::iter(lookups).buffered(8).collect().await;
        let mut resources = Vec::with_capacity(chunk.len());
        for e in chunk {
            match e.json() {
                Ok(v) => resources.push(v),
                Err(err) => job.error_explained(
                    key,
                    hts_label(e),
                    err,
                    Explained::new(ErrorCode::InvalidJson)
                        .with("path", package_path(&e.path))
                        .with("package", key),
                ),
            }
        }
        let resource_type = chunk[0].resource_type.clone();
        match import_with_retry(client, resources).await {
            Ok(outcome) => {
                for (e, existed) in chunk.iter().zip(checks) {
                    let resource_id = hts_key(e);
                    let k = (
                        TARGET_HTS.to_string(),
                        e.resource_type.clone(),
                        resource_id.clone(),
                    );
                    rows.push(PackageResourceRecord {
                        target: TARGET_HTS.into(),
                        resource_type: e.resource_type.clone(),
                        resource_id,
                        url: e.url.clone(),
                        version: e.version.clone(),
                        preexisting: existed && !owners.contains_key(&k) && !sent.contains(&k),
                    });
                    sent.insert(k);
                }
                let failed = (outcome.errors.len() as u64).min(chunk.len() as u64);
                for err in outcome.errors.iter().take(50) {
                    let code = crate::explain::classify_terminology_error(err);
                    let mut explained = Explained::new(code)
                        .with("resourceType", resource_type.as_str())
                        .with("package", key);
                    // A per-resource error names its canonical: the entry it
                    // came from is what a retry sends again.
                    if let Some(e) = quoted_url(err)
                        .and_then(|url| chunk.iter().find(|e| e.url.as_deref() == Some(url)))
                    {
                        explained = explained.with("path", package_path(&e.path));
                    }
                    job.error_explained(
                        key,
                        format!("{resource_type} (terminology server)"),
                        err.clone(),
                        explained,
                    );
                }
                for w in &outcome.warnings {
                    job.warn(
                        key,
                        format!("{resource_type} (terminology server)"),
                        w.clone(),
                    );
                }
                let ok = chunk.len() as u64 - failed;
                job.count(key, &resource_type, |c| {
                    c.written += ok;
                    c.failed += failed;
                });
                (ok, failed)
            }
            Err(err) => {
                let code = crate::explain::classify_terminology_error(&err);
                let paths: Vec<&str> = chunk.iter().map(|e| package_path(&e.path)).collect();
                job.error_explained(
                    key,
                    format!("{} {resource_type} (terminology server)", chunk.len()),
                    err,
                    Explained::new(code)
                        .with("resourceType", resource_type.as_str())
                        .with("package", key)
                        .with("count", chunk.len() as u64)
                        .with("paths", paths),
                );
                job.count(key, &resource_type, |c| c.failed += chunk.len() as u64);
                (0, chunk.len() as u64)
            }
        }
    }

    async fn flush_rows(
        &self,
        tenant: &str,
        name: &str,
        version: &str,
        rows: &mut Vec<PackageResourceRecord>,
    ) -> Result<(), String> {
        if rows.is_empty() {
            return Ok(());
        }
        let batch = std::mem::take(rows);
        self.deps
            .store
            .add_package_resources(tenant, name, version, &batch)
            .await
            .map_err(|e| e.to_string())
    }

    fn resolve_dependency(
        &self,
        dep: &str,
        range: &str,
        installed: &[(String, String)],
        policy: DependencyPolicy,
        release: &str,
    ) -> String {
        if let Some(rest) = dep.strip_prefix("hl7.fhir.")
            && let Some((r, part)) = rest.split_once('.')
            && matches!(r, "r2" | "r3" | "r4" | "r4b" | "r5" | "r6")
        {
            return if r == release && part == "core" {
                "embedded".into()
            } else {
                "skipped".into()
            };
        }
        let parsed = Range::parse(range);
        let mut meeting: Vec<&String> = installed
            .iter()
            .filter(|(n, v)| n == dep && parsed.satisfied_by(dep, v, policy))
            .map(|(_, v)| v)
            .collect();
        meeting.sort_by(|a, b| super::version::compare(b, a));
        match meeting.first() {
            Some(v) => format!("{dep}#{v}"),
            None => "missing".into(),
        }
    }

    /// Points dependents of `name#old` at `name#new` after an upgrade.
    async fn retarget_dependents(&self, tenant: &str, name: &str, old: &str, new: &str) {
        let Ok(packages) = self.deps.store.list_packages(tenant).await else {
            return;
        };
        let (old_key, new_key) = (format!("{name}#{old}"), format!("{name}#{new}"));
        for mut p in packages {
            let Some(resolved) = p
                .document
                .get_mut("resolved")
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            let mut changed = false;
            for v in resolved.values_mut() {
                if v.as_str() == Some(old_key.as_str()) {
                    *v = Value::from(new_key.clone());
                    changed = true;
                }
            }
            if changed && let Err(e) = self.deps.store.put_package(tenant, &p).await {
                warn!(error = %e, package = %p.name, "could not retarget a dependent package");
            }
        }
    }

    fn report_write(
        &self,
        ctx: &TenantContext,
        fhir: FhirVersion,
        resource_type: &str,
        live_delta: i64,
    ) {
        self.deps
            .observers
            .on_write(&WriteEvent::Resource(ResourceWrite {
                tenant: ctx.tenant_id().clone(),
                fhir_version: fhir,
                resource_type: resource_type.to_string(),
                live_delta,
                notice: None,
                at: Utc::now(),
            }));
    }

    async fn run_uninstall(
        &self,
        job: &Job,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: &str,
        requested_by: Option<String>,
    ) {
        job.phase("waiting for other package jobs");
        let _guard = self.install_lock.lock().await;
        let _cluster_guard = self.cluster_lock(Some(job), 0).await;
        job.start();
        job.update(|s| s.packages_total = 1);
        let key = format!("{name}#{version}");
        job.update(|s| s.current = Some(key.clone()));
        match self.remove_owned(job, tenant, fhir, name, version).await {
            Ok(report) => {
                if let Err(e) = self.deps.store.delete_package(tenant, name, version).await {
                    job.error(&key, "registry", e.to_string());
                }
                job.update(|s| s.packages_done = 1);
                self.refresh_binding_pins(job, tenant).await;
                let failed = !job.view().errors.is_empty();
                self.audit(
                    tenant,
                    fhir,
                    AuditAction::Delete,
                    if failed { "4" } else { "0" },
                    format!("Uninstalled FHIR package {key}: {report}"),
                    &key,
                    requested_by.as_deref(),
                )
                .await;
                job.finish(
                    if failed {
                        JobStatus::CompletedWithErrors
                    } else {
                        JobStatus::Succeeded
                    },
                    Some(report),
                );
            }
            Err(e) => {
                job.error(&key, "uninstall", e.clone());
                self.audit(
                    tenant,
                    fhir,
                    AuditAction::Delete,
                    "8",
                    format!("Uninstall of FHIR package {key} failed: {e}"),
                    &key,
                    requested_by.as_deref(),
                )
                .await;
                job.finish(JobStatus::Failed, Some(json!({"error": e})));
            }
        }
    }

    /// Recomputes the binding version pins of `tenant`'s installed profiles
    /// (see [`super::pins`]) and re-registers its profiles under them.
    async fn refresh_binding_pins(&self, job: &Job, tenant: &str) {
        match super::pins::compute(self.deps.store.as_ref(), tenant).await {
            Ok(pins) => self.deps.validation.set_binding_pins(tenant, pins),
            Err(e) => job.log(format!("binding version pins not refreshed: {e}")),
        }
    }

    /// Deletes the resources only `name#version` owns. Returns a report.
    async fn remove_owned(
        &self,
        job: &Job,
        tenant: &str,
        fhir: FhirVersion,
        name: &str,
        version: &str,
    ) -> Result<Value, String> {
        let key = format!("{name}#{version}");
        let all = self
            .deps
            .store
            .package_resources(tenant, None)
            .await
            .map_err(|e| e.to_string())?;
        let (mine, others): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|r| r.package_name == name && r.package_version == version);
        let other_keys: HashSet<(String, String, String)> =
            others.iter().map(|r| r.resource.key()).collect();
        // Canonical -> another package's StructureDefinition id, to restore
        // a profile the deletion would otherwise unregister.
        let mut other_profiles: HashMap<String, String> = HashMap::new();
        for r in &others {
            if r.resource.target == TARGET_HFS
                && r.resource.resource_type == "StructureDefinition"
                && let Some(url) = &r.resource.url
            {
                other_profiles.insert(url.clone(), r.resource.resource_id.clone());
            }
        }
        job.update(|s| s.resources_total += mine.len() as u64);
        job.phase(format!("removing {} resources of {key}", mine.len()));
        let ctx = Self::ctx(tenant);
        let mut deleted: BTreeMap<String, u64> = BTreeMap::new();
        let (mut kept_shared, mut kept_preexisting, mut failed) = (0u64, 0u64, 0u64);
        let mut terminology: Vec<PackageResourceRecord> = Vec::new();
        let mut record = |r: &PackageResourceRecord, result: Result<(), String>| match result {
            Ok(()) => {
                *deleted.entry(r.resource_type.clone()).or_default() += 1;
                job.count(&key, &r.resource_type, |c| c.written += 1);
            }
            Err(e) => {
                failed += 1;
                job.count(&key, &r.resource_type, |c| c.failed += 1);
                job.error(&key, format!("{}/{}", r.resource_type, r.resource_id), e);
            }
        };
        for owned in &mine {
            let r = &owned.resource;
            if r.preexisting || other_keys.contains(&r.key()) {
                if r.preexisting {
                    kept_preexisting += 1;
                } else {
                    kept_shared += 1;
                }
                job.update(|s| s.resources_done += 1);
                job.count(&key, &r.resource_type, |c| c.skipped += 1);
                continue;
            }
            if r.target == TARGET_HTS {
                terminology.push(r.clone());
                continue;
            }
            let result = self
                .delete_hfs(&ctx, tenant, fhir, r, &other_profiles)
                .await;
            job.update(|s| s.resources_done += 1);
            record(r, result);
        }
        // Terminology deletes are bound by the terminology server's own
        // per-request work (cache eviction, closure cleanup), so a few run
        // at once; ValueSets and maps go before the systems they draw on.
        terminology.sort_by_key(|r| match r.resource_type.as_str() {
            "ConceptMap" => 0,
            "ValueSet" => 1,
            _ => 2,
        });
        let deletes: Vec<_> = terminology
            .into_iter()
            .map(|r| {
                let client = self.hts.clone();
                async move {
                    let result = delete_terminology_on(client, &r).await;
                    (r, result)
                }
            })
            .collect();
        let mut stream = futures::stream::iter(deletes).buffer_unordered(4);
        while let Some((r, result)) = stream.next().await {
            job.update(|s| s.resources_done += 1);
            record(&r, result);
        }
        drop(stream);
        Ok(json!({
            "deleted": deleted,
            "keptShared": kept_shared,
            "keptPreexisting": kept_preexisting,
            "failed": failed,
        }))
    }

    async fn delete_hfs(
        &self,
        ctx: &TenantContext,
        tenant: &str,
        fhir: FhirVersion,
        r: &PackageResourceRecord,
        other_profiles: &HashMap<String, String>,
    ) -> Result<(), String> {
        let existing = match self
            .deps
            .storage
            .read(ctx, &r.resource_type, &r.resource_id)
            .await
        {
            Ok(found) => found,
            Err(StorageError::Resource(ResourceError::Gone { .. })) => None,
            Err(e) => return Err(e.to_string()),
        };
        let Some(existing) = existing else {
            return Ok(());
        };
        match self
            .deps
            .storage
            .delete(ctx, &r.resource_type, &r.resource_id)
            .await
        {
            Ok(()) => {}
            Err(StorageError::Resource(ResourceError::NotFound { .. }))
            | Err(StorageError::Resource(ResourceError::Gone { .. })) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
        self.report_write(ctx, fhir, &r.resource_type, -1);
        // An uninstalled package's ImplementationGuide takes its global
        // profiles with it.
        if r.resource_type == "ImplementationGuide" {
            self.deps.validation.remove_implementation_guide(
                tenant,
                existing.fhir_version(),
                existing.id(),
            );
        }
        if r.resource_type == "StructureDefinition"
            && let Some(url) = existing.content().get("url").and_then(Value::as_str)
        {
            // `url|version`: an older release removed next to a newer one
            // must not take the newer one's registration with it.
            let reference = match existing.content().get("version").and_then(Value::as_str) {
                Some(v) => format!("{url}|{v}"),
                None => url.to_string(),
            };
            self.deps
                .validation
                .remove_stored_profile(tenant, existing.fhir_version(), &reference);
            // Another installed package still ships this canonical: put its
            // definition back in the registry.
            if let Some(other_id) = other_profiles.get(url)
                && let Ok(Some(other)) = self
                    .deps
                    .storage
                    .read(ctx, "StructureDefinition", other_id)
                    .await
            {
                self.deps.validation.upsert_stored_profile(
                    tenant,
                    other.fhir_version(),
                    other.content(),
                );
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn audit(
        &self,
        tenant: &str,
        fhir: FhirVersion,
        action: AuditAction,
        outcome: &str,
        description: String,
        package: &str,
        who: Option<&str>,
    ) {
        let event = package_audit_event(
            &self.deps.audit_source,
            tenant,
            action,
            outcome,
            description,
            package,
            who,
        );
        match &self.deps.audit {
            Some(sink) => sink.record(event).await,
            None => {
                // No audit pipeline configured: still keep the record, as a
                // stored AuditEvent in the tenant the package went into.
                let Ok(value) = serde_json::to_value(&event) else {
                    return;
                };
                if let Err(e) = self
                    .deps
                    .storage
                    .create(&Self::ctx(tenant), "AuditEvent", value, fhir)
                    .await
                {
                    warn!(error = %e, "could not store the package AuditEvent");
                }
            }
        }
    }

    // ------------------------------------------------- core terminology

    /// The FHIR core package of this server's FHIR version.
    fn core_package(&self) -> Option<(&'static str, &'static str)> {
        match self.release().as_str() {
            "r4" => Some(("hl7.fhir.r4.core", "4.0.1")),
            "r4b" => Some(("hl7.fhir.r4b.core", "4.3.0")),
            "r5" => Some(("hl7.fhir.r5.core", "5.0.0")),
            _ => None,
        }
    }

    /// Makes sure the terminology server has the CodeSystems, ValueSets and
    /// ConceptMaps of the FHIR core package (`hl7.fhir.r4.core#4.0.1`).
    ///
    /// The package manager never installs the core package — its
    /// definitions are embedded — so without this a fresh terminology
    /// server lacks `units-of-time`, `ucum-units`, `observation-codes` and
    /// the other core value sets that IG profiles bind to. The package comes
    /// from the cache or the registry like any other. Only what the
    /// terminology server does not have under the same url and version is
    /// sent, so this is a no-op on a server that has it (production loaded
    /// it by hand) and after the first successful run; nothing is recorded
    /// as owned by a package, so no uninstall removes it.
    pub async fn ensure_core_terminology(&self) -> Result<CoreTerminologyReport, String> {
        let Some(client) = self.hts.clone() else {
            return Err("no terminology server is configured".into());
        };
        let Some((name, version)) = self.core_package() else {
            return Err(format!(
                "no core package is known for FHIR {}",
                self.fhir_version.as_str()
            ));
        };
        let package = format!("{name}#{version}");
        let mut synced = self.core_synced.lock().await;
        if *synced || !self.config.core_terminology {
            return Ok(CoreTerminologyReport {
                package,
                ..Default::default()
            });
        }
        let (bytes, _) = self.registry.fetch(name, version).await?;
        let limits = *self.registry.limits();
        let parsed = tokio::task::spawn_blocking(move || parse_package(&bytes, &limits))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut wanted: Vec<&PackageEntry> = parsed
            .entries
            .iter()
            .filter(|e| !e.example && TERMINOLOGY_TYPES.contains(&e.resource_type.as_str()))
            .filter(|e| e.url.is_some())
            .collect();
        wanted.sort_by_key(|e| {
            TERMINOLOGY_TYPES
                .iter()
                .position(|t| *t == e.resource_type)
                .unwrap_or(9)
        });
        let total = wanted.len();
        let mut present: HashSet<(String, String, Option<String>)> = HashSet::new();
        for resource_type in TERMINOLOGY_TYPES {
            for (url, version) in client.list_canonicals(resource_type).await? {
                present.insert((resource_type.to_string(), url, version));
            }
        }
        let missing: Vec<&PackageEntry> = wanted
            .into_iter()
            .filter(|e| {
                let url = e.url.clone().unwrap_or_default();
                let key = (e.resource_type.clone(), url.clone(), e.version.clone());
                // A versionless resource is there when any version is.
                !(present.contains(&key)
                    || e.version.is_none()
                        && present
                            .iter()
                            .any(|(t, u, _)| *t == e.resource_type && *u == url))
            })
            .collect();
        let mut report = CoreTerminologyReport {
            package,
            total,
            sent: 0,
            errors: Vec::new(),
        };
        let mut start = 0;
        while start < missing.len() {
            let mut end = start;
            let mut size = 0usize;
            while end < missing.len()
                && end - start < HTS_CHUNK_RESOURCES
                && (end == start || size + missing[end].bytes.len() <= HTS_CHUNK_BYTES)
                && missing[end].resource_type == missing[start].resource_type
            {
                size += missing[end].bytes.len();
                end += 1;
            }
            let mut resources = Vec::with_capacity(end - start);
            for e in &missing[start..end] {
                match e.json() {
                    Ok(v) => resources.push(v),
                    Err(err) => report.errors.push(format!("{}: {err}", hts_label(e))),
                }
            }
            start = end;
            match import_with_retry(&client, resources).await {
                Ok(outcome) => {
                    report.sent += outcome.imported as usize;
                    report.errors.extend(outcome.errors);
                }
                Err(err) => return Err(format!("{err} (after {} sent)", report.sent)),
            }
        }
        // Per-resource errors (a ValueSet over a code system the server
        // refuses, say) are reported but do not make the next start retry
        // the whole package.
        *synced = true;
        if report.sent > 0 || !report.errors.is_empty() {
            info!(
                package = %report.package,
                total = report.total,
                sent = report.sent,
                errors = report.errors.len(),
                "Core terminology sent to the terminology server"
            );
            for e in report.errors.iter().take(20) {
                warn!(package = %report.package, error = %e, "Core terminology resource not imported");
            }
        } else {
            info!(package = %report.package, total = report.total, "Core terminology already on the terminology server");
        }
        Ok(report)
    }

    /// [`Self::ensure_core_terminology`] at startup: the terminology server
    /// may come up after this one, so an unreachable server is retried for
    /// about ten minutes; a missing package (offline, not cached) is not.
    async fn sync_core_terminology_at_startup(&self) {
        let mut delay = 5u64;
        for attempt in 1.. {
            match self.ensure_core_terminology().await {
                Ok(_) => return,
                Err(e) if e.contains("unreachable") && attempt < 20 => {
                    info!(attempt, error = %e, "Core terminology: terminology server not reachable yet; retrying");
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    delay = (delay * 2).min(60);
                }
                Err(e) => {
                    warn!(
                        error = %e,
                        "Core terminology was not sent to the terminology server; bindings to core \
                         value sets it lacks stay unchecked. Make the core package available \
                         (HFS_PACKAGE_REGISTRY online, or upload it to the package cache) and \
                         restart, or set HFS_CORE_TERMINOLOGY=false"
                    );
                    return;
                }
            }
        }
    }

    // ------------------------------------------------------------ startup

    /// Installs `HFS_PACKAGES` entries that are not installed yet, one after
    /// another, in the background.
    pub fn spawn_startup(self: &Arc<Self>) {
        let sync_core = self.hts.is_some() && self.config.core_terminology;
        if self.config.startup.is_empty() && !sync_core {
            return;
        }
        if tokio::runtime::Handle::try_current().is_err() {
            warn!("No Tokio runtime at app construction; HFS_PACKAGES startup installs skipped");
            return;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            // Cluster: instances booting together take turns, so the second
            // finds the first's installs done instead of racing them.
            let _startup_guard = this.cluster_lock(None, 1).await;
            if sync_core {
                this.sync_core_terminology_at_startup().await;
            }
            let tenant = this.default_tenant.clone();
            for spec in this.config.startup.clone() {
                let (name, version) = match parse_spec(&spec) {
                    Ok(t) => t,
                    Err(e) => {
                        warn!(entry = %spec, error = %e, "HFS_PACKAGES: skipping invalid entry");
                        continue;
                    }
                };
                let installed = this.installed_pairs(&tenant).await.unwrap_or_default();
                let present = installed
                    .iter()
                    .any(|(n, v)| *n == name && version.as_ref().is_none_or(|want| want == v));
                if present {
                    info!(package = %spec, "HFS_PACKAGES: already installed");
                    continue;
                }
                info!(package = %spec, "HFS_PACKAGES: installing");
                let request = InstallRequest {
                    name: Some(name.clone()),
                    version: version.clone(),
                    ..InstallRequest::default()
                };
                let job = this.jobs.create(
                    JobKind::Install,
                    &spec,
                    &tenant,
                    serde_json::to_value(&request).unwrap_or(Value::Null),
                    Some("HFS_PACKAGES".into()),
                );
                let fhir = this.fhir_version_for(&tenant);
                job.update(|s| s.fhir_version = Some(fhir.as_str().to_string()));
                this.run_install(
                    &job,
                    &tenant,
                    fhir,
                    &name,
                    version,
                    &request.options,
                    Some("HFS_PACKAGES".into()),
                )
                .await;
                let view: JobView = job.view();
                info!(package = %spec, status = ?view.status, errors = view.errors.len(), "HFS_PACKAGES: done");
            }
        });
    }
}

/// Deletes one package terminology resource from the terminology server,
/// addressed by canonical (HTS may store it under another id).
async fn delete_terminology_on(
    client: Option<HtsClient>,
    r: &PackageResourceRecord,
) -> Result<(), String> {
    let Some(client) = client else {
        return Err("no terminology server is configured (HFS_TERMINOLOGY_SERVER)".into());
    };
    let Some(url) = r.url.as_deref() else {
        return Ok(());
    };
    for id in client
        .find(&r.resource_type, url, r.version.as_deref())
        .await?
    {
        client.delete(&r.resource_type, &id).await?;
    }
    Ok(())
}

/// A package's entries by where they go ([`PackageManager::classify`]).
#[derive(Default)]
struct Classified<'a> {
    /// Written to this server.
    hfs: Vec<&'a PackageEntry>,
    /// Sent to the terminology server.
    hts: Vec<&'a PackageEntry>,
    /// Examples left out (`includeExamples` off).
    examples: Vec<&'a PackageEntry>,
    /// Resources whose type the endpoint's FHIR release does not have:
    /// skipped with a warning.
    other_version: Vec<&'a PackageEntry>,
}

/// A file's path inside the package as its publisher names it
/// (`example/SubscriptionStatus-….json`, without the archive's `package/`).
fn package_path(path: &str) -> &str {
    path.strip_prefix("package/").unwrap_or(path)
}

/// `r4`, `r4b`, … — the release spelling of the resolver and core package
/// names.
fn release_of(fhir: FhirVersion) -> String {
    fhir.as_str().to_ascii_lowercase()
}

fn fit_label(fit: ReleaseFit) -> &'static str {
    match fit {
        ReleaseFit::Same => "same",
        ReleaseFit::Near => "near",
        ReleaseFit::Far => "far",
    }
}

/// The facts of a package entry that failed with `code`.
fn entry_facts(code: ErrorCode, e: &PackageEntry, fhir: FhirVersion) -> Explained {
    let mut explained = Explained::new(code)
        .with("resourceType", e.resource_type.as_str())
        .with("path", package_path(&e.path))
        .with("example", e.example)
        .with("fhirVersion", fhir.as_str());
    if let Some(id) = &e.id {
        explained = explained.with("id", id.as_str());
    }
    explained
}

/// Why an entry whose type the endpoint's release lacks is skipped: the
/// type, the releases that have it, the file, whether it is an example.
fn other_version_problem(e: &PackageEntry, fhir: FhirVersion) -> Explained {
    let mut explained = crate::explain::resource_type_problem(&e.resource_type, fhir)
        .with("path", package_path(&e.path))
        .with("example", e.example);
    if let Some(id) = &e.id {
        explained = explained.with("id", id.as_str());
    }
    explained
}

/// The explanation of a plan that could not be made (`resolve` failed for
/// the requested package itself).
fn plan_failure(name: &str, message: &str) -> Explained {
    let code = if message.contains("FHIR") && message.contains("release") {
        ErrorCode::PackageFhirVersionIncompatible
    } else {
        crate::explain::classify_registry_error(message)
    };
    Explained::new(code).with("package", name)
}

/// The requested package is built for a release the endpoint cannot hold
/// (an R5 guide for an R4 endpoint): the install is refused. R4 ↔ R4B is
/// allowed with a warning (see [`super::resolver::fhir_compatible`]).
fn blocking_fit(plan: &Plan, fhir: FhirVersion) -> Option<(String, Explained)> {
    let root = plan.node(&plan.root)?;
    if !installs(&root.action) {
        return None;
    }
    if crate::explain::release_fit(&root.fhir_versions, &release_of(fhir)) != ReleaseFit::Far {
        return None;
    }
    Some((
        format!(
            "{} is for FHIR {}; this endpoint is FHIR {}: install it into an endpoint of that \
             release",
            plan.root,
            root.fhir_versions.join(", "),
            fhir.as_str()
        ),
        Explained::new(ErrorCode::PackageFhirVersionIncompatible)
            .with("package", plan.root.as_str())
            .with("packageFhirVersions", root.fhir_versions.clone())
            .with("fhirVersion", fhir.as_str()),
    ))
}

fn installs(action: &NodeAction) -> bool {
    matches!(
        action,
        NodeAction::Install | NodeAction::Reinstall | NodeAction::Upgrade { .. }
    )
}

/// [`surface_plan_warnings`] with codes: a missing dependency, a requested
/// package of a neighbouring release, a dependency left out because it is
/// for another release.
fn surface_plan_warnings_for(job: &Job, plan: &Plan, fhir: FhirVersion) {
    let before = job.view().warnings.len();
    surface_plan_warnings(job, plan);
    let release = release_of(fhir);
    job.update(|s| {
        for w in s.warnings.iter_mut().skip(before) {
            if w.code.is_some() {
                continue;
            }
            if let Some(node) = plan.node(&w.resource) {
                if let NodeAction::Missing { error } = &node.action {
                    let code = match crate::explain::classify_registry_error(error) {
                        ErrorCode::RegistryUnreachable => ErrorCode::RegistryUnreachable,
                        ErrorCode::RegistryOff => ErrorCode::RegistryOff,
                        _ => ErrorCode::DependencyNotFound,
                    };
                    let parents: Vec<String> =
                        node.required.iter().map(|r| r.parent.clone()).collect();
                    w.code = Some(code);
                    w.retryable = code.retryable();
                    w.details = Some(json!({"dependency": node.key(), "requiredBy": parents}));
                }
            } else if w.resource == "plan"
                && let Some(root) = plan.node(&plan.root)
                && w.message.starts_with(&format!("{} is for FHIR", plan.root))
            {
                let fit = crate::explain::release_fit(&root.fhir_versions, &release);
                w.code = Some(if fit == ReleaseFit::Far {
                    ErrorCode::PackageFhirVersionIncompatible
                } else {
                    ErrorCode::PackageFhirVersionMismatch
                });
                w.details = Some(json!({
                    "package": plan.root,
                    "packageFhirVersions": root.fhir_versions,
                    "fhirVersion": fhir.as_str(),
                }));
            }
        }
    });
    // Dependencies the resolver left out because they are for another
    // release (shown in the plan; named here so the result explains them).
    for node in &plan.nodes {
        if let NodeAction::Skipped { reason } = &node.action
            && (reason.contains("FHIR") || reason.contains("release"))
            && !node.fhir_versions.is_empty()
        {
            job.warn_explained(
                &plan.root,
                node.key(),
                format!("dependency not installed: {reason}"),
                Explained::new(ErrorCode::PackageFhirVersionIncompatible)
                    .with("package", node.key())
                    .with("packageFhirVersions", node.fhir_versions.clone())
                    .with("fhirVersion", fhir.as_str())
                    .with("dependency", true),
            );
        }
    }
}

/// What a retry of `job` installs again: per package, the paths of the
/// items that failed for a retryable cause (empty = the whole package, when
/// the package itself failed — the download, say).
fn retry_set(job: &JobView) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut whole: BTreeSet<String> = BTreeSet::new();
    for e in job.errors.iter().filter(|e| e.retryable) {
        if e.resource == "package" {
            whole.insert(e.package.clone());
            continue;
        }
        let details = e.details.as_ref();
        let mut paths: Vec<String> = Vec::new();
        if let Some(p) = details.and_then(|d| d.get("path")).and_then(Value::as_str) {
            paths.push(p.to_string());
        }
        if let Some(list) = details
            .and_then(|d| d.get("paths"))
            .and_then(Value::as_array)
        {
            paths.extend(list.iter().filter_map(Value::as_str).map(str::to_string));
        }
        if paths.is_empty() {
            // Nothing pins the item down: send the whole package again.
            whole.insert(e.package.clone());
        } else {
            out.entry(e.package.clone()).or_default().extend(paths);
        }
    }
    for key in whole {
        out.insert(key, Vec::new());
    }
    for paths in out.values_mut() {
        paths.sort();
        paths.dedup();
    }
    out
}

/// The plan of a retry: exactly the packages it names, in the order given
/// (dependencies first, as the first job ordered them), each reinstalled.
fn retry_plan(root_name: &str, retry: &BTreeMap<String, Vec<String>>) -> Plan {
    let nodes: Vec<PlanNode> = retry
        .keys()
        .map(|key| {
            let (name, version) = key.split_once('#').unwrap_or((key.as_str(), ""));
            PlanNode {
                name: name.to_string(),
                version: Some(version.to_string()).filter(|v| !v.is_empty()),
                required: Vec::new(),
                action: NodeAction::Reinstall,
                depth: usize::from(name != root_name),
                dependencies: Vec::new(),
                title: None,
                fhir_versions: Vec::new(),
            }
        })
        .collect();
    let root = nodes
        .iter()
        .find(|n| n.name == root_name)
        .or(nodes.first())
        .map(PlanNode::key)
        .unwrap_or_else(|| root_name.to_string());
    // Dependencies (depth 1) before the requested package.
    let mut order: Vec<&PlanNode> = nodes.iter().collect();
    order.sort_by_key(|n| std::cmp::Reverse(n.depth));
    let install_order = order.iter().map(|n| n.key()).collect();
    Plan {
        root,
        install_order,
        nodes,
        warnings: Vec::new(),
    }
}

fn type_counts(entries: &[&PackageEntry]) -> BTreeMap<String, u64> {
    let mut map = BTreeMap::new();
    for e in entries {
        *map.entry(e.resource_type.clone()).or_insert(0) += 1;
    }
    map
}

fn hts_key(e: &PackageEntry) -> String {
    match (&e.url, &e.version) {
        (Some(url), Some(v)) => format!("{url}|{v}"),
        (Some(url), None) => url.clone(),
        _ => e.id.clone().unwrap_or_else(|| id_from_path(&e.path)),
    }
}

fn hts_label(e: &PackageEntry) -> String {
    format!("{}/{}", e.resource_type, e.id.as_deref().unwrap_or("?"))
}

/// Who depends on what: `name#version` → dependents (`name#version`).
fn dependents_index(packages: &[PackageRecord]) -> HashMap<String, Vec<String>> {
    let mut index: HashMap<String, Vec<String>> = HashMap::new();
    for p in packages {
        let me = format!("{}#{}", p.name, p.version);
        if let Some(resolved) = p.document.get("resolved").and_then(Value::as_object) {
            for target in resolved.values().filter_map(Value::as_str) {
                if target.contains('#') && target != me {
                    index
                        .entry(target.to_string())
                        .or_default()
                        .push(me.clone());
                }
            }
        }
    }
    index
}

fn package_json(p: &PackageRecord, resources: usize, dependents: Vec<String>) -> Value {
    let mut out = json!({
        "name": p.name,
        "version": p.version,
        "status": p.status,
        "installedAt": p.installed_at,
        "resourceCount": resources,
        "dependents": dependents,
    });
    if let (Some(dst), Some(src)) = (out.as_object_mut(), p.document.as_object()) {
        for (k, v) in src {
            dst.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    out
}

/// A FHIR id from a package file name (`StructureDefinition-foo.json` → `foo`).
fn id_from_path(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".json").unwrap_or(file);
    let stem = stem.split_once('-').map(|(_, rest)| rest).unwrap_or(stem);
    let id: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    if id.is_empty() { "resource".into() } else { id }
}

fn text_of(resource: &Value, key: &str) -> Option<String> {
    resource
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// `id-<8 hex of sha1(url)>` for a resource whose id is taken by a
/// different canonical, kept within FHIR's 64 characters; deterministic, so
/// a reinstall lands on the same id.
fn clash_id(id: &str, url: &str) -> String {
    let hash = super::tarball::sha1_hex(url.as_bytes());
    let keep = 64 - 9;
    format!("{}-{}", &id[..id.len().min(keep)], &hash[..8])
}

/// `id-version` for side-by-side installs, kept within FHIR's 64 characters.
fn suffixed_id(id: &str, version: &str) -> String {
    let version: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let candidate = format!("{id}-{version}");
    if candidate.len() <= 64 {
        return candidate;
    }
    let hash = super::tarball::sha1_hex(candidate.as_bytes());
    let keep = 64 - 9;
    format!("{}-{}", &id[..id.len().min(keep)], &hash[..8])
}

/// Whether a terminology-server failure is transient: a request that ran
/// past the server's timeout, or a write that waited out SQLite's busy
/// timeout behind one (the timed-out write keeps the lock until it ends).
fn is_transient_terminology_error(message: &str) -> bool {
    message.contains("database is locked")
        || message.contains("HTTP 408")
        || message.contains("HTTP 503")
        || message.contains("HTTP 504")
}

/// The canonical URL quoted in a per-resource `/import` error
/// (`ValueSet 'http://…' import failed: …`).
fn quoted_url(message: &str) -> Option<&str> {
    let start = message.find('\'')? + 1;
    let len = message[start..].find('\'')?;
    Some(&message[start..start + len])
}

/// Whether the terminology server refused a batch for its size: too large a
/// body (`413`), or more work than fits in its request timeout (`408`).
fn is_oversized_batch(message: &str) -> bool {
    message.contains("HTTP 413") || message.contains("HTTP 408")
}

/// Records the plan's non-fatal notes as job warnings (and log lines). A
/// dependency the registry no longer serves (`us.nlm.vsac#0.18.0`, needed by
/// US Core 7.0.0, is gone from packages.fhir.org) used to show up only inside
/// `result.plan`: the install "succeeded" and the IG's value sets from that
/// dependency were silently missing.
fn surface_plan_warnings(job: &Job, plan: &super::resolver::Plan) {
    let mut missing: HashSet<String> = HashSet::new();
    for node in &plan.nodes {
        if let super::resolver::NodeAction::Missing { error } = &node.action {
            missing.insert(node.key());
            let parents: Vec<&str> = node.required.iter().map(|r| r.parent.as_str()).collect();
            job.warn(
                &plan.root,
                node.key(),
                format!(
                    "dependency not installed (required by {}): {error}; resources and \
                     terminology from it are missing",
                    if parents.is_empty() {
                        "?".to_string()
                    } else {
                        parents.join(", ")
                    }
                ),
            );
        }
    }
    for w in &plan.warnings {
        // Missing nodes already have their own warning (the plan repeats
        // the lookup error as `key: error`).
        if missing
            .iter()
            .any(|k| w.starts_with(&format!("{k}:")) || w.starts_with(&format!("{k} (")))
        {
            continue;
        }
        job.warn(&plan.root, "plan", w.clone());
    }
}

/// Imports into the terminology server, retrying transient failures with
/// backoff: the whole batch when the request fails, otherwise only the
/// resources whose own error was transient. A batch refused for its size is
/// split in half and each half sent on its own. The import is an upsert, so
/// a retry of something that did land is harmless.
fn import_with_retry(
    client: &HtsClient,
    mut resources: Vec<Value>,
) -> futures::future::BoxFuture<'_, Result<ImportOutcome, String>> {
    Box::pin(async move {
        const DELAYS: [u64; 4] = [5, 15, 30, 60];
        let mut kept_errors: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut imported = 0;
        let mut status = 200;
        for delay in DELAYS.into_iter().map(Some).chain([None]) {
            let last = delay.is_none();
            match client.import(&resources).await {
                Err(err) if resources.len() > 1 && is_oversized_batch(&err) => {
                    let second = resources.split_off(resources.len() / 2);
                    for half in [resources, second] {
                        let labels: Vec<String> = half.iter().map(resource_label).collect();
                        match import_with_retry(client, half).await {
                            Ok(outcome) => {
                                imported += outcome.imported;
                                kept_errors.extend(outcome.errors);
                                warnings.extend(outcome.warnings);
                            }
                            Err(err) => kept_errors.extend(
                                labels
                                    .into_iter()
                                    .map(|label| format!("{label} import failed: {err}")),
                            ),
                        }
                    }
                    break;
                }
                Err(err) if !last && is_transient_terminology_error(&err) => {}
                Err(err) if kept_errors.is_empty() && imported == 0 => return Err(err),
                Err(err) => {
                    kept_errors.push(err);
                    break;
                }
                Ok(outcome) => {
                    status = outcome.status;
                    imported += outcome.imported;
                    warnings.extend(outcome.warnings);
                    let (transient, permanent): (Vec<String>, Vec<String>) = outcome
                        .errors
                        .into_iter()
                        .partition(|e| is_transient_terminology_error(e));
                    kept_errors.extend(permanent);
                    let retry: Vec<Value> = resources
                        .into_iter()
                        .filter(|r| {
                            r.get("url").and_then(Value::as_str).is_some_and(|url| {
                                transient.iter().any(|e| quoted_url(e) == Some(url))
                            })
                        })
                        .collect();
                    if transient.is_empty() || last || retry.is_empty() {
                        kept_errors.extend(transient);
                        break;
                    }
                    resources = retry;
                }
            }
            if let Some(secs) = delay {
                tokio::time::sleep(Duration::from_secs(secs)).await;
            }
        }
        Ok(ImportOutcome {
            status,
            imported,
            errors: kept_errors,
            warnings,
        })
    })
}

/// `ValueSet 'http://…'`, the way the terminology server names a resource
/// in its per-resource errors.
fn resource_label(resource: &Value) -> String {
    let resource_type = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or("resource");
    match resource.get("url").and_then(Value::as_str) {
        Some(url) => format!("{resource_type} '{url}'"),
        None => resource_type.to_string(),
    }
}

/// The package manager's own agent identity: a Device, as the other system
/// actors (`Device/hfs`, `Device/hfs-sync`) are.
pub const PACKAGE_MANAGER_DEVICE: &str = "Device/hfs-package-manager";

/// The `AuditEvent` of a package install / upgrade / uninstall
/// (DCM 110100 Application Activity). `who` — the console user or token
/// subject who asked — is the requestor, recorded as `who.identifier`
/// unless it is a literal reference; the package manager itself is a
/// Device agent beside it, or the only agent of a server-initiated job.
pub fn package_audit_event(
    observer: &str,
    tenant: &str,
    action: AuditAction,
    outcome: &str,
    description: String,
    package: &str,
    who: Option<&str>,
) -> helios_audit::AuditEvent {
    let builder = AuditEventBuilder::new(observer)
        .action(action)
        .outcome(outcome)
        .outcome_desc(description)
        .event_code(helios_audit::balp::event_codes::APPLICATION_ACTIVITY)
        .detail("package", package.to_string())
        .detail("tenant", tenant.to_string());
    let name = Some("HFS package manager".to_string());
    match who.filter(|w| !w.trim().is_empty()) {
        Some(user) => builder
            .agent(user, None, true)
            .secondary_agent(PACKAGE_MANAGER_DEVICE, name),
        None => builder.agent(PACKAGE_MANAGER_DEVICE, name, false),
    }
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_oversized_terminology_batch_is_split_until_it_fits() {
        use axum::{Json, Router, http::StatusCode, routing::post};
        // Refuses any Bundle of more than two resources, like a body limit.
        let sizes = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = sizes.clone();
        let app = Router::new().route(
            "/import",
            post(move |Json(bundle): Json<Value>| {
                let seen = seen.clone();
                async move {
                    let n = bundle["entry"].as_array().map_or(0, Vec::len);
                    seen.lock().unwrap().push(n);
                    if n > 2 {
                        (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({})))
                    } else {
                        (StatusCode::OK, Json(json!({"value_sets": n})))
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let resources: Vec<Value> = (0..5)
            .map(|i| json!({"resourceType": "ValueSet", "url": format!("http://x/vs{i}")}))
            .collect();
        let outcome = import_with_retry(&HtsClient::new(&base), resources)
            .await
            .unwrap();
        assert_eq!(outcome.imported, 5);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        // 5 -> 2 + 3 -> 3 splits into 1 + 2.
        assert_eq!(*sizes.lock().unwrap(), vec![5, 2, 3, 1, 2]);
    }

    #[tokio::test]
    async fn terminology_server_warnings_reach_the_outcome() {
        use axum::{Json, Router, routing::post};
        let app = Router::new().route(
            "/import",
            post(|| async {
                Json(json!({"code_systems": 0, "warnings": ["CodeSystem http://x|1 not replaced"]}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let outcome = import_with_retry(
            &HtsClient::new(&base),
            vec![json!({"resourceType": "CodeSystem", "url": "http://x"})],
        )
        .await
        .unwrap();
        assert!(outcome.errors.is_empty());
        assert_eq!(outcome.warnings, ["CodeSystem http://x|1 not replaced"]);
    }

    #[test]
    fn missing_dependencies_become_job_warnings() {
        use super::super::resolver::{NodeAction, Plan, PlanNode, Requirement};
        let node = |name: &str, version: &str, action: NodeAction, parent: Option<&str>| PlanNode {
            name: name.into(),
            version: Some(version.into()),
            required: parent
                .map(|p| {
                    vec![Requirement {
                        parent: p.into(),
                        range: version.into(),
                    }]
                })
                .unwrap_or_default(),
            action,
            depth: usize::from(parent.is_some()),
            dependencies: Vec::new(),
            title: None,
            fhir_versions: Vec::new(),
        };
        let plan = Plan {
            root: "hl7.fhir.us.core#7.0.0".into(),
            nodes: vec![
                node("hl7.fhir.us.core", "7.0.0", NodeAction::Install, None),
                node(
                    "us.nlm.vsac",
                    "0.18.0",
                    NodeAction::Missing {
                        error: "us.nlm.vsac#0.18.0 not found".into(),
                    },
                    Some("hl7.fhir.us.core#7.0.0"),
                ),
            ],
            install_order: vec!["hl7.fhir.us.core#7.0.0".into()],
            warnings: vec![
                "us.nlm.vsac#0.18.0: us.nlm.vsac#0.18.0 not found".into(),
                "hl7.fhir.us.core#7.0.0 is for FHIR 4.0.1; this server is R5".into(),
            ],
        };
        let table = JobTable::default();
        let job = table.create(
            JobKind::Install,
            "hl7.fhir.us.core#7.0.0",
            "default",
            json!({}),
            None,
        );
        surface_plan_warnings(&job, &plan);
        let view = job.view();
        assert_eq!(view.warnings.len(), 2, "{:?}", view.warnings);
        assert_eq!(view.warnings[0].resource, "us.nlm.vsac#0.18.0");
        assert!(
            view.warnings[0]
                .message
                .contains("required by hl7.fhir.us.core#7.0.0"),
            "{}",
            view.warnings[0].message
        );
        assert_eq!(view.warnings[1].resource, "plan");
        assert!(view.errors.is_empty(), "warnings do not fail the job");
        assert!(
            view.log
                .iter()
                .any(|l| l.contains("warning: ") && l.contains("us.nlm.vsac"))
        );
    }

    #[test]
    fn lock_and_timeout_failures_are_retried_and_others_are_not() {
        let locked = "ValueSet 'http://hl7.org/fhir/ValueSet/animal-species' import failed: Storage error: database is locked";
        assert!(is_transient_terminology_error(locked));
        assert!(is_transient_terminology_error(
            "terminology import HTTP 408: "
        ));
        assert!(!is_transient_terminology_error(
            "ValueSet 'http://x/vs' import failed: missing compose"
        ));
        assert_eq!(
            quoted_url(locked),
            Some("http://hl7.org/fhir/ValueSet/animal-species")
        );
        assert_eq!(quoted_url("terminology import HTTP 408: "), None);
    }

    #[test]
    fn specs_parse_in_all_three_forms() {
        assert_eq!(
            parse_spec("tw.gov.mohw.twcore#1.0.0").unwrap(),
            ("tw.gov.mohw.twcore".into(), Some("1.0.0".into()))
        );
        assert_eq!(
            parse_spec("hl7.fhir.uv.ips@1.1.0").unwrap(),
            ("hl7.fhir.uv.ips".into(), Some("1.1.0".into()))
        );
        assert_eq!(parse_spec(" a.b ").unwrap(), ("a.b".into(), None));
        assert!(parse_spec("../x#1").is_err());
        assert!(parse_spec("a#1/2").is_err());
        let r = InstallRequest {
            name: Some("a".into()),
            version: Some("".into()),
            ..InstallRequest::default()
        };
        assert_eq!(r.target().unwrap(), ("a".into(), None));
        assert!(InstallRequest::default().target().is_err());
    }

    #[test]
    fn ids_from_paths_and_side_by_side_suffixes_stay_valid() {
        assert_eq!(
            id_from_path("package/StructureDefinition-Patient-twcore.json"),
            "Patient-twcore"
        );
        assert_eq!(id_from_path("package/odd name.json"), "odd-name");
        assert_eq!(
            suffixed_id("Patient-twcore", "1.0.0"),
            "Patient-twcore-1.0.0"
        );
        let c = clash_id(
            "Condition-code",
            "https://twcore.mohw.gov.tw/ig/emr/SearchParameter/Condition-code",
        );
        assert_eq!(c.len(), "Condition-code".len() + 9);
        assert_eq!(
            c,
            clash_id(
                "Condition-code",
                "https://twcore.mohw.gov.tw/ig/emr/SearchParameter/Condition-code"
            )
        );
        assert_eq!(clash_id(&"y".repeat(64), "u").len(), 64);
        let long = "x".repeat(64);
        let s = suffixed_id(&long, "1.0.0");
        assert_eq!(s.len(), 64);
        assert_ne!(s, suffixed_id(&long, "2.0.0"));
    }

    #[test]
    fn dependents_come_from_resolved_dependencies() {
        let p = |name: &str, resolved: Value| PackageRecord {
            name: name.into(),
            version: "1".into(),
            status: "installed".into(),
            installed_at: Utc::now(),
            document: json!({"resolved": resolved}),
        };
        let packages = vec![
            p("a", json!({"core": "embedded", "b": "b#1"})),
            p("c", json!({"b": "b#1"})),
            p("b", json!({})),
        ];
        let index = dependents_index(&packages);
        assert_eq!(index["b#1"], ["a#1", "c#1"]);
        assert!(!index.contains_key("embedded"));
    }

    #[test]
    fn cache_dir_follows_the_sqlite_database() {
        let mut config = ServerConfig {
            database_url: Some("/data/fhir.db".into()),
            ..ServerConfig::default()
        };
        assert_eq!(
            cache_dir(&config),
            std::path::PathBuf::from("/data/packages")
        );
        config.packages.cache_dir = Some("/srv/pkgs".into());
        assert_eq!(cache_dir(&config), std::path::PathBuf::from("/srv/pkgs"));
        config.packages.cache_dir = None;
        config.database_url = None;
        config.data_dir = Some("/opt/hfs".into());
        assert_eq!(
            cache_dir(&config),
            std::path::PathBuf::from("/opt/hfs/packages")
        );
    }
}
