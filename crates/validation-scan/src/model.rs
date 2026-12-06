//! What a validation scan is: its request ([`ScanSpec`]), its durable record
//! ([`ScanRecord`]: state, cursor, counters) and the failing resources it
//! found ([`FailingResource`]).
//!
//! Every type here is serialised as the admin API shows it (camelCase JSON),
//! and the PostgreSQL store keeps the spec, cursor, counters and settings as
//! JSONB in the same shape.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Most distinct `(severity, code, path)` keys the summary tracks; issues of
/// further keys are counted in [`ScanCounters::issues_untracked`].
pub const MAX_ISSUE_KEYS: usize = 500;

/// Longest issue message kept (characters).
pub const MAX_MESSAGE_CHARS: usize = 500;

/// Lifecycle of a scan.
///
/// `queued → running → completed | failed | cancelled`, with `paused` as a
/// resting state a pause request leads to (from `queued` at once, from
/// `running` at the worker's next page boundary) and `resume` leaves for
/// `queued`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanState {
    /// Waiting for a worker.
    Queued,
    /// A worker holds it.
    Running,
    /// Stopped at a page boundary; `resume` continues from the cursor.
    Paused,
    /// Every planned resource was validated.
    Completed,
    /// Stopped by an error.
    Failed,
    /// Stopped by an operator.
    Cancelled,
}

impl ScanState {
    /// Storage / API spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Parses the storage spelling.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }

    /// No worker touches it again and it cannot be resumed.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }

    /// Holds the endpoint's one active-scan slot (queued, running, paused).
    pub fn is_active(self) -> bool {
        !self.is_terminal()
    }

    /// A worker is or will be working it.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

impl std::fmt::Display for ScanState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An operator's request the running worker acts on at its next page
/// boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanRequest {
    /// Checkpoint and go to `paused`.
    Pause,
    /// Checkpoint and go to `cancelled`.
    Cancel,
}

impl ScanRequest {
    /// Storage spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Cancel => "cancel",
        }
    }

    /// Parses the storage spelling.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pause" => Some(Self::Pause),
            "cancel" => Some(Self::Cancel),
            _ => None,
        }
    }
}

/// What to scan and how fast; every field has a server default
/// ([`crate::ScanConfig`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanSpec {
    /// Resource types to scan; empty = every type the endpoint holds.
    pub resource_types: Vec<String>,
    /// Resources validated at once (1–16).
    pub concurrency: Option<u32>,
    /// Resources read per page (10–1000).
    pub page_size: Option<u32>,
    /// Upper bound on resources validated per second; `0` = no limit.
    pub max_per_second: Option<u32>,
    /// Issues kept per failing resource (1–50).
    pub issues_per_resource: Option<u32>,
    /// Failing resources kept in the list (the counts are always complete).
    pub max_failures: Option<u32>,
    /// Skip resources the IG package manager installed (its
    /// `hfs_package_resources` rows, excluding pre-existing ones): package
    /// conformance resources and examples are not the endpoint's data, and
    /// their own defects would drown the verdict. Default `true`; counted in
    /// [`ScanCounters::skipped_package`].
    pub exclude_package_resources: bool,
    /// Skip `AuditEvent`: server-written, immutable, never updated by a
    /// client, so enforce cannot affect them. Default `true`; counted in
    /// [`ScanCounters::skipped_audit_events`]. A request naming `AuditEvent`
    /// in `resourceTypes` scans them regardless.
    pub exclude_audit_events: bool,
}

impl Default for ScanSpec {
    fn default() -> Self {
        Self {
            resource_types: Vec::new(),
            concurrency: None,
            page_size: None,
            max_per_second: None,
            issues_per_resource: None,
            max_failures: None,
            exclude_package_resources: true,
            exclude_audit_events: true,
        }
    }
}

/// [`ScanSpec`] with every default applied and every bound enforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanLimits {
    /// Resources validated at once.
    pub concurrency: u32,
    /// Resources read per page.
    pub page_size: u32,
    /// Resources per second; `0` = no limit.
    pub max_per_second: u32,
    /// Issues kept per failing resource.
    pub issues_per_resource: u32,
    /// Failing resources kept.
    pub max_failures: u32,
}

