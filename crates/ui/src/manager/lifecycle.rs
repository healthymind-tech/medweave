//! The data side of an endpoint's lifecycle in the console: the delete
//! dialog (purge the tenant's data, or keep it for a later re-attach), the
//! leftover data a delete kept, and free-name suggestions for duplicates.
//!
//! * `GET /ui/e/{ep}/delete` — the dialog: what the tenant holds (counts by
//!   type), the two choices, the typed-name confirmation. A full page on a
//!   hard navigation, the dialog body alone on `HX-Request` (the danger
//!   zone opens it in a modal `<dialog>`).
//! * `POST /ui/e/{ep}/delete` — deletes, purging or keeping the data, and
//!   lands on the overview with what happened.
//! * `POST /ui/leftover/{tenant}/purge` — purges data a deleted endpoint
//!   left (the overview's "Leftover data" note).
//!
//! Purge is offered only when no other live endpoint is bound to the tenant;
//! the server checks the same rule again.

use askama::Template;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Extension, Router, routing::get, routing::post};
use axum_htmx::HxRequest;
use helios_endpoints::{ConsolePrincipal, Endpoint};
use serde::Deserialize;

use super::backend::{BackendError, LeftoverData, ManagerBackend, TenantUsage};
use super::forms::FieldErrors;
use super::pages::{EpHeader, actor, ctx, forbidden, load, locked_key, unavailable};
use crate::i18n::{I18n, RequestLocale};
use crate::{RequestTenant, RequestVersion, Status, WebState, render};

/// Types listed by name in the dialog; the rest are summed up.
const TYPES_SHOWN: usize = 8;

pub(crate) fn routes() -> Router<WebState> {
    Router::new()
        .route("/ui/e/{ep}/delete", get(delete_page).post(delete))
        .route("/ui/leftover/{tenant}/purge", post(purge_leftover))
}

fn urlenc(s: &str) -> String {
    form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

// ---------------------------------------------------------------------------
// Delete dialog
// ---------------------------------------------------------------------------

/// What the dialog shows about the tenant and the choices.
pub(crate) struct DeleteView {
    pub tenant: String,
    /// The tenant could be counted.
    pub counted: bool,
    pub total: u64,
    /// Largest types first, at most [`TYPES_SHOWN`].
    pub types: Vec<(String, u64)>,
    /// Types not listed, and the resources in them.
    pub more_types: usize,
    pub more_resources: u64,
    /// Other live endpoints on the tenant (purge refused), comma-separated.
    pub shared_with: String,
    /// This deployment can purge (the admin API's tenant hook is there).
    pub purge_supported: bool,
    /// `"purge"` or `"keep"`.
    pub choice: String,
    /// Sync / duplication jobs naming the endpoint, removed with it.
    pub sync_jobs: Vec<String>,
}

impl DeleteView {
    fn new(e: &Endpoint, usage: Result<TenantUsage, BackendError>, choice: Option<&str>) -> Self {
        // No counts means no tenant storage hook: no purge either.
        let (usage, supported) = match usage {
            Ok(u) => {
                let counted = u.total.is_some();
                (u, counted)
            }
            Err(_) => (
                TenantUsage {
                    tenant: e.tenant_id().to_string(),
                    ..TenantUsage::default()
                },
                false,
            ),
        };
        let shown: Vec<(String, u64)> = usage.by_type.iter().take(TYPES_SHOWN).cloned().collect();
        let rest = &usage.by_type[shown.len()..];
        let purge_ok = supported && usage.purge_allowed();
        // Keep is the default: the irreversible choice is always explicit (G2-19).
        let default = "keep";
        let choice = match choice {
            Some("purge") if purge_ok => "purge",
            Some("keep") => "keep",
            _ => default,
        };
        Self {
            tenant: usage.tenant.clone(),
            counted: usage.total.is_some(),
            total: usage.total.unwrap_or(0),
            types: shown,
            more_types: rest.len(),
            more_resources: rest.iter().map(|(_, n)| *n).sum(),
            shared_with: usage.shared_with.join(", "),
            purge_supported: supported,
            choice: choice.to_string(),
            sync_jobs: usage.sync_jobs.clone(),
        }
    }

    /// Whether the "delete data" choice can be taken.
    pub fn purge_allowed(&self) -> bool {
        self.purge_supported && self.shared_with.is_empty()
    }
}

#[derive(Template)]
#[template(path = "pages/manager/endpoint-delete.html")]
struct DeletePage {
    status: Status,
    i18n: I18n,
    active_page: &'static str,
    head: EpHeader,
    d: DeleteView,
    errors: FieldErrors,
    conflict: Option<u64>,
}

/// The dialog body alone, for the modal.
#[derive(Template)]
#[template(path = "partials/manager/delete-dialog.html")]
struct DeleteFragment {
    status: Status,
    i18n: I18n,
    head: EpHeader,
    d: DeleteView,
    errors: FieldErrors,
    conflict: Option<u64>,
}

macro_rules! dialog_helpers {
    ($t:ty) => {
        impl $t {
            fn err(&self, path: &str) -> String {
                self.errors.get(path).cloned().unwrap_or_default()
            }
            fn bad(&self, path: &str) -> bool {
                self.errors.contains_key(path)
            }
        }
    };
}
dialog_helpers!(DeletePage);
dialog_helpers!(DeleteFragment);

pub(crate) async fn delete_page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    HxRequest(hx): HxRequest,
    Path(ep): Path<String>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !locked_key(&c, &e).is_empty() || e.spec.is_default() || !c.can_admin_server() {
        return forbidden(c);
    }
    let usage = c.runtime.backend.tenant_usage(&ep).await;
    let d = DeleteView::new(&e, usage, None);
    let head = c.head(&e);
    if hx {
        return render(DeleteFragment {
            status: c.status,
            i18n: c.i18n,
            head,
            d,
            errors: FieldErrors::new(),
            conflict: None,
        });
    }
    render(DeletePage {
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-config",
        head,
        d,
        errors: FieldErrors::new(),
        conflict: None,
    })
}

