//! Provisioning progress of a duplicated endpoint in the console (design
//! §9.3): the progress bar on the overview's endpoint card and the
//! breakdown on the endpoint's home page, both from
//! [`helios_sync::SyncService::provisioning`].
//!
//! * `GET /ui/e/{ep}/provisioning?view=card|page` — the fragment
//!   (`partials/manager/provision-progress.html`). While provisioning is
//!   live the fragment polls itself every 2 s; the first response that
//!   finds it complete carries no trigger (polling stops) and tells the
//!   page to refresh: `HX-Trigger: hfs-provisioned` (the overview grid
//!   re-fetches itself, so the card turns *Enabled*) or `HX-Refresh` on the
//!   endpoint page. A hard navigation goes to the endpoint page.
//! * `POST /ui/e/{ep}/provisioning/cancel` — cancels the copy (it rolls
//!   back; the endpoint stays `provisioning`).
//! * `POST /ui/e/{ep}/provisioning/retry` — starts the copy again.
//!
//! The view model is plain data (no markup, no Fluent lookups).

use askama::Template;
use axum::{
    Extension, Router,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_htmx::HxRequest;
use chrono::{DateTime, Utc};
use helios_endpoints::ConsoleRole;
use helios_endpoints::provision::{PhaseKey, PhaseState, PhaseUnit, ProvisionPhase};
use helios_sync::provision::{ProvisioningState, ProvisioningStatus};
use serde::Deserialize;

use crate::i18n::{I18n, RequestLocale};
use crate::{RequestTenant, RequestVersion, Status, WebState, current_status, render};

/// Completed provisionings stay on the endpoint page this long.
const RECENT_SECS: i64 = 15 * 60;

/// The routes (registered with the manager pages).
pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/ui/e/{ep}/provisioning", get(fragment))
        .route("/ui/e/{ep}/provisioning/{action}", post(action))
}

/// One per-type row of a phase.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TypeRow {
    pub name: String,
    pub done: u64,
    pub total: Option<u64>,
    /// Bar width, CSS percent (`"42.5"`).
    pub width: String,
}

/// One phase row of the breakdown.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PhaseRow {
    /// Fluent key of the phase name.
    pub name_key: &'static str,
    /// `pending` / `running` / `done` / `skipped` / `failed`.
    pub state: &'static str,
    /// Fluent key of the state.
    pub state_key: &'static str,
    pub done: u64,
    pub total: Option<u64>,
    /// Totals are exact counts (else estimates, shown with "≈").
    pub exact: bool,
    /// Fluent key of the unit (`resources`, `rows`) or empty for steps.
    pub unit_key: &'static str,
    /// Bar width, CSS percent.
    pub width: String,
    /// Per-type rows (data phases), largest first.
    pub types: Vec<TypeRow>,
}

/// The provisioning view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProvView {
    pub endpoint: String,
    /// `card` or `page`.
    pub mode: &'static str,
    /// `queued` / `running` / `enabling` / `complete` / `failed` / `cancelled`.
    pub state: &'static str,
    /// Keeps polling.
    pub live: bool,
    /// Whole percent shown (floor, so 100 only when complete).
    pub percent: u32,
    /// Bar width, CSS percent (`"42.5"`).
    pub width: String,
    /// Fluent key of the headline (the phase, or the state).
    pub headline_key: &'static str,
    /// The type being worked, with its counts.
    pub current_type: String,
    pub type_done: Option<u64>,
    pub type_total: Option<u64>,
    /// Seconds left, when known.
    pub eta_secs: Option<u64>,
    /// `eta_secs` as a value and its Fluent key (`prov-eta-sec` / `-min`).
    pub eta_value: u64,
    pub eta_key: &'static str,
    /// A takeover redoes the copy (attempt > 1).
    pub resuming: bool,
    pub attempt: u32,
    pub method: String,
    pub error: String,
    pub started: String,
    pub can_cancel: bool,
    pub can_retry: bool,
    /// The copy failed because the tenant already held data: "purge
    /// leftover and retry" is the way out.
    pub target_holds_data: bool,
    /// Console administrator (actions shown).
    pub can_admin: bool,
    pub phases: Vec<PhaseRow>,
}

