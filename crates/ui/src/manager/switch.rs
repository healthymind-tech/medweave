//! The endpoint switcher keeps the page (console redesign, follow-up f):
//! `GET /ui/e/{ep}/switch?from=<path?query>` answers with the same sub-page
//! on endpoint `{ep}`.
//!
//! - A page outside any endpoint (Overview, Terminology, Settings) stays
//!   where it is; only the remembered sidebar endpoint changes.
//! - An endpoint page maps to the same route under `{ep}`, and so does an
//!   old unscoped data address (`/ui/resources?type=…`, what the Resources
//!   rail pushes into the location bar): it stands for the data page of the
//!   endpoint the operator is on, never for a page outside any endpoint —
//!   kept as is, it would redirect straight back to the old endpoint.
//! - Query parameters that mean the same on every endpoint (a resource type,
//!   a filter, a tab) are kept; ids that belonged to the old endpoint (a
//!   job, a scan, a version) are dropped and the list page opens instead.
//! - Resources pages (the list, the editor, a resource's history, search)
//!   are checked against `{ep}` (one loopback read at most): a type `{ep}`
//!   does not serve opens the Resources overview; a resource it lacks opens
//!   its type's list; a resource it has stays open; a type with no data opens
//!   its (empty) list. Each fallback says so in a toast.
//! - A page `{ep}` does not have, or one the operator's role cannot open
//!   there, falls back to the nearest parent that exists, with a toast.
//!
//! The switch itself never fails: the sidebar endpoint cookie is set
//! whatever the landing page is.
//!
//! What exists on `{ep}` is the sidebar's own answer: the entries
//! [`super::nav::build`] gives this operator on that endpoint, with every
//! page each one covers.

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Router, routing::get};
use serde::Deserialize;

use crate::i18n::{I18n, RequestLocale};
use crate::{RequestTenant, RequestVersion, WebState};

pub(crate) fn routes() -> Router<WebState> {
    Router::new().route("/ui/e/{ep}/switch", get(switch))
}

/// Query parameters that mean the same thing on every endpoint.
const KEEP: &[&str] = &[
    "type", "q", "sort", "tab", "view", "status", "filter", "kind", "scope", "window", "series",
    "format", "mode", "_count",
];

/// Data pages the sidebar does not list but opens from Resources (the
/// editor, a resource's history, saved queries, search): they exist where
/// Resources does, and their list is Resources.
const RESOURCE_PAGES: &[&str] = &["data/editor", "data/history", "data/queries", "data/search"];

/// How long the switch waits for its existence check before it opens the
/// safe page instead (the type's list).
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Where switching to `target` from `from` lands, before the target's data
/// is consulted ([`settle`] finishes it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Mapped {
    pub href: String,
    /// The page does not exist on `target` (or the role cannot open it):
    /// the nearest parent opened instead.
    pub fell_back: bool,
    /// A Resources page naming a type (and maybe one resource): `href`
    /// holds only if the target serves them.
    pub resource: Option<ResourceCheck>,
}

/// The resource type (and resource) a Resources page shows, to check on
/// the target endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResourceCheck {
    pub resource_type: String,
    pub id: Option<String>,
    /// The type's list on the target: where a missing resource lands.
    pub list_href: String,
    /// Resources without a type: where an unsupported type lands.
    pub overview_href: String,
}

/// What the target endpoint said about a [`ResourceCheck`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The target's FHIR release has no such resource type.
    Unsupported,
    /// The type is there, the resource (`id`) is not.
    Missing,
    /// The type is there and has no resources at all.
    Empty,
    /// The resource (or, without an id, some resource of the type) is there.
    Present,
    /// The check could not be made (no answer, no permission).
    Unknown,
}

/// The toast explaining a fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Notice {
    /// The page is not on the target: its nearest parent opened.
    Page,
    Unsupported {
        resource_type: String,
    },
    Missing {
        resource_type: String,
        id: String,
    },
    Empty {
        resource_type: String,
    },
}

