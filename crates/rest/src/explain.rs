//! Explained failures: a stable code and structured details for every
//! failure the console shows, next to the raw message.
//!
//! A package job's per-item problems ([`crate::packages::JobError`]) and a
//! REST error's OperationOutcome carry an [`ErrorCode`] (`code`, e.g.
//! `resource_type_not_in_version`) and the facts an explanation needs
//! (`details`: the resource type, the endpoint's FHIR release, the releases
//! that do have the type, the file inside the package, whether it is an
//! example). The console turns code + details into a plain-language cause and
//! a suggested action (`crates/ui` `explain.ftl`, `HfsExplain`); clients that
//! do not know the codes keep reading `message` / `diagnostics` as before.
//!
//! In an OperationOutcome the code is `issue.details.coding` in
//! [`CODE_SYSTEM`] and the details are one [`DETAIL_EXTENSION`] extension on
//! the issue with a sub-extension per fact (repeatable facts repeat).

use helios_fhir::FhirVersion;
use helios_persistence::error::{ConcurrencyError, StorageError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The CodeSystem of [`ErrorCode`] in OperationOutcome `issue.details.coding`.
pub const CODE_SYSTEM: &str = "https://medweave.healthymind.tech/fhir/CodeSystem/error-code";

/// The extension on an OperationOutcome issue that carries the details.
pub const DETAIL_EXTENSION: &str =
    "https://medweave.healthymind.tech/fhir/StructureDefinition/error-detail";

/// Why something failed (or was skipped). The serialized names are stable:
/// the console's explanations and scripts key on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The resource type exists in FHIR, but not in the endpoint's release
    /// (an R4B `SubscriptionStatus` sent to an R4 endpoint).
    ResourceTypeNotInVersion,
    /// The resource type exists in no FHIR release (a typo, wrong case).
    UnknownResourceType,
    /// The file or body is not valid JSON.
    InvalidJson,
    /// A package entry could not be read (bad path, too large, not a file).
    UnreadableEntry,
    /// The resource is structurally wrong (no `resourceType`, URL and body
    /// disagree, …).
    InvalidResource,
    /// The resource does not conform to its profile / the base specification.
    ProfileValidationFailed,
    /// The package (or the version asked for) is not in the registry.
    PackageNotFound,
    /// A dependency of the package could not be found.
    DependencyNotFound,
    /// The package is built for a neighbouring release (R4 ↔ R4B): installed,
    /// with resources of types the endpoint lacks skipped.
    PackageFhirVersionMismatch,
    /// The package is built for a release the endpoint cannot hold (an R5
    /// package for an R4 endpoint): refused.
    PackageFhirVersionIncompatible,
    /// The package registry could not be reached (network, timeout, 5xx).
    RegistryUnreachable,
    /// The package registry is switched off and the package is not cached.
    RegistryOff,
    /// The terminology server could not be reached.
    TerminologyUnreachable,
    /// The terminology server refused a resource.
    TerminologyRejected,
    /// Someone else changed the resource first (409 / 412).
    VersionConflict,
    /// The database failed.
    StorageError,
    /// Not allowed (401 / 403).
    PermissionDenied,
    /// The install preview (plan job) was discarded, so nothing can be
    /// installed from it any more (continue / retry refused).
    PreviewDiscarded,
    /// The install preview (plan job) was already installed from
    /// (`details.consumedBy` names the install job): continue refused.
    PreviewConsumed,
    /// A newer preview of the same install replaced this one
    /// (`details.supersededBy` names it): continue refused.
    PreviewSuperseded,
    /// An install was cancelled on request after it had written resources:
    /// they stay recorded against the package (a warning, not a failure).
    InstallCancelled,
    /// A `$reindex` of the whole tenant was refused because a rebuild of the
    /// tenant is already running (`details.jobId` names it: follow it).
    ReindexRunning,
    /// A `$reindex` job failed (the console reports it from the job status).
    ReindexFailed,
    /// A `$reindex` job was running when its server stopped (a restart or a
    /// crash): recorded as failed, its types still pending.
    ReindexInterrupted,
    /// The search index refused one resource during a `$reindex` (a document
    /// the index rejects outright, a stored row that cannot be read): it
    /// stays stored but unsearchable; rerunning fails the same way.
    ReindexResourceRejected,
    /// Anything else.
    Unknown,
}