/// Where a scan is: the planned types, the one being read and the keyset
/// cursor inside it. Written with every checkpoint, so a resumed or
/// reclaimed scan continues after the last page it recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanCursor {
    /// Set once the types were listed and counted.
    pub planned: bool,
    /// Types to scan, in order.
    pub types: Vec<String>,
    /// Index into `types` of the type being read.
    pub type_index: usize,
    /// Storage cursor after the last recorded page of that type.
    pub after: Option<String>,
    /// Snapshot bound: only resources last updated at or before it are
    /// scanned, so a resource written during the scan is never counted
    /// twice (writes after it went through the write path's own validation).
    pub until: Option<DateTime<Utc>>,
}

impl ScanCursor {
    /// The type being read, if any is left.
    pub fn current_type(&self) -> Option<&str> {
        self.types.get(self.type_index).map(String::as_str)
    }
}

/// Counts of one resource type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TypeCounts {
    /// Resources the plan counted.
    pub planned: u64,
    /// Resources validated so far.
    pub scanned: u64,
    /// Resources with at least one error (enforce would refuse an update).
    pub invalid: u64,
    /// Resources with warnings but no error.
    pub warnings_only: u64,
    /// Resources skipped as package-installed.
    pub skipped: u64,
}

/// How often one `(severity, code, path)` issue occurred.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct IssueCount {
    /// `error`, `warning` or `information`.
    pub severity: String,
    /// OperationOutcome issue type (`structure`, `code-invalid`, …).
    pub code: String,
    /// FHIRPath of the element without array indices
    /// (`Observation.component.code`).
    pub path: String,
    /// Occurrences.
    pub count: u64,
    /// Resources it occurred in.
    pub resources: u64,
    /// One message, as an example.
    pub sample: String,
}

impl IssueCount {
    /// The summary key.
    pub fn key(severity: &str, code: &str, path: &str) -> String {
        format!("{severity}|{code}|{path}")
    }
}

/// Running totals of a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanCounters {
    /// Resources the plan counted (all types).
    pub planned: u64,
    /// Resources validated.
    pub scanned: u64,
    /// Resources without any error.
    pub valid: u64,
    /// Resources with at least one error.
    pub invalid: u64,
    /// Valid resources that still had warnings.
    pub warnings_only: u64,
    /// Resources that could not be validated (unparseable rows).
    pub unreadable: u64,
    /// Package-installed resources skipped
    /// ([`ScanSpec::exclude_package_resources`]); part of `planned`.
    pub skipped_package: u64,
    /// `AuditEvent`s left out of the plan
    /// ([`ScanSpec::exclude_audit_events`]); not part of `planned`.
    pub skipped_audit_events: u64,
    /// Per resource type.
    pub by_type: BTreeMap<String, TypeCounts>,
    /// Per `(severity, code, path)`, keyed by [`IssueCount::key`].
    pub issues: BTreeMap<String, IssueCount>,
    /// Issues of keys beyond [`MAX_ISSUE_KEYS`].
    pub issues_untracked: u64,
    /// Failing resources written to the list.
    pub failures_recorded: u64,
    /// Failing resources left out of the list (its cap was reached).
    pub failures_dropped: u64,
}

impl ScanCounters {
    /// Whole-number progress, when the plan is known (skipped package
    /// resources count as done).
    pub fn percent(&self) -> Option<u8> {
        (self.planned > 0).then(|| {
            let done = (self.scanned + self.skipped_package).min(self.planned);
            ((done * 100) / self.planned).min(100) as u8
        })
    }

    /// Adds one resource skipped as package-installed.
    pub fn add_skipped_package(&mut self, resource_type: &str) {
        self.by_type
            .entry(resource_type.to_string())
            .or_default()
            .skipped += 1;
        self.skipped_package += 1;
    }

    /// The issue rows, most frequent first.
    pub fn issues_sorted(&self) -> Vec<&IssueCount> {
        let mut v: Vec<&IssueCount> = self.issues.values().collect();
        v.sort_by(|a, b| {
            severity_rank(&a.severity)
                .cmp(&severity_rank(&b.severity))
                .then(b.resources.cmp(&a.resources))
                .then(b.count.cmp(&a.count))
                .then(a.path.cmp(&b.path))
        });
        v
    }