impl Notice {
    fn message(&self, i18n: &I18n, endpoint: &str) -> String {
        match self {
            Notice::Page => i18n.t("switch-notice-page"),
            Notice::Unsupported { resource_type } => i18n.t_arg2(
                "switch-notice-unsupported",
                "type",
                resource_type.clone(),
                "endpoint",
                endpoint.to_string(),
            ),
            Notice::Missing { resource_type, id } => i18n.t_arg3(
                "switch-notice-missing",
                "type",
                resource_type.clone(),
                "id",
                id.clone(),
                "endpoint",
                endpoint.to_string(),
            ),
            Notice::Empty { resource_type } => i18n.t_arg2(
                "switch-notice-empty",
                "type",
                resource_type.clone(),
                "endpoint",
                endpoint.to_string(),
            ),
        }
    }
}

/// One page the sidebar can open on the target endpoint: a path prefix it
/// covers and the entry's own page (the list a deeper page belongs to).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reachable {
    pub prefix: String,
    pub href: String,
}

/// The pages `nav` reaches, every covered prefix with its entry's page.
pub(crate) fn reachable(nav: &[super::nav::NavGroup]) -> Vec<Reachable> {
    fn walk(link: &helios_ui_chrome::nav::NavLink, out: &mut Vec<Reachable>) {
        let href = link.href.split(['?', '#']).next().unwrap_or("").to_string();
        if link.children.is_empty() {
            for prefix in link.match_prefix.split(' ').filter(|p| !p.is_empty()) {
                out.push(Reachable {
                    prefix: prefix.trim_end_matches('/').to_string(),
                    href: href.clone(),
                });
            }
            if !href.is_empty() {
                out.push(Reachable {
                    prefix: href.clone(),
                    href: href.clone(),
                });
            }
        }
        for child in &link.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    for group in nav {
        for link in &group.links {
            walk(link, &mut out);
        }
    }
    out
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|r| r.starts_with('/'))
}

fn encode(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs.iter().copied())
        .finish()
}

fn with_pairs(path: &str, pairs: &[(&str, &str)]) -> String {
    if pairs.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", encode(pairs))
    }
}

/// `(type, id)` a FHIR request path names (`/Patient/1/$everything`,
/// `Observation?code=x`, `GET https://h/fhir/Patient/1/_history`): the
/// type when the first segment is one, the id when the second segment is
/// not an operation or `_history`.
fn fhir_path_parts(raw: &str) -> (Option<String>, Option<String>) {
    let mut value = raw.trim();
    for verb in ["GET ", "get "] {
        if let Some(rest) = value.strip_prefix(verb) {
            value = rest.trim();
        }
    }
    if let Some(after) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    {
        value = after.find('/').map_or("", |i| &after[i..]);
    }
    let path = value.split(['?', '#']).next().unwrap_or("");
    let mut segments = path.split('/').filter(|s| !s.is_empty());
    // A request URL through a base path (`/fhir/sandbox/Patient/1`): the
    // type is the first segment that looks like one.
    let mut resource_type = None;
    for segment in segments.by_ref() {
        if segment.starts_with(|c: char| c.is_ascii_uppercase())
            && segment.chars().all(|c| c.is_ascii_alphanumeric())
        {
            resource_type = Some(segment.to_string());
            break;
        }
    }
    let Some(resource_type) = resource_type else {
        return (None, None);
    };
    let id = segments
        .next()
        .filter(|s| !s.starts_with(['_', '$']))
        .map(str::to_string);
    (Some(resource_type), id)
}

