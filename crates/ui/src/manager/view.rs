//! View models of the manager pages: plain data, no markup, no Fluent
//! lookups (templates resolve the `*_key` fields), so they are unit-testable.

use chrono::{DateTime, Utc};
use helios_endpoints::model::TerminologyValidation;
use helios_endpoints::sync::{SyncPeer, SyncRunState, SyncTrigger};
use helios_endpoints::{
    AuthMode, Endpoint, EndpointAuth, EndpointStatus, ManagedBy, ValidationMode, ValidationSettings,
};

use super::backend::{EndpointStats, SyncJobView};
use super::forms::release_label;

/// The server's environment defaults a section inherits when `null`
/// (`HFS_AUTH_*`, `HFS_VALIDATION_*`, …), shown read-only next to the
/// "Inherit from server" toggle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvDefaults {
    /// `HFS_AUTH_MODE`.
    pub auth_mode: AuthMode,
    /// `HFS_AUTH_ISSUER`.
    pub auth_issuer: Option<String>,
    /// `HFS_AUTH_AUDIENCE`.
    pub auth_audience: Option<String>,
    /// `HFS_AUTH_JWKS_URL`.
    pub auth_jwks_url: Option<String>,
    /// `HFS_VALIDATION_MODE`.
    pub validation_mode: ValidationMode,
    /// `HFS_VALIDATION_TERMINOLOGY`.
    pub validation_terminology: TerminologyValidation,
    /// `HFS_TERMINOLOGY_SERVER`.
    pub terminology_server: Option<String>,
    /// `HFS_CORS_ORIGINS`.
    pub cors_origins: Option<String>,
    /// `HFS_RATE_LIMIT_ANONYMOUS` / `_AUTHENTICATED`.
    pub rate_limit: (Option<String>, Option<String>),
}

impl EnvDefaults {
    /// Reads the process environment.
    pub fn from_env() -> Self {
        let mut env = Self::from_lookup(|k| std::env::var(k).ok());
        // `auto` follows the terminology service the server actually runs
        // (embedded by default when built in), as validation does.
        if Self::terminology_auto(|k| std::env::var(k).ok())
            && crate::editor::terminology_service().is_some()
        {
            env.validation_terminology = TerminologyValidation::Remote;
        }
        env
    }

    /// Whether `HFS_VALIDATION_TERMINOLOGY` is `auto` (or unset).
    fn terminology_auto(get: impl Fn(&str) -> Option<String>) -> bool {
        get("HFS_VALIDATION_TERMINOLOGY")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .is_none_or(|v| v == "auto")
    }

    /// Reads through `get` (tests).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Self {
        let get = |k: &str| {
            get(k)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Self {
            // As helios-auth reads it: `HFS_AUTH_MODE` wins; without it the
            // legacy `HFS_AUTH_ENABLED=true` means full; an unrecognised
            // value reads as the protective setting (the server refuses to
            // start on one anyway).
            auth_mode: match get("HFS_AUTH_MODE") {
                Some(raw) => match helios_auth::config::AuthMode::parse(&raw) {
                    Some(helios_auth::config::AuthMode::Off) => AuthMode::Off,
                    Some(helios_auth::config::AuthMode::WriteProtect) => AuthMode::WriteProtect,
                    _ => AuthMode::Full,
                },
                None if helios_env_switch::switch_or(
                    "HFS_AUTH_ENABLED",
                    get("HFS_AUTH_ENABLED").as_deref(),
                    false,
                    true,
                ) =>
                {
                    AuthMode::Full
                }
                None => AuthMode::Off,
            },
            auth_issuer: get("HFS_AUTH_ISSUER"),
            auth_audience: get("HFS_AUTH_AUDIENCE"),
            auth_jwks_url: get("HFS_AUTH_JWKS_URL"),
            validation_mode: match get("HFS_VALIDATION_MODE").as_deref() {
                Some("log") => ValidationMode::Log,
                Some("enforce") => ValidationMode::Enforce,
                _ => ValidationMode::Off,
            },
            validation_terminology: match get("HFS_VALIDATION_TERMINOLOGY").as_deref() {
                Some("off") => TerminologyValidation::Off,
                Some("remote") => TerminologyValidation::Remote,
                Some("remote-only") => TerminologyValidation::RemoteOnly,
                Some("embedded") => TerminologyValidation::Embedded,
                // `auto` (the default): remote when a terminology service
                // is configured (`HFS_TERMINOLOGY=off` drops a named server).
                _ => match get("HFS_TERMINOLOGY")
                    .map(|v| v.to_ascii_lowercase())
                    .as_deref()
                {
                    Some("embedded") | Some("remote") => TerminologyValidation::Remote,
                    None if get("HFS_TERMINOLOGY_SERVER").is_some() => {
                        TerminologyValidation::Remote
                    }
                    _ => TerminologyValidation::Embedded,
                },
            },
            terminology_server: get("HFS_TERMINOLOGY_SERVER"),
            cors_origins: get("HFS_CORS_ORIGINS"),
            rate_limit: (
                get("HFS_RATE_LIMIT_ANONYMOUS"),
                get("HFS_RATE_LIMIT_AUTHENTICATED"),
            ),
        }
    }
}