    /// Adds one validated resource.
    pub fn add(&mut self, resource_type: &str, issues: &[ScanIssue]) {
        let errors = issues.iter().filter(|i| i.is_error()).count();
        let t = self.by_type.entry(resource_type.to_string()).or_default();
        t.scanned += 1;
        self.scanned += 1;
        if errors > 0 {
            t.invalid += 1;
            self.invalid += 1;
        } else {
            self.valid += 1;
            if !issues.is_empty() {
                t.warnings_only += 1;
                self.warnings_only += 1;
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for i in issues {
            let key = IssueCount::key(&i.severity, &i.code, &i.path_key());
            let first_in_resource = seen.insert(key.clone());
            let tracked = self.issues.len();
            match self.issues.get_mut(&key) {
                Some(c) => {
                    c.count += 1;
                    if first_in_resource {
                        c.resources += 1;
                    }
                }
                None if tracked < MAX_ISSUE_KEYS => {
                    self.issues.insert(
                        key,
                        IssueCount {
                            severity: i.severity.clone(),
                            code: i.code.clone(),
                            path: i.path_key(),
                            count: 1,
                            resources: 1,
                            sample: i.message.clone(),
                        },
                    );
                }
                None => self.issues_untracked += 1,
            }
        }
    }

    /// Adds one resource that could not be validated.
    pub fn add_unreadable(&mut self, resource_type: &str) {
        let t = self.by_type.entry(resource_type.to_string()).or_default();
        t.scanned += 1;
        self.scanned += 1;
        self.unreadable += 1;
    }
}

fn severity_rank(s: &str) -> u8 {
    match s {
        "fatal" => 0,
        "error" => 1,
        "warning" => 2,
        _ => 3,
    }
}

/// One validator issue, as the scan keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanIssue {
    /// `error`, `warning`, `information`.
    pub severity: String,
    /// OperationOutcome issue type.
    pub code: String,
    /// FHIRPath of the element (`Observation.component[1].code`).
    pub path: String,
    /// What is wrong.
    pub message: String,
}

impl ScanIssue {
    /// An issue, its message cut to [`MAX_MESSAGE_CHARS`].
    pub fn new(
        severity: impl Into<String>,
        code: impl Into<String>,
        path: impl Into<String>,
        message: &str,
    ) -> Self {
        Self {
            severity: severity.into(),
            code: code.into(),
            path: path.into(),
            message: truncate(message, MAX_MESSAGE_CHARS),
        }
    }

    /// Error (or fatal) severity: enforce refuses a write with one.
    pub fn is_error(&self) -> bool {
        self.severity == "error" || self.severity == "fatal"
    }

    /// The path without array indices, the summary key.
    pub fn path_key(&self) -> String {
        strip_indices(&self.path)
    }
}

/// `a.b[2].c[0]` → `a.b.c`.
pub fn strip_indices(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut depth = 0usize;
    for ch in path.chars() {
        match ch {
            '[' => depth += 1,
            ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max).collect();
        t.push('…');
        t
    }
}

/// One resource enforce would refuse to update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct FailingResource {
    /// Resource type.
    pub resource_type: String,
    /// Logical id.
    pub resource_id: String,
    /// `meta.versionId` of the version validated.
    pub version_id: Option<String>,
    /// Errors found.
    pub error_count: u32,
    /// Warnings found.
    pub warning_count: u32,
    /// Distinct issue codes of its errors (the list filter).
    pub codes: Vec<String>,
    /// The first issues, errors first (capped per resource).
    pub issues: Vec<ScanIssue>,
}

impl FailingResource {
    /// Builds the entry of a resource from all its issues, keeping `keep`.
    pub fn from_issues(
        resource_type: &str,
        resource_id: &str,
        version_id: Option<String>,
        issues: &[ScanIssue],
        keep: usize,
    ) -> Self {
        let mut ordered: Vec<&ScanIssue> = issues.iter().filter(|i| i.is_error()).collect();
        ordered.extend(issues.iter().filter(|i| !i.is_error()));
        let mut codes: Vec<String> = issues
            .iter()
            .filter(|i| i.is_error())
            .map(|i| i.code.clone())
            .collect();
        codes.sort();
        codes.dedup();
        Self {
            resource_type: resource_type.to_string(),
            resource_id: resource_id.to_string(),
            version_id,
            error_count: issues.iter().filter(|i| i.is_error()).count() as u32,
            warning_count: issues.iter().filter(|i| !i.is_error()).count() as u32,
            codes,
            issues: ordered.into_iter().take(keep.max(1)).cloned().collect(),
        }
    }
}