/// Map `from` onto endpoint `target`. `pages` are the pages reachable on
/// `target` ([`reachable`]).
pub(crate) fn map_route(from: &str, target: &str, pages: &[Reachable]) -> Mapped {
    let home = format!("/ui/e/{target}");
    let plain = |href: String, fell_back: bool| Mapped {
        href,
        fell_back,
        resource: None,
    };
    let (path, query) = from.split_once('?').unwrap_or((from, ""));
    let path = path.split('#').next().unwrap_or(path).trim_end_matches('/');
    let query = query.split('#').next().unwrap_or(query);
    if !(path == "/ui" || path.starts_with("/ui/")) {
        return plain(home, false);
    }
    let sub = if let Some(rest) = path.strip_prefix("/ui/e/") {
        rest.split_once('/').map_or("", |(_, s)| s).to_string()
    } else if let Some(sub) = super::scope::legacy_data_sub(path, query) {
        // An old data address: the data page of the endpoint it is on.
        sub
    } else {
        // Outside any endpoint: stay (the sidebar follows the remembered
        // endpoint).
        return plain(from.to_string(), false);
    };
    let mapped = if sub.is_empty() {
        home.clone()
    } else {
        format!("{home}/{sub}")
    };
    let pairs: Vec<(String, String)> = form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let kept: Vec<(&str, &str)> = pairs
        .iter()
        .filter(|(k, _)| KEEP.contains(&k.as_str()))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let dropped_ids = kept.len() < pairs.len();
    let resource_page = sub == "data/resources"
        || RESOURCE_PAGES
            .iter()
            .any(|p| sub == *p || sub.starts_with(&format!("{p}/")));
    if resource_page {
        let list = format!("{home}/data/resources");
        if !pages.iter().any(|r| r.prefix == list) {
            return plain(home, true);
        }
        return resource_route(&mapped, &list, &pairs, &kept, dropped_ids);
    }
    // The deepest page the target reaches that covers the mapped path (the
    // endpoint home covers only itself).
    let best = pages
        .iter()
        .filter(|r| {
            r.prefix.starts_with(&home)
                && under(&mapped, &r.prefix)
                && (r.prefix != home || mapped == home)
        })
        .max_by_key(|r| r.prefix.len());
    match best {
        // The page itself (a list, a settings section): keep the
        // endpoint-independent query.
        Some(r) if r.prefix == mapped && !dropped_ids => plain(with_pairs(&mapped, &kept), false),
        // Deeper than any page the sidebar knows (`…/jobs/{id}`), or a page
        // opened on one of the old endpoint's ids: its list.
        Some(r) => plain(with_pairs(&r.href, &kept), false),
        // Not reachable on the target at all: the nearest parent that is.
        None => {
            let mut p = mapped.as_str();
            while let Some((parent, _)) = p.rsplit_once('/') {
                p = parent;
                if p.len() < home.len() {
                    break;
                }
                if p == home || pages.iter().any(|r| r.prefix == p) {
                    return plain(p.to_string(), true);
                }
            }
            plain(home, true)
        }
    }
}

/// A Resources page (`mapped`, reachable on the target) with the old
/// page's query: the type it shows and the resource it names are kept for
/// [`settle`] to check; every other id is dropped.
fn resource_route(
    mapped: &str,
    list: &str,
    pairs: &[(String, String)],
    kept: &[(&str, &str)],
    dropped_ids: bool,
) -> Mapped {
    let value = |key: &str| {
        pairs
            .iter()
            .find(|(k, v)| k == key && !v.trim().is_empty())
            .map(|(_, v)| v.as_str())
    };
    let url = value("url");
    // The builder's query wins over the `type` bookmark (as on the page).
    let (url_type, url_id) = url.map(fhir_path_parts).unwrap_or_default();
    let resource_type = url_type.or_else(|| value("type").map(str::to_string));
    let Some(resource_type) = resource_type else {
        // No type: the endpoint-independent query only.
        let href = if dropped_ids {
            with_pairs(list, kept)
        } else {
            with_pairs(mapped, kept)
        };
        return Mapped {
            href,
            fell_back: false,
            resource: None,
        };
    };
    let id = value("id").map(str::to_string).or(url_id);
    let mut keep: Vec<(&str, &str)> = kept.iter().filter(|(k, _)| *k != "type").copied().collect();
    keep.insert(0, ("type", resource_type.as_str()));
    if let Some(id) = value("id") {
        keep.push(("id", id));
    }
    if let Some(url) = url {
        keep.push(("url", url));
    }
    Mapped {
        href: with_pairs(mapped, &keep),
        fell_back: false,
        resource: Some(ResourceCheck {
            list_href: with_pairs(list, &[("type", resource_type.as_str())]),
            overview_href: list.to_string(),
            resource_type,
            id,
        }),
    }
}