fn width(done: u64, total: Option<u64>, complete: bool) -> String {
    if complete {
        return "100".into();
    }
    match total {
        Some(t) if t > 0 => format!("{:.1}", (done.min(t) as f64) * 100.0 / t as f64),
        _ => "0".into(),
    }
}

/// Fluent key of a phase's running headline.
pub(crate) fn phase_key(k: PhaseKey) -> &'static str {
    match k {
        PhaseKey::Preparing => "prov-phase-preparing",
        PhaseKey::Settings => "prov-phase-settings",
        PhaseKey::Resources => "prov-phase-resources",
        PhaseKey::History => "prov-phase-history",
        PhaseKey::SearchIndex => "prov-phase-search-index",
        PhaseKey::FullText => "prov-phase-full-text",
        PhaseKey::Packages => "prov-phase-packages",
        PhaseKey::Finalizing => "prov-phase-finalizing",
        PhaseKey::Validation => "prov-phase-validation",
        PhaseKey::CatchUp => "prov-phase-catch-up",
        PhaseKey::Enabling => "prov-phase-enabling",
    }
}

fn state_of(s: PhaseState) -> (&'static str, &'static str) {
    match s {
        PhaseState::Pending => ("pending", "prov-state-pending"),
        PhaseState::Running => ("running", "prov-state-running"),
        PhaseState::Done => ("done", "prov-state-done"),
        PhaseState::Skipped => ("skipped", "prov-state-skipped"),
        PhaseState::Failed => ("failed", "prov-state-failed"),
    }
}

fn phase_row(p: &ProvisionPhase) -> PhaseRow {
    let (state, state_key) = state_of(p.state);
    let complete = p.state.is_complete();
    let mut types: Vec<TypeRow> = p
        .types
        .iter()
        .filter(|t| t.total.unwrap_or(t.done) > 0)
        .map(|t| TypeRow {
            name: t.resource_type.clone(),
            done: if complete {
                t.total.unwrap_or(t.done).max(t.done)
            } else {
                t.done
            },
            total: t.total,
            width: width(t.done, t.total, complete),
        })
        .collect();
    types.sort_by(|a, b| {
        b.total
            .unwrap_or(b.done)
            .cmp(&a.total.unwrap_or(a.done))
            .then_with(|| a.name.cmp(&b.name))
    });
    PhaseRow {
        name_key: phase_key(p.key),
        state,
        state_key,
        done: p.done,
        // "0 / 0 rows" says nothing: an empty phase shows no count.
        total: p.total.filter(|t| *t > 0),
        exact: p.exact,
        unit_key: match p.unit {
            PhaseUnit::Resources => "prov-unit-resources",
            PhaseUnit::Rows => "prov-unit-rows",
            PhaseUnit::Steps => "",
        },
        width: width(p.done, p.total, complete),
        types,
    }
}