/// A scan as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRecord {
    /// Scan id (UUID).
    pub id: String,
    /// The endpoint's stable id.
    pub endpoint_id: String,
    /// The endpoint's name when the scan started.
    pub endpoint_name: String,
    /// The tenant scanned.
    pub tenant_id: String,
    /// Lifecycle state.
    pub state: ScanState,
    /// A pending operator request for the running worker.
    pub requested: Option<ScanRequest>,
    /// The request.
    pub spec: ScanSpec,
    /// The effective limits.
    pub limits: ScanLimits,
    /// The validator settings the endpoint used when the scan started
    /// (what enforce would apply), as [`crate::ScanEngine::settings`] put it.
    pub settings: serde_json::Value,
    /// Where it is.
    pub cursor: ScanCursor,
    /// Totals so far.
    pub counters: ScanCounters,
    /// Why it failed.
    pub error: Option<String>,
    /// The `cluster_jobs` row working it.
    pub cluster_job_id: Option<String>,
    /// Lease token of the worker that may write checkpoints.
    pub fencing_token: i64,
    /// Who started it.
    pub created_by: Option<String>,
    /// When it was started.
    pub created_at: DateTime<Utc>,
    /// When a worker first took it.
    pub started_at: Option<DateTime<Utc>>,
    /// Last checkpoint or state change.
    pub updated_at: DateTime<Utc>,
    /// When it reached a terminal state.
    pub finished_at: Option<DateTime<Utc>>,
}

impl ScanRecord {
    /// "Safe to enable enforce": a completed scan without invalid resources.
    pub fn safe_for_enforce(&self) -> bool {
        self.state == ScanState::Completed && self.counters.invalid == 0
    }
}

/// Which failing resources to list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FailureFilter {
    /// Only this resource type.
    pub resource_type: Option<String>,
    /// Only resources with an error of this issue code.
    pub code: Option<String>,
}

impl FailureFilter {
    /// Whether `f` passes.
    pub fn matches(&self, f: &FailingResource) -> bool {
        self.resource_type
            .as_deref()
            .is_none_or(|t| f.resource_type == t)
            && self
                .code
                .as_deref()
                .is_none_or(|c| f.codes.iter().any(|x| x == c))
    }
}

/// One page of failing resources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailurePage {
    /// Matching resources in all.
    pub total: u64,
    /// This page, ordered by type then id.
    pub items: Vec<FailingResource>,
}