#[derive(Deserialize)]
pub(crate) struct DeleteForm {
    #[serde(default)]
    revision: Option<u64>,
    #[serde(default)]
    confirm: String,
    /// `purge` or `keep`.
    #[serde(default)]
    data: String,
}

pub(crate) async fn delete(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path(ep): Path<String>,
    axum::Form(form): axum::Form<DeleteForm>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    let (c, e) = match load(c, &ep).await {
        Ok(x) => x,
        Err(r) => return r,
    };
    if !locked_key(&c, &e).is_empty() || e.spec.is_default() || !c.can_admin_server() {
        return forbidden(c);
    }
    let backend = c.runtime.backend.clone();
    let usage = backend.tenant_usage(&ep).await;
    let d = DeleteView::new(&e, usage, Some(form.data.as_str()));
    let mut errors = FieldErrors::new();
    if form.confirm.trim() != ep {
        errors.insert("confirm".into(), c.i18n.t("mgr-danger-confirm-mismatch"));
    }
    let purge = match form.data.as_str() {
        "purge" if d.purge_allowed() => true,
        "purge" => {
            let key = if d.purge_supported {
                "mgr-delete-purge-shared"
            } else {
                "mgr-delete-purge-unsupported"
            };
            errors.insert(
                "data".into(),
                c.i18n.t_arg(key, "endpoints", d.shared_with.clone()),
            );
            false
        }
        "keep" => false,
        _ => {
            errors.insert("data".into(), c.i18n.t("mgr-delete-choose"));
            false
        }
    };
    let mut conflict = None;
    if errors.is_empty() {
        let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
        match backend
            .delete(&ep, form.revision.unwrap_or(e.revision), purge, &actor)
            .await
        {
            Ok(o) => {
                let mut to = format!("/ui?deleted={}&tenant={}", urlenc(&ep), urlenc(&o.tenant));
                if let Some(n) = o.removed {
                    to.push_str(&format!("&purged={n}"));
                }
                return Redirect::to(&to).into_response();
            }
            Err(BackendError::Conflict { current }) => conflict = Some(current),
            Err(BackendError::Forbidden(m)) => {
                errors.insert("data".into(), m);
            }
            Err(err) => {
                errors.insert(
                    "data".into(),
                    c.i18n
                        .t_arg("mgr-delete-failed", "detail", format!("{err:?}")),
                );
            }
        }
    }
    let head = c.head(&e);
    let mut r = render(DeletePage {
        status: c.status,
        i18n: c.i18n,
        active_page: "ep-config",
        head,
        d,
        errors,
        conflict,
    });
    *r.status_mut() = if conflict.is_some() {
        StatusCode::CONFLICT
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    r
}

// ---------------------------------------------------------------------------
// Leftover data
// ---------------------------------------------------------------------------

/// A row of the overview's "Leftover data" note.
pub(crate) struct LeftoverRow {
    pub tenant: String,
    pub endpoint: String,
    pub total: u64,
    /// "StructureDefinition 3,021 · ValueSet 1,204 · …".
    pub types: String,
}

/// The overview's leftover rows.
pub(crate) async fn leftover_rows(backend: &dyn ManagerBackend, i18n: &I18n) -> Vec<LeftoverRow> {
    backend
        .leftover_data()
        .await
        .into_iter()
        .map(|l: LeftoverData| {
            let mut types: Vec<String> = l
                .by_type
                .iter()
                .take(3)
                .map(|(t, n)| format!("{t} {}", i18n.num(*n)))
                .collect();
            if l.by_type.len() > 3 {
                types.push("…".into());
            }
            LeftoverRow {
                endpoint: l.endpoints.first().cloned().unwrap_or_default(),
                tenant: l.tenant,
                total: l.total,
                types: types.join(" · "),
            }
        })
        .collect()
}

#[derive(Deserialize)]
pub(crate) struct PurgeForm {
    #[serde(default)]
    confirm: String,
}

pub(crate) async fn purge_leftover(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    principal: Option<Extension<ConsolePrincipal>>,
    Path(tenant): Path<String>,
    axum::Form(form): axum::Form<PurgeForm>,
) -> Response {
    let c = ctx(&state, locale, rv, &rt);
    if !c.can_admin_server() {
        return forbidden(c);
    }
    if form.confirm.trim() != tenant {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let actor = actor(&rt, principal.as_ref().map(|p| &p.0));
    match c.runtime.backend.purge_leftover(&tenant, &actor).await {
        Ok(n) => Redirect::to(&format!(
            "/ui?leftover_purged={}&count={n}",
            urlenc(&tenant)
        ))
        .into_response(),
        Err(err @ BackendError::Unavailable(_)) => unavailable(c, &err),
        Err(_) => Redirect::to(&format!("/ui?leftover_failed={}", urlenc(&tenant))).into_response(),
    }
}

// ---------------------------------------------------------------------------
// Free names
// ---------------------------------------------------------------------------

/// The first of `base`, `base-2`, `base-3`, … that is a valid name no live
/// endpoint uses as name, path or tenant and whose tenant holds no data.
/// Falls back to `base` after 20 tries.
pub(crate) async fn free_name(
    backend: &dyn ManagerBackend,
    live: &[Endpoint],
    base: &str,
    skip_base: bool,
) -> String {
    let taken = |n: &str| {
        live.iter()
            .any(|e| e.name() == n || e.spec.path.as_str() == n || e.tenant_id() == n)
    };
    for i in 1..=20 {
        if i == 1 && skip_base {
            continue;
        }
        let cand = if i == 1 {
            base.to_string()
        } else {
            format!("{base}-{i}")
        };
        if helios_endpoints::name::check_segment(&cand).is_err() || taken(&cand) {
            continue;
        }
        if backend.tenant_free(&cand).await {
            return cand;
        }
    }
    base.to_string()
}