/// A status / mode badge: icon + text, never colour alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Badge {
    /// Tone modifier: `ok`, `info`, `warn`, `danger`, `muted`, `accent`.
    pub tone: &'static str,
    /// Icon name.
    pub icon: &'static str,
    /// Fluent key of the text.
    pub key: &'static str,
    /// The value comes from the server environment (section inherited).
    pub inherited: bool,
}

/// Lifecycle badge.
pub fn status_badge(status: EndpointStatus) -> Badge {
    let (tone, icon, key) = match status {
        EndpointStatus::Enabled => ("ok", "check-circle", "mgr-status-enabled"),
        EndpointStatus::Disabled => ("muted", "stop-circle", "mgr-status-disabled"),
        EndpointStatus::Provisioning => ("info", "sync", "mgr-status-provisioning"),
        EndpointStatus::Deleted => ("danger", "trash", "mgr-status-deleted"),
    };
    Badge {
        tone,
        icon,
        key,
        inherited: false,
    }
}

/// Effective FHIR auth mode badge.
pub fn auth_badge(auth: Option<&EndpointAuth>, env: &EnvDefaults) -> Badge {
    let mode = auth.map(|a| a.mode).unwrap_or(env.auth_mode);
    let (tone, icon, key) = match mode {
        AuthMode::Off => ("warn", "unlock", "mgr-auth-off"),
        AuthMode::WriteProtect => ("info", "lock", "mgr-auth-write-protect"),
        AuthMode::Full => ("ok", "shield", "mgr-auth-full"),
    };
    Badge {
        tone,
        icon,
        key,
        inherited: auth.is_none(),
    }
}

/// Effective validation mode badge.
pub fn validation_badge(v: Option<&ValidationSettings>, env: &EnvDefaults) -> Badge {
    let mode = v.map(|v| v.mode).unwrap_or(env.validation_mode);
    let (tone, icon, key) = match mode {
        ValidationMode::Off => ("muted", "x", "mgr-validation-off"),
        ValidationMode::Log => ("info", "eye", "mgr-validation-log"),
        ValidationMode::Enforce => ("accent", "check-circle", "mgr-validation-enforce"),
    };
    Badge {
        tone,
        icon,
        key,
        inherited: v.is_none(),
    }
}

/// Fluent key of an auth mode (form options, summaries).
pub fn auth_mode_key(mode: AuthMode) -> &'static str {
    match mode {
        AuthMode::Off => "mgr-auth-off",
        AuthMode::WriteProtect => "mgr-auth-write-protect",
        AuthMode::Full => "mgr-auth-full",
    }
}

/// Form value of an auth mode.
pub fn auth_mode_value(mode: AuthMode) -> &'static str {
    match mode {
        AuthMode::Off => "off",
        AuthMode::WriteProtect => "write-protect",
        AuthMode::Full => "full",
    }
}

/// Form value of a validation mode.
pub fn validation_mode_value(mode: ValidationMode) -> &'static str {
    match mode {
        ValidationMode::Off => "off",
        ValidationMode::Log => "log",
        ValidationMode::Enforce => "enforce",
    }
}

/// Form value of a terminology validation mode.
pub fn terminology_validation_value(t: TerminologyValidation) -> &'static str {
    match t {
        TerminologyValidation::Off => "off",
        TerminologyValidation::Embedded => "embedded",
        TerminologyValidation::Remote => "remote",
        TerminologyValidation::RemoteOnly => "remote-only",
    }
}