impl ErrorCode {
    /// The stable code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ResourceTypeNotInVersion => "resource_type_not_in_version",
            Self::UnknownResourceType => "unknown_resource_type",
            Self::InvalidJson => "invalid_json",
            Self::UnreadableEntry => "unreadable_entry",
            Self::InvalidResource => "invalid_resource",
            Self::ProfileValidationFailed => "profile_validation_failed",
            Self::PackageNotFound => "package_not_found",
            Self::DependencyNotFound => "dependency_not_found",
            Self::PackageFhirVersionMismatch => "package_fhir_version_mismatch",
            Self::PackageFhirVersionIncompatible => "package_fhir_version_incompatible",
            Self::RegistryUnreachable => "registry_unreachable",
            Self::RegistryOff => "registry_off",
            Self::TerminologyUnreachable => "terminology_unreachable",
            Self::TerminologyRejected => "terminology_rejected",
            Self::VersionConflict => "version_conflict",
            Self::StorageError => "storage_error",
            Self::PermissionDenied => "permission_denied",
            Self::PreviewDiscarded => "preview_discarded",
            Self::PreviewConsumed => "preview_consumed",
            Self::PreviewSuperseded => "preview_superseded",
            Self::InstallCancelled => "install_cancelled",
            Self::ReindexRunning => "reindex_running",
            Self::ReindexFailed => "reindex_failed",
            Self::ReindexInterrupted => "reindex_interrupted",
            Self::ReindexResourceRejected => "reindex_resource_rejected",
            Self::Unknown => "unknown",
        }
    }

    /// Whether trying again later can succeed without changing anything
    /// (an outage, not a problem with the content).
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::RegistryUnreachable | Self::TerminologyUnreachable | Self::StorageError
        )
    }
}

impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A code with its details.
#[derive(Debug, Clone, PartialEq)]
pub struct Explained {
    /// The code.
    pub code: ErrorCode,
    /// The facts (camelCase keys; string, bool, number or string-array values).
    pub details: Map<String, Value>,
}

impl Explained {
    /// A code without details.
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            details: Map::new(),
        }
    }

    /// Adds one fact.
    pub fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.details.insert(key.to_string(), value.into());
        self
    }

    /// The details as a JSON object.
    pub fn details_json(&self) -> Value {
        Value::Object(self.details.clone())
    }

    /// Adds the code and details to the first issue of an OperationOutcome
    /// (`issue.details.coding` + the [`DETAIL_EXTENSION`] extension). The
    /// issue's text and `diagnostics` stay as they are.
    pub fn annotate_outcome(&self, outcome: &mut Value) {
        let Some(issue) = outcome
            .get_mut("issue")
            .and_then(Value::as_array_mut)
            .and_then(|issues| issues.first_mut())
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let details = issue.entry("details").or_insert_with(|| json!({}));
        if let Some(details) = details.as_object_mut() {
            let coding = details.entry("coding").or_insert_with(|| json!([]));
            if let Some(coding) = coding.as_array_mut() {
                coding.push(json!({"system": CODE_SYSTEM, "code": self.code.as_str()}));
            }
        }
        let mut facts = Vec::new();
        for (key, value) in &self.details {
            let values: Vec<&Value> = match value {
                Value::Array(items) => items.iter().collect(),
                other => vec![other],
            };
            for v in values {
                let fact = match v {
                    Value::Bool(b) => json!({"url": key, "valueBoolean": b}),
                    Value::Number(n) if n.is_i64() || n.is_u64() => {
                        json!({"url": key, "valueInteger": n})
                    }
                    Value::String(s) => json!({"url": key, "valueString": s}),
                    other => json!({"url": key, "valueString": other.to_string()}),
                };
                facts.push(fact);
            }
        }
        if !facts.is_empty() {
            let extension = issue.entry("extension").or_insert_with(|| json!([]));
            if let Some(list) = extension.as_array_mut() {
                list.push(json!({"url": DETAIL_EXTENSION, "extension": facts}));
            }
        }
    }
}

/// The release label of a version (`R4`, `R4B`, …).
pub fn release_label(version: FhirVersion) -> &'static str {
    version.as_str()
}

/// Why a resource type cannot be written to an endpoint of `version`:
/// [`ErrorCode::ResourceTypeNotInVersion`] when another release has it (with
/// `availableIn`), else [`ErrorCode::UnknownResourceType`].
pub fn resource_type_problem(resource_type: &str, version: FhirVersion) -> Explained {
    let available = crate::known_types::releases_with(resource_type);
    let code = if available.is_empty() {
        ErrorCode::UnknownResourceType
    } else {
        ErrorCode::ResourceTypeNotInVersion
    };
    let mut explained = Explained::new(code)
        .with("resourceType", resource_type)
        .with("fhirVersion", release_label(version));
    if !available.is_empty() {
        explained = explained.with("availableIn", available);
    }
    explained
}

/// The code of a storage failure.
pub fn classify_storage_error(error: &StorageError) -> ErrorCode {
    match error {
        StorageError::Concurrency(ConcurrencyError::VersionConflict { .. })
        | StorageError::Concurrency(ConcurrencyError::OptimisticLockFailure { .. }) => {
            ErrorCode::VersionConflict
        }
        StorageError::Validation(_) => ErrorCode::InvalidResource,
        StorageError::Tenant(_) => ErrorCode::PermissionDenied,
        _ => ErrorCode::StorageError,
    }
}