/// The landing page and its notice, given what the target said about the
/// page's resource (`None`: nothing was checked).
pub(crate) fn settle(mapped: Mapped, verdict: Option<Verdict>) -> (String, Option<Notice>) {
    let page_notice = mapped.fell_back.then_some(Notice::Page);
    let (Some(check), Some(verdict)) = (mapped.resource, verdict) else {
        return (mapped.href, page_notice);
    };
    match (verdict, check.id) {
        (Verdict::Unsupported, _) => (
            check.overview_href,
            Some(Notice::Unsupported {
                resource_type: check.resource_type,
            }),
        ),
        (Verdict::Missing, Some(id)) => (
            check.list_href,
            Some(Notice::Missing {
                resource_type: check.resource_type,
                id,
            }),
        ),
        // A resource that could not be checked: its list is safe.
        (Verdict::Unknown, Some(_)) => (check.list_href, None),
        (Verdict::Empty, _) | (Verdict::Missing, None) => (
            mapped.href,
            Some(Notice::Empty {
                resource_type: check.resource_type,
            }),
        ),
        (Verdict::Present, _) | (Verdict::Unknown, None) => (mapped.href, page_notice),
    }
}

/// Whether `id` can be a FHIR logical id (`[A-Za-z0-9\-\.]{1,64}`).
fn is_fhir_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// Asks the target endpoint about `check` (one loopback read at most).
async fn probe(
    state: &WebState,
    scope: &super::EndpointScope,
    version: helios_fhir::FhirVersion,
    check: &ResourceCheck,
) -> Verdict {
    let resource_type = check.resource_type.as_str();
    if !crate::compartments::provider_type_names(version).contains(&resource_type) {
        return Verdict::Unsupported;
    }
    let path = match &check.id {
        Some(id) if !is_fhir_id(id) => return Verdict::Missing,
        Some(id) => format!("/{resource_type}/{id}?_elements=id"),
        None => format!("/{resource_type}?_summary=count"),
    };
    let answer = tokio::time::timeout(
        PROBE_TIMEOUT,
        super::pages::fhir_status(state, scope, &path),
    )
    .await;
    match (answer, &check.id) {
        (Ok(Ok((200, _))), Some(_)) => Verdict::Present,
        (Ok(Ok((404 | 410, _))), Some(_)) => Verdict::Missing,
        (Ok(Ok((200, Some(bundle)))), None) => {
            match bundle.get("total").and_then(serde_json::Value::as_u64) {
                Some(0) => Verdict::Empty,
                Some(_) => Verdict::Present,
                None => Verdict::Unknown,
            }
        }
        _ => Verdict::Unknown,
    }
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct SwitchQuery {
    #[serde(default)]
    from: String,
}

/// Cookie the shell turns into a toast after the navigation (`shell.js`).
pub(crate) const TOAST_COOKIE: &str = "hm_toast";

/// The `Set-Cookie` remembering `ep` as the sidebar's endpoint, for a name
/// that can be one (the path segment is decoded: `x%3B%20Max-Age%3D0` must
/// not add cookie attributes).
fn nav_cookie(ep: &str) -> Option<String> {
    let valid = !ep.is_empty()
        && ep.len() <= 64
        && ep
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    valid.then(|| {
        format!(
            "{}={ep}; Path=/ui; Max-Age=31536000; SameSite=Lax",
            super::NAV_ENDPOINT_COOKIE
        )
    })
}

async fn switch(
    State(state): State<WebState>,
    locale: RequestLocale,
    rt: RequestTenant,
    rv: RequestVersion,
    Path(ep): Path<String>,
    Query(q): Query<SwitchQuery>,
) -> Response {
    let nav = super::nav::build(Some(&ep), rt.nav.roles);
    let pages = reachable(&nav);
    let from = if q.from.starts_with('/') && !q.from.starts_with("//") {
        q.from.as_str()
    } else {
        ""
    };
    let mapped = map_route(from, &ep, &pages);
    let scope = rt.scope.as_deref();
    let verdict = match (&mapped.resource, scope) {
        (Some(check), Some(scope)) => Some(probe(&state, scope, rv.0, check).await),
        (Some(check), None) => Some(
            if crate::compartments::provider_type_names(rv.0)
                .contains(&check.resource_type.as_str())
            {
                Verdict::Unknown
            } else {
                Verdict::Unsupported
            },
        ),
        (None, _) => None,
    };
    let (href, notice) = settle(mapped, verdict);
    let mut response = (StatusCode::SEE_OTHER, [(header::LOCATION, href)]).into_response();
    let headers = response.headers_mut();
    if let Some(cookie) = nav_cookie(&ep)
        && let Ok(v) = HeaderValue::from_str(&cookie)
    {
        headers.append(header::SET_COOKIE, v);
    }
    if let Some(notice) = notice {
        let endpoint = scope.map_or(ep.clone(), |s| s.endpoint.spec.display_name.clone());
        let msg = notice.message(&I18n::new(locale), &endpoint);
        let enc: String = form_urlencoded::byte_serialize(msg.as_bytes()).collect();
        if let Ok(v) = HeaderValue::from_str(&format!(
            "{TOAST_COOKIE}={enc}; Path=/ui; Max-Age=30; SameSite=Lax"
        )) {
            headers.append(header::SET_COOKIE, v);
        }
    }
    response
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_nav_cookie_takes_only_an_endpoint_name() {
        assert!(
            nav_cookie("sandbox")
                .unwrap()
                .starts_with("hm_ep=sandbox; Path=/ui")
        );
        assert!(nav_cookie("x; Max-Age=0").is_none());
        assert!(nav_cookie("").is_none());
    }

    use super::*;
    use helios_endpoints::SystemRole;

    fn pages(ep: &str, role: SystemRole) -> Vec<Reachable> {
        reachable(&super::super::nav::build(
            Some(ep),
            super::super::nav::NavRoles::of_system(role),
        ))
    }

    #[test]
    fn the_same_list_page_keeps_its_endpoint_independent_query() {
        let p = pages("b", SystemRole::SystemAdmin);
        let m = map_route("/ui/e/a/data/resources?type=Patient&q=smith", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/resources?type=Patient&q=smith");
        assert!(!m.fell_back);
        let m = map_route("/ui/e/a/security", "b", &p);
        assert_eq!(m.href, "/ui/e/b/security");
        assert_eq!(map_route("/ui/e/a", "b", &p).href, "/ui/e/b");
    }

    #[test]
    fn a_resource_stays_open_where_it_exists_and_opens_its_list_where_not() {
        let p = pages("b", SystemRole::SystemAdmin);
        let m = map_route("/ui/e/a/data/editor?type=Patient&id=123", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/editor?type=Patient&id=123");
        let check = m.resource.clone().unwrap();
        assert_eq!(check.resource_type, "Patient");
        assert_eq!(check.id.as_deref(), Some("123"));
        assert_eq!(
            settle(m.clone(), Some(Verdict::Present)),
            ("/ui/e/b/data/editor?type=Patient&id=123".to_string(), None)
        );
        assert_eq!(
            settle(m.clone(), Some(Verdict::Missing)),
            (
                "/ui/e/b/data/resources?type=Patient".to_string(),
                Some(Notice::Missing {
                    resource_type: "Patient".into(),
                    id: "123".into()
                })
            )
        );
        // Not checked (no answer, no permission): the list, quietly.
        assert_eq!(
            settle(m, Some(Verdict::Unknown)),
            ("/ui/e/b/data/resources?type=Patient".to_string(), None)
        );
        // Without an id the same sub-page opens.
        let m = map_route("/ui/e/a/data/queries", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/queries");
        assert!(m.resource.is_none());
        // A version belongs to the old endpoint's history: dropped.
        let m = map_route("/ui/e/a/data/history?type=Patient&id=9&vid=2", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/history?type=Patient&id=9");
    }

    #[test]
    fn the_resources_query_is_checked_for_the_resource_it_names() {
        let p = pages("b", SystemRole::SystemAdmin);
        // A search keeps its query; only the type is checked.
        let m = map_route(
            "/ui/e/a/data/resources?type=Observation&url=%2FObservation%3Fstatus%3Dfinal",
            "b",
            &p,
        );
        assert_eq!(
            m.href,
            "/ui/e/b/data/resources?type=Observation&url=%2FObservation%3Fstatus%3Dfinal"
        );
        assert_eq!(m.resource.as_ref().unwrap().id, None);
        // $everything and _history of one resource name that resource.
        for (from, id) in [
            (
                "/ui/e/a/data/resources?type=Patient&url=%2FPatient%2Fp1%2F%24everything",
                Some("p1"),
            ),
            (
                "/ui/e/a/data/resources?type=Observation&url=%2FObservation%2Fo1%2F_history",
                Some("o1"),
            ),
            (
                "/ui/e/a/data/resources?url=GET+http%3A%2F%2Fh%2Ffhir%2Fa%2FObservation%2Fo1",
                Some("o1"),
            ),
            ("/ui/e/a/data/resources?url=%2FObservation%2F_history", None),
        ] {
            let m = map_route(from, "b", &p);
            let check = m.resource.as_ref().unwrap_or_else(|| panic!("{from}"));
            let expected = if from.contains("Patient") {
                "Patient"
            } else {
                "Observation"
            };
            assert_eq!(check.resource_type, expected, "{from}");
            assert_eq!(check.id.as_deref(), id, "{from}");
            // A missing resource: the type's list, without the query.
            if id.is_some() {
                let (href, notice) = settle(m.clone(), Some(Verdict::Missing));
                assert!(
                    href.ends_with(&format!("/data/resources?type={}", check.resource_type)),
                    "{href}"
                );
                assert!(matches!(notice, Some(Notice::Missing { .. })));
            }
            // Present: the page exactly, query included.
            assert_eq!(settle(m.clone(), Some(Verdict::Present)).0, m.href);
        }
    }

    #[test]
    fn a_type_with_no_data_opens_its_empty_list_and_an_unsupported_one_the_overview() {
        let p = pages("b", SystemRole::SystemAdmin);
        let m = map_route("/ui/e/a/data/resources?type=Medication", "b", &p);
        assert_eq!(
            settle(m.clone(), Some(Verdict::Empty)),
            (
                "/ui/e/b/data/resources?type=Medication".to_string(),
                Some(Notice::Empty {
                    resource_type: "Medication".into()
                })
            )
        );
        assert_eq!(
            settle(m, Some(Verdict::Unsupported)),
            (
                "/ui/e/b/data/resources".to_string(),
                Some(Notice::Unsupported {
                    resource_type: "Medication".into()
                })
            )
        );
        // Search and the editor follow the same rules.
        let m = map_route("/ui/e/a/data/search?type=Nope", "b", &p);
        assert_eq!(
            settle(m, Some(Verdict::Unsupported)).0,
            "/ui/e/b/data/resources"
        );
    }

    /// The bug: the Resources rail pushes `/ui/resources?type=…` into the
    /// location bar, and the switcher kept that address as "outside any
    /// endpoint" — which the scope layer then redirected back to the
    /// endpoint the operator came from.
    #[test]
    fn an_old_unscoped_data_address_maps_to_the_target_endpoint() {
        let p = pages("b", SystemRole::SystemAdmin);
        let m = map_route("/ui/resources?type=NamingSystem", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/resources?type=NamingSystem");
        assert_eq!(
            m.resource.as_ref().map(|c| c.resource_type.as_str()),
            Some("NamingSystem")
        );
        let m = map_route("/ui/editor?type=Patient&id=7", "b", &p);
        assert_eq!(m.href, "/ui/e/b/data/editor?type=Patient&id=7");
        assert_eq!(map_route("/ui/batch", "b", &p).href, "/ui/e/b/data/batch");
        assert_eq!(
            map_route("/ui/search-parameters?url=http%3A%2F%2Fx", "b", &p).href,
            "/ui/e/b/data/search-parameters"
        );
        // The dashboard's own address maps as the scoped one does.
        assert_eq!(
            map_route("/ui?window=1h", "b", &p),
            map_route("/ui/e/a/data?window=1h", "b", &p)
        );
    }

    #[test]
    fn ids_of_other_pages_are_dropped_for_their_list() {
        let p = pages("b", SystemRole::SystemAdmin);
        for (from, to) in [
            (
                "/ui/e/a/data/validation-scan?scan=abc&type=Patient",
                "/ui/e/b/data/validation-scan?type=Patient",
            ),
            ("/ui/e/a/sync/jobs/42", "/ui/e/b/sync"),
            (
                "/ui/e/a/data/search-parameters?url=http%3A%2F%2Fx%2Fsp",
                "/ui/e/b/data/search-parameters",
            ),
            ("/ui/e/a/data/bulk-export?job=9", "/ui/e/b/data/bulk-export"),
        ] {
            let m = map_route(from, "b", &p);
            assert_eq!(m.href, to, "{from}");
            assert!(m.resource.is_none(), "{from}");
            assert_eq!(settle(m, None), (to.to_string(), None), "{from}");
        }
    }

    #[test]
    fn a_page_the_target_lacks_falls_back_to_its_nearest_parent() {
        let p = pages("b", SystemRole::SystemAdmin);
        let m = map_route("/ui/e/a/no-such-section/deeper", "b", &p);
        assert_eq!(m.href, "/ui/e/b");
        assert!(m.fell_back);
    }

    #[test]
    fn a_page_the_role_cannot_open_falls_back() {
        // What a viewer reaches on `b`: the sidebar without the admin-only
        // pages (modelled here: everything but Security).
        let viewer: Vec<Reachable> = pages("b", SystemRole::SystemAdmin)
            .into_iter()
            .filter(|r| !r.prefix.ends_with("/security"))
            .collect();
        let m = map_route("/ui/e/a/security", "b", &viewer);
        assert!(m.fell_back, "{m:?}");
        assert_eq!(m.href, "/ui/e/b");
        // Resources' sub-pages follow Resources.
        let no_data: Vec<Reachable> = viewer
            .into_iter()
            .filter(|r| !r.prefix.contains("/data/"))
            .collect();
        let m = map_route("/ui/e/a/data/editor?type=Patient", "b", &no_data);
        assert!(m.fell_back, "{m:?}");
        assert_eq!(settle(m, None).1, Some(Notice::Page));
    }

    #[test]
    fn pages_outside_an_endpoint_stay_put() {
        let p = pages("b", SystemRole::SystemAdmin);
        assert_eq!(
            map_route("/ui/terminology/code-systems?name=x", "b", &p).href,
            "/ui/terminology/code-systems?name=x"
        );
        assert_eq!(map_route("/ui", "b", &p).href, "/ui");
        assert_eq!(map_route("https://evil.example/x", "b", &p).href, "/ui/e/b");
    }
}