/// Options of a radio_cards / field_select group from `(value, label key,
/// description key)` triples; `selected` is the current value.
pub fn options(
    i18n: &crate::I18n,
    items: &[(&str, &str, &str)],
    selected: &str,
) -> Vec<helios_ui_chrome::ds::Opt> {
    items
        .iter()
        .map(|(value, label, desc)| {
            let o =
                helios_ui_chrome::ds::Opt::new(*value, i18n.t(label)).selected(*value == selected);
            if desc.is_empty() {
                o
            } else {
                o.desc(i18n.t(desc))
            }
        })
        .collect()
}

/// The FHIR auth modes (one label per mode everywhere, audit G2-08).
pub const AUTH_MODES: [(&str, &str, &str); 3] = [
    ("off", "mgr-auth-mode-off", "mgr-auth-mode-off-desc"),
    (
        "write-protect",
        "mgr-auth-mode-write-protect",
        "mgr-auth-mode-write-protect-desc",
    ),
    ("full", "mgr-auth-mode-full", "mgr-auth-mode-full-desc"),
];

/// The validation modes.
pub const VALIDATION_MODES: [(&str, &str, &str); 3] = [
    (
        "off",
        "mgr-validation-mode-off",
        "mgr-validation-mode-off-desc",
    ),
    (
        "log",
        "mgr-validation-mode-log",
        "mgr-validation-mode-log-desc",
    ),
    (
        "enforce",
        "mgr-validation-mode-enforce",
        "mgr-validation-mode-enforce-desc",
    ),
];

/// Terminology checking during validation.
pub const TERM_CHECKS: [(&str, &str, &str); 4] = [
    ("off", "mgr-term-check-off", ""),
    ("embedded", "mgr-term-check-embedded", ""),
    ("remote", "mgr-term-check-remote", ""),
    ("remote-only", "mgr-term-check-remote-only", ""),
];

/// Console access to an endpoint's data.
pub const CONSOLE_ACCESS: [(&str, &str, &str); 3] = [
    (
        "role-based",
        "mgr-console-access-role-based",
        "mgr-console-access-role-based-desc",
    ),
    (
        "read-only",
        "mgr-console-access-read-only",
        "mgr-console-access-read-only-desc",
    ),
    (
        "off",
        "mgr-console-access-off",
        "mgr-console-access-off-desc",
    ),
];

/// What a duplicate copies (G2-22, G6-26: three explained choices).
pub const DUPLICATE_DATA: [(&str, &str, &str); 3] = [
    ("none", "mgr-dup-data-none", "mgr-dup-data-none-desc"),
    (
        "current",
        "mgr-dup-data-current",
        "mgr-dup-data-current-desc",
    ),
    (
        "history",
        "mgr-dup-data-history",
        "mgr-dup-data-history-desc",
    ),
];

/// FHIR version options ("FHIR R4") of the enabled releases.
pub fn version_options(
    versions: &[&'static str],
    selected: &str,
) -> Vec<helios_ui_chrome::ds::Opt> {
    versions
        .iter()
        .map(|v| helios_ui_chrome::ds::Opt::new(*v, format!("FHIR {v}")).selected(*v == selected))
        .collect()
}

/// The label key of a raw configuration value in a revision diff
/// (`auth.mode` = `full` → "SMART required"), so history speaks the same
/// words as the settings (audit G2-08).
pub fn diff_value_key(path: &str, value: &str) -> Option<&'static str> {
    let table: &'static [(&'static str, &'static str, &'static str)] = match path {
        "auth.mode" => &AUTH_MODES,
        "validation.mode" => &VALIDATION_MODES,
        "validation.terminology" => &TERM_CHECKS,
        "consoleAccess" => &CONSOLE_ACCESS,
        _ => return None,
    };
    table
        .iter()
        .find(|(v, _, _)| *v == value)
        .map(|(_, k, _)| *k)
}

/// Short relative time ("3 min", "2 h", "5 d"), the overview's last-write
/// column; the full timestamp goes in a `title`.
pub fn ago(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - at).num_seconds().max(0);
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h", secs / 3600),
        _ => format!("{} d", secs / 86_400),
    }
}