impl ProvView {
    /// The view of `s` (`mode`: `card` or `page`).
    pub(crate) fn new(s: &ProvisioningStatus, mode: &'static str, can_admin: bool) -> Self {
        let complete = s.state == ProvisioningState::Complete;
        let percent = if complete {
            100
        } else {
            (s.percent.floor() as u32).min(99)
        };
        let headline_key = match s.state {
            ProvisioningState::Queued => "prov-queued",
            ProvisioningState::Complete => "prov-complete",
            ProvisioningState::Failed => "prov-failed",
            ProvisioningState::Cancelled => "prov-cancelled",
            ProvisioningState::Enabling => "prov-phase-enabling",
            ProvisioningState::Running => s.current_phase.map_or("prov-running", phase_key),
        };
        let current = s
            .current_phase
            .and_then(|k| s.phases.iter().find(|p| p.key == k));
        let cur_type = current.and_then(|p| p.current());
        let (eta_value, eta_key) = match s.eta_seconds {
            Some(n) if n >= 120 => (n.div_ceil(60), "prov-eta-min"),
            Some(n) => (n, "prov-eta-sec"),
            None => (0, ""),
        };
        Self {
            endpoint: s.endpoint.clone(),
            mode,
            state: s.state.as_str(),
            live: s.state.is_live(),
            percent,
            width: if complete {
                "100".into()
            } else {
                format!("{:.1}", s.percent.clamp(0.0, 100.0))
            },
            headline_key,
            current_type: s.current_type.clone().unwrap_or_default(),
            type_done: cur_type.map(|t| t.done),
            type_total: cur_type.and_then(|t| t.total),
            eta_secs: s.eta_seconds,
            eta_value,
            eta_key,
            resuming: s.resuming,
            attempt: s.attempt,
            method: s.method.clone().unwrap_or_default(),
            error: s.error.clone().unwrap_or_default(),
            started: s.started_at.format("%Y-%m-%d %H:%M UTC").to_string(),
            can_cancel: s.actions.cancel.is_some(),
            can_retry: s.actions.retry.is_some(),
            target_holds_data: matches!(
                s.state,
                ProvisioningState::Failed | ProvisioningState::Cancelled
            ) && s
                .error
                .as_deref()
                .is_some_and(helios_sync::copier::target_holds_data),
            can_admin,
            phases: s
                .phases
                .iter()
                .filter(|p| p.state != PhaseState::Skipped)
                .map(phase_row)
                .collect(),
        }
    }

    /// Shown on the endpoint page: live, stuck, or completed recently.
    pub(crate) fn worth_showing(s: &ProvisioningStatus, now: DateTime<Utc>) -> bool {
        s.state != ProvisioningState::Complete
            || s.finished_at
                .is_some_and(|f| (now - f).num_seconds() < RECENT_SECS)
    }
}

/// The provisioning view of `endpoint`, when it has one.
pub(crate) async fn view_of(
    endpoint: &str,
    mode: &'static str,
    can_admin: bool,
) -> Option<(ProvisioningStatus, ProvView)> {
    let svc = helios_sync::global()?;
    let s = svc.provisioning(endpoint).await.ok().flatten()?;
    let v = ProvView::new(&s, mode, can_admin);
    Some((s, v))
}

/// The fragment.
#[derive(Template)]
#[template(path = "partials/manager/provision-fragment.html")]
pub(crate) struct Fragment {
    pub i18n: I18n,
    pub status: Status,
    pub prov: ProvView,
}

#[derive(Deserialize)]
pub(crate) struct ViewQuery {
    #[serde(default)]
    view: String,
}

fn admin_role(state: &WebState, rt: &RequestTenant) -> bool {
    rt.role >= ConsoleRole::Admin && state.manager.as_ref().is_some_and(|m| m.backend.writable())
}

async fn fragment(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    HxRequest(hx): HxRequest,
    Path(ep): Path<String>,
    Query(q): Query<ViewQuery>,
) -> Response {
    if !hx {
        return Redirect::to(&format!("/ui/e/{ep}")).into_response();
    }
    let mode = if q.view == "page" { "page" } else { "card" };
    let Some((_, prov)) = view_of(&ep, mode, admin_role(&state, &rt)).await else {
        // Nothing to show (deleted, never duplicated): stop polling.
        return (StatusCode::NO_CONTENT, ()).into_response();
    };
    let finished = !prov.live;
    let mut r = render(Fragment {
        i18n: I18n::new(locale),
        status: current_status(&state, rv.0, &rt),
        prov,
    });
    if finished {
        // The poll that sees the end refreshes what depends on the status.
        let h = r.headers_mut();
        if mode == "page" {
            h.insert("HX-Refresh", HeaderValue::from_static("true"));
        } else {
            h.insert("HX-Trigger", HeaderValue::from_static("hfs-provisioned"));
        }
    }
    r
}