/// The code of a package registry failure, from the registry's message
/// (`Registry::fetch` / `Registry::doc` / the resolver report strings).
pub fn classify_registry_error(message: &str) -> ErrorCode {
    let m = message.to_ascii_lowercase();
    if m.contains("registry is off") || m.contains("hfs_package_registry=off") {
        return ErrorCode::RegistryOff;
    }
    if m.contains("invalid package name") {
        return ErrorCode::InvalidResource;
    }
    // Transport failures and server errors anywhere in the message mean the
    // registry did not answer; only a clean "not there" is a not-found.
    let unreachable = [
        "error sending request",
        "connection refused",
        "connect error",
        "dns error",
        "timed out",
        "timeout",
        "operation timed out",
        "http 5",
        "connection reset",
        "tcp connect",
        "error trying to connect",
    ];
    if unreachable.iter().any(|needle| m.contains(needle)) {
        return ErrorCode::RegistryUnreachable;
    }
    if m.contains("not found")
        || m.contains("http 404")
        || m.contains("http 410")
        || m.contains("no version of")
    {
        return ErrorCode::PackageNotFound;
    }
    if m.contains("shasum mismatch") || m.contains("archive is") {
        return ErrorCode::UnreadableEntry;
    }
    ErrorCode::RegistryUnreachable
}

/// The code of a terminology server failure, from its message: transport
/// failures are [`ErrorCode::TerminologyUnreachable`], everything else (the
/// server answered and refused) [`ErrorCode::TerminologyRejected`].
pub fn classify_terminology_error(message: &str) -> ErrorCode {
    let m = message.to_ascii_lowercase();
    let unreachable = [
        "error sending request",
        "connection refused",
        "connect error",
        "dns error",
        "timed out",
        "timeout",
        "http 502",
        "http 503",
        "http 504",
        "502 bad gateway",
        "503 service unavailable",
        "504 gateway timeout",
        "connection reset",
        "error trying to connect",
        "unreachable",
    ];
    if unreachable.iter().any(|needle| m.contains(needle)) {
        ErrorCode::TerminologyUnreachable
    } else {
        ErrorCode::TerminologyRejected
    }
}

/// Whether the package's `fhirVersions` and the endpoint's release are the
/// same release (`Same`), neighbours whose conformance resources are largely
/// interchangeable (`Near`: R4 ↔ R4B), or not compatible (`Far`). A package
/// without `fhirVersions` is `Same`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseFit {
    /// Built for this release (or declares none).
    Same,
    /// R4 package on an R4B endpoint or the reverse.
    Near,
    /// Any other mismatch (R5 on R4, R4 on R5, STU3, …).
    Far,
}

/// The release family of a `fhirVersions` entry (`4.0.1` → `r4`, `4.3.0` →
/// `r4b`, `5.0.0` → `r5`, `6.0.0-ballot3` → `r6`, `3.0.2` → `r3`).
pub fn release_of_version_string(v: &str) -> Option<&'static str> {
    let v = v.trim().to_ascii_lowercase();
    match v.as_str() {
        "r4" => return Some("r4"),
        "r4b" => return Some("r4b"),
        "r5" => return Some("r5"),
        "r6" => return Some("r6"),
        "r3" | "stu3" => return Some("r3"),
        _ => {}
    }
    if v.starts_with("4.0") {
        Some("r4")
    } else if v.starts_with("4.3") || v.starts_with("4.1") || v.starts_with("4.2") {
        Some("r4b")
    } else if v.starts_with("5.") || v.starts_with("4.4") || v.starts_with("4.5") {
        Some("r5")
    } else if v.starts_with("6.") {
        Some("r6")
    } else if v.starts_with("3.") {
        Some("r3")
    } else {
        None
    }
}