/// SVG polyline points for a sparkline of `values` in a `w`×`h` box.
pub fn sparkline_points(values: &[u64], w: f64, h: f64) -> String {
    if values.len() < 2 {
        return String::new();
    }
    let max = values.iter().copied().max().unwrap_or(0).max(1) as f64;
    let step = w / (values.len() - 1) as f64;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = i as f64 * step;
            let y = h - (*v as f64 / max) * (h - 2.0) - 1.0;
            format!("{x:.1},{y:.1}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One endpoint card of the overview.
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointCard {
    /// Name (URL segment of the console).
    pub name: String,
    /// Display name.
    pub display_name: String,
    /// Description.
    pub description: String,
    /// Public FHIR base URL.
    pub base_url: String,
    /// `R4`…
    pub fhir_version: &'static str,
    /// Lifecycle.
    pub status: Badge,
    /// Raw status slug (filters).
    pub status_slug: &'static str,
    /// FHIR auth.
    pub auth: Badge,
    /// Validation.
    pub validation: Badge,
    /// Stored resources, when counted.
    pub resources: Option<u64>,
    /// Resource types in use, when counted.
    pub types: Option<usize>,
    /// Traffic.
    pub stats: Option<EndpointStats>,
    /// Sparkline points (empty = no series).
    pub sparkline: String,
    /// Last write, relative.
    pub last_write: Option<String>,
    /// Sync state across jobs touching this endpoint.
    pub sync: Option<Badge>,
    /// `key=value` labels.
    pub labels: Vec<String>,
    /// Declared in `HFS_ENDPOINTS_FILE`.
    pub env_managed: bool,
    /// The default endpoint.
    pub is_default: bool,
    /// Whether the card's Enable / Disable action applies.
    pub can_toggle: bool,
    /// Current revision (for the toggle form).
    pub revision: u64,
    /// Provisioning progress while the endpoint is being duplicated into.
    pub provisioning: Option<super::provisioning::ProvView>,
}

impl EndpointCard {
    /// Builds a card.
    pub fn new(
        endpoint: &Endpoint,
        server_base: &str,
        env: &EnvDefaults,
        counts: Option<(u64, usize)>,
        stats: Option<EndpointStats>,
        jobs: &[SyncJobView],
        now: DateTime<Utc>,
    ) -> Self {
        let spec = &endpoint.spec;
        let mut labels: Vec<String> = spec
            .labels
            .iter()
            .map(|(k, v)| {
                if v.is_empty() {
                    k.clone()
                } else {
                    format!("{k}={v}")
                }
            })
            .collect();
        labels.sort();
        let sparkline = stats
            .as_ref()
            .map(|s| sparkline_points(&s.sparkline, 120.0, 28.0))
            .unwrap_or_default();
        let last_write = stats
            .as_ref()
            .and_then(|s| s.last_write)
            .map(|t| ago(t, now));
        Self {
            name: endpoint.name().to_string(),
            display_name: spec.display_name.clone(),
            description: spec.description.clone().unwrap_or_default(),
            base_url: endpoint.public_base(server_base),
            fhir_version: release_label(spec.fhir_version),
            status: status_badge(spec.status),
            status_slug: spec.status.as_str(),
            auth: auth_badge(spec.auth.as_ref(), env),
            validation: validation_badge(spec.validation.as_ref(), env),
            resources: counts.map(|c| c.0),
            types: counts.map(|c| c.1),
            stats,
            sparkline,
            last_write,
            sync: sync_badge(endpoint.name(), jobs),
            labels,
            env_managed: spec.managed_by == ManagedBy::Env,
            is_default: spec.is_default(),
            can_toggle: !spec.is_default()
                && spec.managed_by == ManagedBy::Ui
                && matches!(
                    spec.status,
                    EndpointStatus::Enabled | EndpointStatus::Disabled
                ),
            revision: endpoint.revision,
            provisioning: None,
        }
    }

    /// Whether the card matches a search term and status filter.
    pub fn matches(&self, q: &str, status: &str) -> bool {
        let q = q.trim().to_lowercase();
        let text_ok = q.is_empty()
            || self.name.to_lowercase().contains(&q)
            || self.display_name.to_lowercase().contains(&q)
            || self.description.to_lowercase().contains(&q)
            || self.labels.iter().any(|l| l.to_lowercase().contains(&q));
        let status_ok = status.is_empty() || status == "all" || status == self.status_slug;
        text_ok && status_ok
    }
}

/// Whether `peer` is the endpoint `name`.
pub fn peer_is(peer: &SyncPeer, name: &str) -> bool {
    matches!(peer, SyncPeer::Endpoint { name: n } if n == name)
}

/// Human label of a sync peer.
pub fn peer_label(peer: &SyncPeer) -> String {
    match peer {
        SyncPeer::Endpoint { name } => name.clone(),
        SyncPeer::External(s) => s.base_url.clone(),
    }
}

/// Badge of a run state.
pub fn run_badge(state: SyncRunState) -> Badge {
    let (tone, icon, key) = match state {
        SyncRunState::Queued => ("muted", "history", "mgr-run-queued"),
        SyncRunState::Running => ("info", "sync", "mgr-run-running"),
        SyncRunState::Succeeded => ("ok", "check-circle", "mgr-run-succeeded"),
        SyncRunState::Failed => ("danger", "alert", "mgr-run-failed"),
        SyncRunState::Cancelled => ("muted", "stop-circle", "mgr-run-cancelled"),
    };
    Badge {
        tone,
        icon,
        key,
        inherited: false,
    }
}

/// Fluent key of a trigger.
pub fn trigger_key(t: &SyncTrigger) -> &'static str {
    match t {
        SyncTrigger::Manual => "mgr-trigger-manual",
        SyncTrigger::Interval { .. } => "mgr-trigger-interval",
        SyncTrigger::Continuous { .. } => "mgr-trigger-continuous",
        SyncTrigger::Subscription { .. } => "mgr-trigger-subscription",
    }
}

/// Jobs whose state can still be acted on: every endpoint peer is a live
/// endpoint. A job left over from a deleted endpoint (deletes remove them
/// now; older ones may remain) can never run again and says nothing about
/// the endpoints still here.
pub fn actionable_jobs(jobs: Vec<SyncJobView>, live: &[Endpoint]) -> Vec<SyncJobView> {
    let alive = |p: &SyncPeer| match p {
        SyncPeer::Endpoint { name } => live.iter().any(|e| e.name() == name),
        SyncPeer::External(_) => true,
    };
    jobs.into_iter()
        .filter(|j| alive(&j.job.spec.source) && alive(&j.job.spec.target))
        .collect()
}

/// Whether job `j` belongs to endpoint `name`'s status: it is its source or
/// target — except a duplication job on its source, whose progress and
/// failure belong to the copy being provisioned (its own card), never to
/// the endpoint that was copied.
fn concerns(j: &SyncJobView, name: &str) -> bool {
    peer_is(&j.job.spec.target, name)
        || (peer_is(&j.job.spec.source, name) && !helios_sync::provision::is_duplication(&j.job))
}

/// Aggregated sync state of the jobs touching `name`: failed beats running
/// beats succeeded; `None` without jobs. Only the latest run of each job
/// counts, so a failure superseded by a later successful run is gone; pass
/// [`actionable_jobs`] so jobs of deleted endpoints do not count either.
pub fn sync_badge(name: &str, jobs: &[SyncJobView]) -> Option<Badge> {
    let states: Vec<SyncRunState> = jobs
        .iter()
        .filter(|j| concerns(j, name))
        .filter_map(|j| j.last_run.as_ref().map(|r| r.state))
        .collect();
    let touching = jobs.iter().any(|j| concerns(j, name));
    if !touching {
        return None;
    }
    let pick = if states.contains(&SyncRunState::Failed) {
        SyncRunState::Failed
    } else if states.contains(&SyncRunState::Running) {
        SyncRunState::Running
    } else if states.contains(&SyncRunState::Queued) {
        SyncRunState::Queued
    } else {
        SyncRunState::Succeeded
    };
    Some(run_badge(pick))
}

/// One row of an endpoint's sync page.
#[derive(Debug, Clone, PartialEq)]
pub struct SyncRow {
    /// Job id.
    pub id: String,
    /// Job name.
    pub name: String,
    /// Source label.
    pub source: String,
    /// Target label.
    pub target: String,
    /// Whether this endpoint is the source.
    pub outgoing: bool,
    /// Trigger key.
    pub trigger_key: &'static str,
    /// Enabled.
    pub enabled: bool,
    /// Last run badge.
    pub last_run: Option<Badge>,
    /// Progress percent of a running run, when estimable.
    pub percent: Option<u8>,
    /// Items written so far by the last run.
    pub written: u64,
    /// The last run is queued or running (only then a progress bar, G2-29).
    pub active: bool,
    /// When the last run finished (`2026-12-04 16:35 UTC`), else empty.
    pub finished: String,
    /// Short id (muted secondary line, never inside the name, G1-16).
    pub short_id: String,
}

/// Rows for the jobs touching `name`.
pub fn sync_rows(name: &str, jobs: &[SyncJobView]) -> Vec<SyncRow> {
    jobs.iter()
        .filter(|j| concerns(j, name))
        .map(|j| {
            let p = j.last_run.as_ref().map(|r| &r.progress);
            let written = p.map(|p| p.created + p.updated + p.deleted).unwrap_or(0);
            let run = j.last_run.as_ref();
            let active = run
                .is_some_and(|r| matches!(r.state, SyncRunState::Queued | SyncRunState::Running));
            let finished = run
                .filter(|_| !active)
                .and_then(|r| r.finished_at)
                .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
                .unwrap_or_default();
            let percent = p.filter(|_| active).and_then(|p| {
                p.estimated_total
                    .filter(|t| *t > 0)
                    .map(|t| ((p.read.min(t) * 100) / t) as u8)
            });
            SyncRow {
                id: j.job.id.clone(),
                name: j.job.spec.name.clone(),
                source: peer_label(&j.job.spec.source),
                target: peer_label(&j.job.spec.target),
                outgoing: peer_is(&j.job.spec.source, name),
                trigger_key: trigger_key(&j.job.spec.trigger),
                enabled: j.job.spec.enabled,
                last_run: j.last_run.as_ref().map(|r| run_badge(r.state)),
                percent,
                written,
                active,
                finished,
                short_id: j.job.id.chars().take(8).collect(),
            }
        })
        .collect()
}

/// One changed field of a configuration diff preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    /// JSON path (`auth.mode`).
    pub path: String,
    /// Old value (JSON text, `—` when absent).
    pub before: String,
    /// New value.
    pub after: String,
}