#[derive(Deserialize)]
pub(crate) struct ActionForm {
    #[serde(default)]
    back: String,
}

async fn action(
    State(state): State<WebState>,
    rt: RequestTenant,
    principal: Option<Extension<helios_endpoints::ConsolePrincipal>>,
    admin: Option<Extension<helios_admin_auth::AdminUser>>,
    Path((ep, action)): Path<(String, String)>,
    axum::Form(form): axum::Form<ActionForm>,
) -> Response {
    if !admin_role(&state, &rt) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(svc) = helios_sync::global() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "sync is not enabled").into_response();
    };
    let Some(s) = svc.provisioning(&ep).await.ok().flatten() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let actor = match (&principal, &admin) {
        (Some(p), _) => p.0.subject.clone(),
        (None, Some(a)) => format!("admin:{}", a.0.0),
        _ => "console".to_string(),
    };
    if action == "purge-retry" {
        // Purging is the admin service's (tenant hook, sharing rule, audit).
        let Some(m) = state.manager.as_ref() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let who = helios_endpoints::Actor {
            subject: actor,
            display: None,
            via: "console-session".into(),
        };
        return match m.backend.purge_and_retry_provisioning(&ep, &who).await {
            Ok(_) => {
                let back = crate::navigation::safe_ui_return(Some(&form.back))
                    .unwrap_or_else(|| format!("/ui/e/{ep}"));
                Redirect::to(&back).into_response()
            }
            Err(e) => (StatusCode::CONFLICT, format!("{e:?}")).into_response(),
        };
    }
    let r = match action.as_str() {
        "cancel" if s.actions.cancel.is_some() => svc.cancel(&s.job_id, &actor).await.map(|_| ()),
        "retry" if s.actions.retry.is_some() => svc.retry(&s.job_id, &actor).await.map(|_| ()),
        "cancel" | "retry" => return StatusCode::CONFLICT.into_response(),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match r {
        Ok(()) => {
            let back = crate::navigation::safe_ui_return(Some(&form.back))
                .unwrap_or_else(|| format!("/ui/e/{ep}"));
            Redirect::to(&back).into_response()
        }
        Err(e) => (StatusCode::CONFLICT, e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_endpoints::provision::TypeCount;
    use helios_endpoints::sync::SyncRunState;
    use helios_sync::provision::ProvisioningActions;

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(1_800_000_000 + s, 0).unwrap()
    }

    pub(crate) fn status(state: ProvisioningState) -> ProvisioningStatus {
        let mut res = ProvisionPhase::new(PhaseKey::Resources);
        res.state = PhaseState::Running;
        res.unit = PhaseUnit::Resources;
        res.total = Some(100_000);
        res.done = 12_340;
        res.weight = 1_000;
        res.current_type = Some("Observation".into());
        res.types = vec![
            TypeCount {
                resource_type: "Patient".into(),
                total: Some(7_554),
                done: 7_554,
            },
            TypeCount {
                resource_type: "Observation".into(),
                total: Some(92_446),
                done: 4_786,
            },
        ];
        let mut hist = ProvisionPhase::new(PhaseKey::History);
        hist.state = PhaseState::Skipped;
        let mut prep = ProvisionPhase::new(PhaseKey::Preparing);
        prep.finish(t(1));
        prep.total = Some(1);
        ProvisioningStatus {
            endpoint: "copy".into(),
            endpoint_status: Some(helios_endpoints::EndpointStatus::Provisioning),
            state,
            job_id: "j1".into(),
            run_id: "r1".into(),
            run_state: SyncRunState::Running,
            method: Some("storage-copy".into()),
            percent: 42.57,
            started_at: t(0),
            updated_at: Some(t(10)),
            finished_at: None,
            eta_seconds: Some(150),
            attempt: 1,
            resuming: false,
            current_phase: Some(PhaseKey::Resources),
            current_type: Some("Observation".into()),
            phases: vec![prep, res, hist],
            error: None,
            actions: ProvisioningActions {
                cancel: Some("/admin/sync/jobs/j1/$cancel".into()),
                retry: None,
            },
        }
    }

    #[test]
    fn running_view() {
        let v = ProvView::new(&status(ProvisioningState::Running), "card", true);
        assert_eq!(v.percent, 42);
        assert_eq!(v.width, "42.6");
        assert_eq!(v.headline_key, "prov-phase-resources");
        assert_eq!(v.current_type, "Observation");
        assert_eq!((v.type_done, v.type_total), (Some(4_786), Some(92_446)));
        assert_eq!((v.eta_value, v.eta_key), (3, "prov-eta-min"));
        assert!(v.live && v.can_cancel && !v.can_retry);
        // Skipped phases are left out; types largest first.
        assert_eq!(v.phases.len(), 2);
        assert_eq!(v.phases[1].types[0].name, "Observation");
        assert_eq!(v.phases[1].unit_key, "prov-unit-resources");
        assert_eq!(v.phases[0].state, "done");
        assert_eq!(v.phases[0].width, "100");
    }

    #[test]
    fn terminal_views() {
        let mut c = status(ProvisioningState::Complete);
        c.percent = 99.4;
        c.finished_at = Some(t(100));
        let v = ProvView::new(&c, "page", true);
        assert_eq!((v.percent, v.width.as_str()), (100, "100"));
        assert_eq!(v.headline_key, "prov-complete");
        assert!(!v.live);
        assert!(ProvView::worth_showing(&c, t(200)));
        assert!(!ProvView::worth_showing(&c, t(100 + RECENT_SECS + 1)));

        let mut f = status(ProvisioningState::Failed);
        f.error = Some("storage copy failed: disk full".into());
        f.actions = ProvisioningActions {
            cancel: None,
            retry: Some("x".into()),
        };
        let v = ProvView::new(&f, "card", true);
        assert_eq!(v.headline_key, "prov-failed");
        assert!(v.can_retry && !v.can_cancel && !v.live);
        assert_eq!(v.error, "storage copy failed: disk full");
        assert!(ProvView::worth_showing(&f, t(1_000_000)));

        let mut q = status(ProvisioningState::Queued);
        q.eta_seconds = Some(45);
        let v = ProvView::new(&q, "card", false);
        assert_eq!(v.headline_key, "prov-queued");
        assert_eq!((v.eta_value, v.eta_key), (45, "prov-eta-sec"));
        // Never 100 % before complete.
        let mut r = status(ProvisioningState::Running);
        r.percent = 99.99;
        assert_eq!(ProvView::new(&r, "card", true).percent, 99);
    }

    fn html(s: &ProvisioningStatus, mode: &'static str, admin: bool, lang: &str) -> String {
        Fragment {
            i18n: I18n::from_tag(lang).unwrap(),
            status: crate::test_status(Some("tok")),
            prov: ProvView::new(s, mode, admin),
        }
        .render()
        .unwrap()
    }

    #[test]
    fn renders_the_running_card() {
        let h = html(&status(ProvisioningState::Running), "card", true, "en");
        assert!(h.contains(r#"id="prov-copy""#), "{h}");
        assert!(h.contains(r#"hx-get="/ui/e/copy/provisioning?view=card""#));
        assert!(h.contains(r#"hx-trigger="every 2s""#));
        assert!(h.contains("<progress"));
        assert!(h.contains(r#"value="42.6""#));
        assert!(h.contains("Copying resources"));
        assert!(h.contains("Observation"));
        assert!(h.contains("4,786 / 92,446"), "{h}");
        assert!(h.contains("About 3 minutes left"));
        // The card offers no cancel (the endpoint page does); no breakdown.
        assert!(!h.contains("/provisioning/cancel"));
        assert!(!h.contains("ds-provision__phases"));
    }

    #[test]
    fn renders_the_page_breakdown_with_cancel() {
        let h = html(&status(ProvisioningState::Running), "page", true, "en");
        assert!(h.contains("ds-provision--page"));
        assert!(h.contains(r#"action="/ui/e/copy/provisioning/cancel""#));
        assert!(h.contains(r#"name="_csrf" value="tok""#));
        assert!(h.contains("ds-provision__phases"));
        assert!(h.contains("Patient"));
        assert!(h.contains("12,340 / 100,000 resources"), "{h}");
        assert!(h.contains("Started "));
        // Viewers see no actions.
        let v = html(&status(ProvisioningState::Running), "page", false, "en");
        assert!(!v.contains("/provisioning/cancel"));
    }

    #[test]
    fn renders_terminal_states_without_polling() {
        let mut c = status(ProvisioningState::Complete);
        c.actions = ProvisioningActions::default();
        let h = html(&c, "card", true, "en");
        assert!(!h.contains("hx-trigger"), "{h}");
        assert!(h.contains("Ready") && h.contains("100%"));
        assert!(!h.contains("left"));

        let mut f = status(ProvisioningState::Failed);
        f.error = Some("storage copy failed: <boom>".into());
        f.actions = ProvisioningActions {
            cancel: None,
            retry: Some("x".into()),
        };
        let h = html(&f, "card", true, "en");
        assert!(!h.contains("hx-trigger"));
        assert!(h.contains("Provisioning failed"));
        assert!(h.contains(r#"role="alert""#));
        assert!(h.contains("boom") && !h.contains("<boom>"), "escaped: {h}");
        assert!(h.contains(r#"action="/ui/e/copy/provisioning/retry""#));
        assert!(
            h.contains(r#"value="/ui""#),
            "card retry returns to the overview"
        );
        assert!(h.contains("/ui/e/copy/config#danger-zone"));

        let mut q = status(ProvisioningState::Queued);
        q.eta_seconds = None;
        let h = html(&q, "card", true, "en");
        assert!(h.contains("Waiting for a worker"));
        assert!(h.contains("ds-provision__bar--waiting"));
        assert!(h.contains("hx-trigger"));
    }

    #[test]
    fn a_copy_refused_on_leftover_data_offers_purge_and_retry() {
        let mut f = status(ProvisioningState::Failed);
        f.error = Some(format!(
            "storage copy failed: {}",
            helios_sync::copier::not_empty_text("copy", Some(5555))
        ));
        f.actions = ProvisioningActions {
            cancel: None,
            retry: Some("x".into()),
        };
        let v = ProvView::new(&f, "page", true);
        assert!(v.target_holds_data);
        let h = html(&f, "page", true, "en");
        assert!(h.contains("data-target-holds-data"), "{h}");
        assert!(h.contains("Tenant copy still holds leftover data"), "{h}");
        assert!(h.contains(r#"action="/ui/e/copy/provisioning/purge-retry""#));
        assert!(!h.contains(r#"action="/ui/e/copy/provisioning/retry""#));
        assert!(!h.contains("storage copy failed"), "no raw text: {h}");
        // Another failure keeps the plain retry.
        let mut g = f.clone();
        g.error = Some("storage copy failed: disk full".into());
        assert!(!ProvView::new(&g, "page", true).target_holds_data);
        // zh-Hant.
        let z = html(&f, "page", true, "zh-Hant");
        assert!(z.contains("清除殘留資料並重試"), "{z}");
    }

    #[test]
    fn renders_every_locale_and_the_resume_note() {
        let mut r = status(ProvisioningState::Running);
        r.resuming = true;
        r.attempt = 2;
        for (lang, phase) in [
            ("en", "Copying resources"),
            ("es", "Copiando recursos"),
            ("de", "Ressourcen werden kopiert"),
            ("zh-Hant", "正在複製資源"),
        ] {
            let h = html(&r, "page", true, lang);
            assert!(h.contains(phase), "{lang}: {h}");
            assert!(h.contains("ds-provision__resume"), "{lang}");
        }
    }
}
