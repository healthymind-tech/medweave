//! The topbar activity chip (console redesign §5.2): how many terminology
//! imports, sync runs, endpoint provisionings (duplication copies),
//! validation scans, IG package installs / removals and search index
//! rebuilds are queued or running right now, with a pulsing dot while
//! anything is. `GET /ui/activity` answers the chip as a fragment; the
//! topbar loads it once and refreshes it every 30 s (every 5 s while an
//! endpoint is provisioning, whose percent the chip shows and links to, or
//! while a package job or rebuild runs), and at once on `hm:activity`
//! (IG Packages fires it when it starts or cancels a job).
//!
//! Package jobs and rebuilds are counted on every endpoint the requester can
//! see and link to IG Packages → Jobs of the endpoint running them — the one
//! with the most of them when several do (ties by name). A console user
//! without a server-wide role (system role `user`) sees only the work of the
//! endpoints they are assigned to: no server-wide sync or scan counts, and
//! terminology imports only with a terminology role.

use askama::Template;
use axum::{
    Router,
    http::HeaderMap,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use helios_endpoints::sync::SyncRunState;

use crate::i18n::{I18n, RequestLocale};
use crate::{WebState, render};

/// The route (merged into the console router).
pub(crate) fn routes() -> Router<WebState> {
    Router::new().route("/ui/activity", get(chip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use helios_observability::console_activity::{ActiveJob, ActivityKind};

    fn job(tenant: &str, kind: ActivityKind) -> ActiveJob {
        ActiveJob {
            tenant: tenant.into(),
            kind,
            job_id: "j".into(),
        }
    }

    fn eps() -> Vec<(String, String, String)> {
        vec![
            ("default".into(), "Default".into(), "default".into()),
            ("sandbox".into(), "Sandbox".into(), "sandbox".into()),
        ]
    }

    #[test]
    fn counts_package_jobs_and_rebuilds_and_links_the_busiest_endpoint() {
        let jobs = [
            job("default", ActivityKind::PackageInstall),
            job("sandbox", ActivityKind::Reindex),
            job("sandbox", ActivityKind::PackageRemove),
            job("gone", ActivityKind::Reindex),
        ];
        let w = endpoint_work(&jobs, Some(&eps()), "");
        assert_eq!((w.packages, w.reindexes), (2, 1));
        assert_eq!(
            w.href.as_deref(),
            Some("/ui/e/sandbox/data/packages?view=jobs")
        );
        assert_eq!(w.endpoint, "Sandbox");
    }

    #[test]
    fn ties_go_to_the_first_endpoint_by_name_and_nothing_links_nowhere() {
        let jobs = [
            job("sandbox", ActivityKind::Reindex),
            job("default", ActivityKind::Reindex),
        ];
        let w = endpoint_work(&jobs, Some(&eps()), "");
        assert_eq!(
            w.href.as_deref(),
            Some("/ui/e/default/data/packages?view=jobs")
        );
        assert_eq!(
            endpoint_work(&[], Some(&eps()), ""),
            EndpointWork::default()
        );
    }

    #[test]
    fn without_the_manager_only_the_default_tenant_counts() {
        let jobs = [
            job("default", ActivityKind::Reindex),
            job("other", ActivityKind::Reindex),
        ];
        let w = endpoint_work(&jobs, None, "default");
        assert_eq!(w.reindexes, 1);
        assert_eq!(w.href.as_deref(), Some("/ui/packages?view=jobs"));
    }
}

#[derive(Template)]
#[template(path = "partials/shell/activity-chip.html")]
struct Chip {
    i18n: I18n,
    imports: u32,
    syncs: u32,
    scans: u32,
    /// Endpoints being provisioned (duplication copies still live).
    provisioning: u32,
    /// The first one's name and percent (single-provisioning label).
    prov_endpoint: String,
    prov_percent: u32,
    /// IG package installs and removals queued or running.
    packages: u32,
    /// Search index rebuilds queued or running.
    reindexes: u32,
    /// The endpoint the package / rebuild work links to (display name).
    work_endpoint: String,
    href: String,
}

impl Chip {
    fn running(&self) -> u32 {
        self.imports + self.syncs + self.scans + self.provisioning + self.packages + self.reindexes
    }

    /// Whether the chip refreshes every 5 s rather than every 30 s.
    fn fast(&self) -> bool {
        self.provisioning + self.packages + self.reindexes > 0
    }
}

/// Package jobs and rebuilds per endpoint: `(packages, reindexes, the
/// endpoint to link to, its display name)`.
#[derive(Debug, Default, PartialEq, Eq)]
struct EndpointWork {
    packages: u32,
    reindexes: u32,
    href: Option<String>,
    endpoint: String,
}

/// Counts `jobs` on the endpoints of `endpoints` (`(name, display, tenant)`;
/// `None` without the manager, where only `default_tenant`'s count, linked
/// to `/ui/packages`).
fn endpoint_work(
    jobs: &[helios_observability::console_activity::ActiveJob],
    endpoints: Option<&[(String, String, String)]>,
    default_tenant: &str,
) -> EndpointWork {
    use helios_observability::console_activity::ActivityKind;
    use std::collections::BTreeMap;
    let mut per: BTreeMap<(String, String), (u32, u32)> = BTreeMap::new();
    for job in jobs {
        let key = match endpoints {
            Some(list) => match list.iter().find(|(_, _, tenant)| *tenant == job.tenant) {
                Some((name, display, _)) => (name.clone(), display.clone()),
                None => continue,
            },
            None if job.tenant == default_tenant => (String::new(), String::new()),
            None => continue,
        };
        let slot = per.entry(key).or_default();
        match job.kind {
            ActivityKind::Reindex => slot.1 += 1,
            ActivityKind::PackageInstall | ActivityKind::PackageRemove => slot.0 += 1,
        }
    }
    let mut out = EndpointWork::default();
    let mut best: Option<(&(String, String), u32)> = None;
    for (key, (p, r)) in &per {
        out.packages += p;
        out.reindexes += r;
        if best.is_none_or(|(_, n)| p + r > n) {
            best = Some((key, p + r));
        }
    }
    if let Some(((name, display), _)) = best {
        out.href = Some(if endpoints.is_some() {
            format!("/ui/e/{name}/data/packages?view=jobs")
        } else {
            "/ui/packages?view=jobs".to_string()
        });
        out.endpoint = if display.is_empty() {
            name.clone()
        } else {
            display.clone()
        };
    }
    out
}

/// The package jobs and rebuilds of the console's endpoints (those `sees`
/// admits).
fn work(sees: impl Fn(&str) -> bool) -> EndpointWork {
    let jobs = helios_observability::console_activity::active_jobs();
    if jobs.is_empty() {
        return EndpointWork::default();
    }
    match crate::manager::installed() {
        Some(runtime) => {
            let snapshot = runtime.registry.snapshot();
            let endpoints: Vec<(String, String, String)> = snapshot
                .endpoints()
                .iter()
                .filter(|e| sees(e.name()))
                .map(|e| {
                    (
                        e.name().to_string(),
                        e.spec.display_name.clone(),
                        e.tenant_id().to_string(),
                    )
                })
                .collect();
            endpoint_work(&jobs, Some(&endpoints), "")
        }
        None => endpoint_work(&jobs, None, "default"),
    }
}

async fn chip(locale: RequestLocale, rt: crate::RequestTenant, headers: HeaderMap) -> Response {
    let sees_all = rt.nav.visible.is_none();
    let imports = match crate::terminology_console::upstream() {
        Some(up) if rt.nav.roles.terminology.is_some() => {
            helios_hts_ui::active_jobs(up).await.unwrap_or(0) as u32
        }
        _ => 0,
    };
    let (syncs, provs) = match helios_sync::global() {
        Some(s) => {
            // Duplication copies count as provisioning, not as sync runs.
            let syncs = s.list().await.map_or(0, |jobs| {
                jobs.iter()
                    .filter(|j| {
                        !j.job
                            .pointer("/spec/description")
                            .and_then(|d| d.as_str())
                            .is_some_and(|d| {
                                d.starts_with(helios_sync::provision::DUPLICATION_PREFIX)
                            })
                    })
                    .filter(|j| {
                        j.last_run.as_ref().is_some_and(|r| {
                            matches!(r.state, SyncRunState::Running | SyncRunState::Queued)
                        })
                    })
                    .count() as u32
            });
            let provs: Vec<_> = s
                .provisionings()
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|p| p.state.is_live() && rt.nav.sees(&p.endpoint))
                .collect();
            // Sync jobs are a server-wide page (auditors and up).
            (if sees_all { syncs } else { 0 }, provs)
        }
        None => (0, Vec::new()),
    };
    let scans = if sees_all {
        crate::validation_scan::live_count().await
    } else {
        0
    };
    let work = work(|n| rt.nav.sees(n));
    let href = if let Some(p) = provs.first() {
        format!("/ui/e/{}", p.endpoint)
    } else if let Some(href) = work.href.clone() {
        href
    } else if imports > 0
        || (syncs == 0
            && crate::terminology_console::installed()
            && rt.nav.roles.terminology.is_some())
    {
        "/ui/terminology/jobs".to_string()
    } else if sees_all {
        "/ui/sync".to_string()
    } else {
        "/ui".to_string()
    };
    // The chip is a fragment for the topbar's htmx refresh. A plain browser
    // visit (typed URL, bookmark, a no-JS click) goes where the chip links
    // instead of rendering the bare fragment as a page.
    if !headers.contains_key("hx-request") {
        return Redirect::to(&href).into_response();
    }
    render(Chip {
        i18n: I18n::new(locale),
        imports,
        syncs,
        scans,
        provisioning: provs.len() as u32,
        prov_endpoint: provs
            .first()
            .map(|p| p.endpoint.clone())
            .unwrap_or_default(),
        prov_percent: provs
            .first()
            .map_or(0, |p| (p.percent.floor() as u32).min(99)),
        packages: work.packages,
        reindexes: work.reindexes,
        work_endpoint: work.endpoint,
        href,
    })
}