/// Field-level differences between two redacted spec JSON documents.
pub fn diff_rows(before: &serde_json::Value, after: &serde_json::Value) -> Vec<DiffRow> {
    fn walk(
        path: &str,
        a: Option<&serde_json::Value>,
        b: Option<&serde_json::Value>,
        out: &mut Vec<DiffRow>,
    ) {
        use serde_json::Value;
        match (a, b) {
            // An object that appears or disappears is flattened to its leaf
            // paths too, never shown as one JSON blob (G2-23).
            (Some(Value::Object(x)), None | Some(Value::Null)) => walk(
                path,
                Some(&Value::Object(x.clone())),
                Some(&Value::Object(Default::default())),
                out,
            ),
            (None | Some(Value::Null), Some(Value::Object(y))) => walk(
                path,
                Some(&Value::Object(Default::default())),
                Some(&Value::Object(y.clone())),
                out,
            ),
            (Some(Value::Object(x)), Some(Value::Object(y))) => {
                let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
                keys.sort();
                keys.dedup();
                for k in keys {
                    let p = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    walk(&p, x.get(k), y.get(k), out);
                }
            }
            (x, y) if x == y => {}
            (x, y) => {
                let show = |v: Option<&Value>| match v {
                    None | Some(Value::Null) => "—".to_string(),
                    Some(Value::String(s)) => s.clone(),
                    Some(v) => v.to_string(),
                };
                if show(x) != show(y) {
                    out.push(DiffRow {
                        path: path.to_string(),
                        before: show(x),
                        after: show(y),
                    });
                }
            }
        }
    }
    let mut out = Vec::new();
    walk("", Some(before), Some(after), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_endpoints::{EndpointName, EndpointSpec, FhirRelease};

    fn endpoint(spec: EndpointSpec) -> Endpoint {
        Endpoint {
            id: "id".into(),
            revision: 3,
            spec,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            created_by: None,
            updated_by: None,
        }
    }

    #[test]
    fn env_defaults_parse() {
        let env = EnvDefaults::from_lookup(|k| match k {
            "HFS_AUTH_MODE" => Some("write-protect".into()),
            "HFS_VALIDATION_MODE" => Some("log".into()),
            "HFS_TERMINOLOGY_SERVER" => Some(" http://hts:8090 ".into()),
            _ => None,
        });
        assert_eq!(env.auth_mode, AuthMode::WriteProtect);
        assert_eq!(env.validation_mode, ValidationMode::Log);
        assert_eq!(env.terminology_server.as_deref(), Some("http://hts:8090"));
        assert_eq!(EnvDefaults::from_lookup(|_| None).auth_mode, AuthMode::Off);
    }

    #[test]
    fn auto_terminology_validation_follows_the_terminology_service() {
        let mode = |vars: &[(&str, &str)]| {
            let vars: Vec<(String, String)> = vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            EnvDefaults::from_lookup(|k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
                .validation_terminology
        };
        let server = ("HFS_TERMINOLOGY_SERVER", "http://hts:8090");
        // Unset and `auto` alike: remote with a service, else embedded.
        assert_eq!(mode(&[]), TerminologyValidation::Embedded);
        assert_eq!(mode(&[server]), TerminologyValidation::Remote);
        assert_eq!(
            mode(&[("HFS_VALIDATION_TERMINOLOGY", "auto"), server]),
            TerminologyValidation::Remote
        );
        assert_eq!(
            mode(&[("HFS_TERMINOLOGY", "embedded")]),
            TerminologyValidation::Remote
        );
        assert_eq!(
            mode(&[("HFS_TERMINOLOGY", "off"), server]),
            TerminologyValidation::Embedded
        );
        // An explicit setting keeps its meaning.
        assert_eq!(
            mode(&[("HFS_VALIDATION_TERMINOLOGY", "embedded"), server]),
            TerminologyValidation::Embedded
        );
        assert_eq!(
            mode(&[("HFS_VALIDATION_TERMINOLOGY", "remote")]),
            TerminologyValidation::Remote
        );
    }

    #[test]
    fn badges_use_icon_and_text_and_mark_inheritance() {
        let env = EnvDefaults {
            auth_mode: AuthMode::WriteProtect,
            ..Default::default()
        };
        let inherited = auth_badge(None, &env);
        assert_eq!(inherited.key, "mgr-auth-write-protect");
        assert!(inherited.inherited);
        let own = auth_badge(
            Some(&EndpointAuth {
                mode: AuthMode::Full,
                ..Default::default()
            }),
            &env,
        );
        assert_eq!((own.key, own.inherited), ("mgr-auth-full", false));
        for s in [
            EndpointStatus::Enabled,
            EndpointStatus::Disabled,
            EndpointStatus::Provisioning,
            EndpointStatus::Deleted,
        ] {
            let b = status_badge(s);
            assert!(!b.icon.is_empty() && b.key.starts_with("mgr-status-"));
        }
        assert_eq!(validation_badge(None, &env).key, "mgr-validation-off");
    }

    #[test]
    fn cards_and_filters() {
        let mut spec = EndpointSpec::named(EndpointName::parse("twcore").unwrap(), "TW Core");
        spec.labels.insert("env".into(), "test".into());
        spec.fhir_version = FhirRelease::R4;
        let card = EndpointCard::new(
            &endpoint(spec),
            "https://h.example/fhir/",
            &EnvDefaults::default(),
            Some((10, 2)),
            Some(EndpointStats {
                sparkline: vec![1, 5, 3],
                last_write: Some(Utc::now() - chrono::Duration::minutes(3)),
                ..Default::default()
            }),
            &[],
            Utc::now(),
        );
        assert_eq!(card.base_url, "https://h.example/fhir/twcore");
        assert_eq!(card.labels, vec!["env=test"]);
        assert!(card.can_toggle && !card.is_default);
        assert_eq!(card.last_write.as_deref(), Some("3 min"));
        assert_eq!(card.sparkline.split(' ').count(), 3);
        assert!(card.matches("tw", ""));
        assert!(card.matches("env=test", "enabled"));
        assert!(!card.matches("", "disabled"));
        assert!(!card.matches("zzz", ""));
        let default = EndpointCard::new(
            &endpoint(EndpointSpec::default_endpoint("default", FhirRelease::R4)),
            "https://h.example/fhir",
            &EnvDefaults::default(),
            None,
            None,
            &[],
            Utc::now(),
        );
        assert_eq!(default.base_url, "https://h.example/fhir");
        assert!(!default.can_toggle && default.resources.is_none());
    }

    fn job(name: &str, src: &str, dst: &str, dup: bool, last: Option<SyncRunState>) -> SyncJobView {
        use helios_endpoints::sync::{RunReason, SyncJob, SyncJobSpec, SyncRun};
        let mut spec: SyncJobSpec = serde_json::from_value(serde_json::json!({
            "name": name,
            "source": {"kind": "endpoint", "name": src},
            "target": {"kind": "endpoint", "name": dst},
        }))
        .unwrap();
        if dup {
            spec.description = Some(format!(
                "{}{src} -> {dst}",
                helios_sync::provision::DUPLICATION_PREFIX
            ));
        }
        let now = Utc::now();
        SyncJobView {
            job: SyncJob {
                id: format!("id-{name}"),
                revision: 1,
                spec,
                next_run_at: None,
                created_at: now,
                updated_at: now,
                created_by: None,
            },
            last_run: last.map(|state| SyncRun {
                id: format!("run-{name}"),
                job_id: format!("id-{name}"),
                state,
                reason: RunReason::Manual,
                cursor: Default::default(),
                progress: Default::default(),
                error: None,
                cluster_job_id: None,
                created_at: now,
                started_at: None,
                finished_at: None,
            }),
        }
    }

    #[test]
    fn only_actionable_sync_failures_turn_a_card_red() {
        let live: Vec<Endpoint> = ["default", "lab"]
            .iter()
            .map(|n| endpoint(EndpointSpec::named(EndpointName::parse(n).unwrap(), *n)))
            .collect();
        let failed = Some(SyncRunState::Failed);
        // A failed duplicate default -> default1 whose target was deleted.
        let jobs = vec![job("dup", "default", "default1", true, failed)];
        let jobs = actionable_jobs(jobs, &live);
        assert!(jobs.is_empty(), "target gone: not actionable");
        assert_eq!(sync_badge("default", &jobs), None);

        // Target live and provisioning: the failure is the copy's, not the
        // source's.
        let live2: Vec<Endpoint> = ["default", "lab", "copy"]
            .iter()
            .map(|n| endpoint(EndpointSpec::named(EndpointName::parse(n).unwrap(), *n)))
            .collect();
        let jobs = actionable_jobs(vec![job("dup", "default", "copy", true, failed)], &live2);
        assert_eq!(sync_badge("default", &jobs), None);
        assert!(sync_rows("default", &jobs).is_empty());
        assert_eq!(sync_badge("copy", &jobs).unwrap().key, "mgr-run-failed");

        // A regular job between live endpoints: its latest run decides; a
        // later success supersedes an older failure.
        let jobs = actionable_jobs(
            vec![job(
                "sync",
                "default",
                "lab",
                false,
                Some(SyncRunState::Succeeded),
            )],
            &live,
        );
        assert_eq!(
            sync_badge("default", &jobs).unwrap().key,
            "mgr-run-succeeded"
        );
        let jobs = actionable_jobs(vec![job("sync", "default", "lab", false, failed)], &live);
        assert_eq!(sync_badge("default", &jobs).unwrap().key, "mgr-run-failed");
        assert_eq!(sync_badge("lab", &jobs).unwrap().key, "mgr-run-failed");
    }

    #[test]
    fn sparkline_and_ago() {
        assert_eq!(sparkline_points(&[1], 10.0, 10.0), "");
        assert_eq!(sparkline_points(&[0, 10], 10.0, 10.0), "0.0,9.0 10.0,1.0");
        let now = Utc::now();
        assert_eq!(ago(now - chrono::Duration::seconds(5), now), "5 s");
        assert_eq!(ago(now - chrono::Duration::hours(5), now), "5 h");
        assert_eq!(ago(now - chrono::Duration::days(2), now), "2 d");
    }

    #[test]
    fn diff_rows_report_changed_leaves() {
        let a = serde_json::json!({"auth": null, "displayName": "A", "labels": {"x": "1"}});
        let b =
            serde_json::json!({"auth": {"mode": "full"}, "displayName": "B", "labels": {"x": "1"}});
        let rows = diff_rows(&a, &b);
        let paths: Vec<_> = rows.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, vec!["auth.mode", "displayName"]);
        assert_eq!(rows[1].before, "A");
        assert!(diff_rows(&a, &a).is_empty());
    }
}