/// A definition the server seeds itself from the FHIR specification (the
/// core SearchParameters and CompartmentDefinitions, canonical URLs under
/// `http://hl7.org/fhir/`). Like package-installed resources it is not the
/// endpoint's own data, and its spec-level warnings (spd-0 on `_content`, …)
/// would drown a fresh endpoint's verdict, so `exclude_package_resources`
/// skips it too.
pub fn is_builtin_definition(resource_type: &str, resource: Option<&serde_json::Value>) -> bool {
    matches!(resource_type, "SearchParameter" | "CompartmentDefinition")
        && resource
            .and_then(|r| r.get("url"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|url| url.starts_with("http://hl7.org/fhir/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_definitions_are_the_spec_seeded_search_parameters_and_compartments() {
        let sp = serde_json::json!({"resourceType": "SearchParameter", "url": "http://hl7.org/fhir/SearchParameter/Patient-name"});
        let cd = serde_json::json!({"resourceType": "CompartmentDefinition", "url": "http://hl7.org/fhir/CompartmentDefinition/patient"});
        let own = serde_json::json!({"resourceType": "SearchParameter", "url": "https://example.org/fhir/SearchParameter/mrn"});
        let core_profile = serde_json::json!({"resourceType": "StructureDefinition", "url": "http://hl7.org/fhir/StructureDefinition/Patient"});
        assert!(is_builtin_definition("SearchParameter", Some(&sp)));
        assert!(is_builtin_definition("CompartmentDefinition", Some(&cd)));
        // The endpoint's own definitions are its data.
        assert!(!is_builtin_definition("SearchParameter", Some(&own)));
        // Only the kinds the server seeds; no url, no resource: not built in.
        assert!(!is_builtin_definition(
            "StructureDefinition",
            Some(&core_profile)
        ));
        assert!(!is_builtin_definition(
            "SearchParameter",
            Some(&serde_json::json!({"resourceType": "SearchParameter"}))
        ));
        assert!(!is_builtin_definition("SearchParameter", None));
    }

    fn issue(sev: &str, code: &str, path: &str) -> ScanIssue {
        ScanIssue::new(sev, code, path, "m")
    }

    #[test]
    fn strip_indices_drops_brackets() {
        assert_eq!(strip_indices("A.b[2].c[0]"), "A.b.c");
        assert_eq!(strip_indices("A"), "A");
        assert_eq!(strip_indices("A.x[a[1]].y"), "A.x.y");
    }

    #[test]
    fn counters_add_classifies_and_aggregates() {
        let mut c = ScanCounters::default();
        c.add("Patient", &[]);
        c.add(
            "Patient",
            &[
                issue("error", "structure", "Patient.name[0].x"),
                issue("error", "structure", "Patient.name[1].x"),
                issue("warning", "invalid", "Patient"),
            ],
        );
        c.add("Observation", &[issue("warning", "invalid", "Observation")]);
        c.add_unreadable("Observation");
        assert_eq!(c.scanned, 4);
        assert_eq!(c.valid, 2);
        assert_eq!(c.invalid, 1);
        assert_eq!(c.warnings_only, 1);
        assert_eq!(c.unreadable, 1);
        assert_eq!(c.by_type["Patient"].invalid, 1);
        assert_eq!(c.by_type["Observation"].warnings_only, 1);
        let k = IssueCount::key("error", "structure", "Patient.name.x");
        assert_eq!(c.issues[&k].count, 2);
        assert_eq!(c.issues[&k].resources, 1);
        assert_eq!(c.issues_sorted()[0].severity, "error");
    }

    #[test]
    fn spec_defaults_exclude_packages_and_audit_events() {
        let d = ScanSpec::default();
        assert!(d.exclude_package_resources && d.exclude_audit_events);
        // A stored or posted spec without the fields gets the defaults.
        let old: ScanSpec = serde_json::from_str(r#"{"resourceTypes":["Patient"]}"#).unwrap();
        assert!(old.exclude_package_resources && old.exclude_audit_events);
        let off: ScanSpec =
            serde_json::from_str(r#"{"excludePackageResources":false,"excludeAuditEvents":false}"#)
                .unwrap();
        assert!(!off.exclude_package_resources && !off.exclude_audit_events);
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["excludePackageResources"], true);
        assert_eq!(v["excludeAuditEvents"], true);
    }

    #[test]
    fn skipped_package_resources_count_toward_progress() {
        let mut c = ScanCounters {
            planned: 4,
            ..Default::default()
        };
        c.add("Patient", &[]);
        c.add_skipped_package("StructureDefinition");
        c.add_skipped_package("StructureDefinition");
        assert_eq!(c.percent(), Some(75));
        assert_eq!(c.skipped_package, 2);
        assert_eq!(c.scanned, 1);
        assert_eq!(c.by_type["StructureDefinition"].skipped, 2);
        assert_eq!(c.by_type["StructureDefinition"].scanned, 0);
    }

    #[test]
    fn issue_keys_are_capped() {
        let mut c = ScanCounters::default();
        for n in 0..(MAX_ISSUE_KEYS + 5) {
            c.add("P", &[issue("error", "x", &format!("P.f{n}"))]);
        }
        assert_eq!(c.issues.len(), MAX_ISSUE_KEYS);
        assert_eq!(c.issues_untracked, 5);
    }

    #[test]
    fn failing_resource_orders_errors_first_and_caps() {
        let f = FailingResource::from_issues(
            "Patient",
            "p1",
            Some("2".into()),
            &[
                issue("warning", "w", "P.a"),
                issue("error", "structure", "P.b"),
                issue("error", "code-invalid", "P.c"),
                issue("error", "structure", "P.d"),
            ],
            2,
        );
        assert_eq!(f.error_count, 3);
        assert_eq!(f.warning_count, 1);
        assert_eq!(f.issues.len(), 2);
        assert!(f.issues.iter().all(ScanIssue::is_error));
        assert_eq!(f.codes, vec!["code-invalid", "structure"]);
        assert!(
            FailureFilter {
                resource_type: Some("Patient".into()),
                code: Some("code-invalid".into())
            }
            .matches(&f)
        );
        assert!(
            !FailureFilter {
                resource_type: None,
                code: Some("w".into())
            }
            .matches(&f)
        );
    }

    #[test]
    fn messages_are_truncated() {
        let long = "x".repeat(MAX_MESSAGE_CHARS + 10);
        let i = ScanIssue::new("error", "c", "p", &long);
        assert_eq!(i.message.chars().count(), MAX_MESSAGE_CHARS + 1);
    }

    #[test]
    fn states_round_trip() {
        for s in [
            ScanState::Queued,
            ScanState::Running,
            ScanState::Paused,
            ScanState::Completed,
            ScanState::Failed,
            ScanState::Cancelled,
        ] {
            assert_eq!(ScanState::parse(s.as_str()), Some(s));
        }
        assert!(ScanState::Paused.is_active() && !ScanState::Paused.is_live());
        assert_eq!(
            ScanCounters {
                planned: 3,
                scanned: 1,
                ..Default::default()
            }
            .percent(),
            Some(33)
        );
    }
}