/// How a package's `fhirVersions` fit an endpoint `release` (`r4`, `r4b`, …).
pub fn release_fit(fhir_versions: &[String], release: &str) -> ReleaseFit {
    let release = release.to_ascii_lowercase();
    let families: Vec<&str> = fhir_versions
        .iter()
        .filter_map(|v| release_of_version_string(v))
        .collect();
    if families.is_empty() || families.contains(&release.as_str()) {
        return ReleaseFit::Same;
    }
    let near = |a: &str| matches!((a, release.as_str()), ("r4", "r4b") | ("r4b", "r4"));
    if families.iter().any(|f| near(f)) {
        ReleaseFit::Near
    } else {
        ReleaseFit::Far
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_stable_snake_case_and_serde_agrees() {
        for code in [
            ErrorCode::ResourceTypeNotInVersion,
            ErrorCode::RegistryUnreachable,
            ErrorCode::PackageFhirVersionMismatch,
            ErrorCode::Unknown,
        ] {
            assert_eq!(
                serde_json::to_value(code).unwrap(),
                Value::from(code.as_str())
            );
        }
        assert_eq!(
            ErrorCode::ResourceTypeNotInVersion.as_str(),
            "resource_type_not_in_version"
        );
        assert!(ErrorCode::RegistryUnreachable.retryable());
        assert!(ErrorCode::TerminologyUnreachable.retryable());
        assert!(ErrorCode::StorageError.retryable());
        assert!(!ErrorCode::ResourceTypeNotInVersion.retryable());
        assert!(!ErrorCode::ProfileValidationFailed.retryable());
    }

    #[cfg(feature = "R4")]
    #[test]
    fn subscription_status_on_r4_names_the_releases_that_have_it() {
        let e = resource_type_problem("SubscriptionStatus", FhirVersion::R4);
        assert_eq!(e.code, ErrorCode::ResourceTypeNotInVersion);
        assert_eq!(e.details["resourceType"], "SubscriptionStatus");
        assert_eq!(e.details["fhirVersion"], "R4");
        assert_eq!(e.details["availableIn"], json!(["R4B", "R5", "R6"]));

        let e = resource_type_problem("Patiënt", FhirVersion::R4);
        assert_eq!(e.code, ErrorCode::UnknownResourceType);
        assert!(!e.details.contains_key("availableIn"));
    }

    #[test]
    fn registry_messages_classify() {
        assert_eq!(
            classify_registry_error(
                "could not download a#1: https://packages.fhir.org/a/1: error sending request for url"
            ),
            ErrorCode::RegistryUnreachable
        );
        assert_eq!(
            classify_registry_error(
                "could not download a#1: https://x/a/1: HTTP 503 Service Unavailable"
            ),
            ErrorCode::RegistryUnreachable
        );
        assert_eq!(
            classify_registry_error("a not found: https://packages.fhir.org: HTTP 404 Not Found"),
            ErrorCode::PackageNotFound
        );
        assert_eq!(
            classify_registry_error("no version of a matches '2.x'"),
            ErrorCode::PackageNotFound
        );
        assert_eq!(
            classify_registry_error(
                "a#1 is not in the package cache and the registry is off (HFS_PACKAGE_REGISTRY=off): upload the .tgz"
            ),
            ErrorCode::RegistryOff
        );
    }

    #[test]
    fn terminology_messages_classify() {
        assert_eq!(
            classify_terminology_error(
                "error sending request for url (http://127.0.0.1:1/tx/import)"
            ),
            ErrorCode::TerminologyUnreachable
        );
        assert_eq!(
            classify_terminology_error("HTTP 503 Service Unavailable"),
            ErrorCode::TerminologyUnreachable
        );
        assert_eq!(
            classify_terminology_error("CodeSystem x: concept code is missing"),
            ErrorCode::TerminologyRejected
        );
    }

    #[test]
    fn release_fit_pairs_r4_and_r4b() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(release_fit(&v(&["4.0.1"]), "r4"), ReleaseFit::Same);
        assert_eq!(release_fit(&v(&[]), "r4b"), ReleaseFit::Same);
        assert_eq!(release_fit(&v(&["4.0.1"]), "r4b"), ReleaseFit::Near);
        assert_eq!(release_fit(&v(&["4.3.0"]), "r4"), ReleaseFit::Near);
        assert_eq!(
            release_fit(&v(&["4.0.1", "4.3.0"]), "r4b"),
            ReleaseFit::Same
        );
        assert_eq!(release_fit(&v(&["5.0.0"]), "r4"), ReleaseFit::Far);
        assert_eq!(release_fit(&v(&["3.0.2"]), "r4b"), ReleaseFit::Far);
        assert_eq!(release_fit(&v(&["4.0.1"]), "r5"), ReleaseFit::Far);
    }

    #[test]
    fn outcome_carries_code_and_details() {
        let mut outcome = json!({
            "resourceType": "OperationOutcome",
            "issue": [{"severity": "error", "code": "not-supported", "details": {"text": "x"}}]
        });
        Explained::new(ErrorCode::ResourceTypeNotInVersion)
            .with("resourceType", "SubscriptionStatus")
            .with("availableIn", vec!["R4B", "R5"])
            .annotate_outcome(&mut outcome);
        let issue = &outcome["issue"][0];
        assert_eq!(issue["details"]["text"], "x");
        assert_eq!(issue["details"]["coding"][0]["system"], CODE_SYSTEM);
        assert_eq!(
            issue["details"]["coding"][0]["code"],
            "resource_type_not_in_version"
        );
        let facts = issue["extension"][0]["extension"].as_array().unwrap();
        assert_eq!(issue["extension"][0]["url"], DETAIL_EXTENSION);
        assert_eq!(facts.len(), 3, "availableIn repeats: {facts:?}");
    }
}
