//! Router for the endpoint admin API (`/admin/endpoints`, `/admin/secrets`).
//!
//! Every route sits behind [`authorize`], which asks the state's
//! [`AdminAuthorizer`](crate::handlers::admin_endpoints::authz::AdminAuthorizer)
//! (admin credential / admin token today, console roles once P3 lands) and
//! inserts the acting [`Actor`] for the handlers. Refused and failed writes
//! are audited there too. [`ROUTES`] lists every `(method, path)` the router
//! serves; the `admin_endpoints_openapi` test checks it against
//! `docs/api/admin-endpoints.yaml` and against the router itself.

use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use helios_audit::AuditAction;
use helios_endpoints::Actor;

use std::sync::Arc;

use helios_persistence::core::{ResourceStorage, SearchProvider};

use crate::handlers::admin_endpoints::audit::AdminEvent;
use crate::handlers::admin_endpoints::authz::AdminRequest;
use crate::handlers::admin_endpoints::{
    AdminEndpointsState, endpoints as h, packages as p, validation_scans as vs,
};
use crate::packages::PackageManager;
use crate::state::AppState;

/// Every route of this router: `(method, path template)`.
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/admin/endpoints"),
    ("POST", "/admin/endpoints"),
    ("GET", "/admin/endpoints/{name}"),
    ("PUT", "/admin/endpoints/{name}"),
    ("PATCH", "/admin/endpoints/{name}"),
    ("DELETE", "/admin/endpoints/{name}"),
    ("POST", "/admin/endpoints/{name}/$enable"),
    ("POST", "/admin/endpoints/{name}/$disable"),
    ("GET", "/admin/endpoints/{name}/history"),
    ("POST", "/admin/endpoints/{name}/$duplicate"),
    ("POST", "/admin/endpoints/{name}/$test-auth"),
    ("POST", "/admin/endpoints/{name}/$verify-auth"),
    ("POST", "/admin/endpoints/$verify-auth"),
    ("POST", "/admin/endpoints/$verify-terminology"),
    ("GET", "/admin/endpoints/{name}/stats"),
    ("GET", "/admin/endpoints/{name}/tenant"),
    ("GET", "/admin/endpoints/$leftover-data"),
    ("DELETE", "/admin/endpoints/$leftover-data/{tenant}"),
    ("GET", "/admin/endpoints/{name}/provisioning"),
    (
        "POST",
        "/admin/endpoints/{name}/provisioning/$purge-and-retry",
    ),
    ("GET", "/admin/endpoints/{name}/audit"),
    ("GET", "/admin/endpoints/{name}/packages"),
    ("POST", "/admin/endpoints/{name}/packages"),
    (
        "GET",
        "/admin/endpoints/{name}/packages/{package}/{version}",
    ),
    (
        "DELETE",
        "/admin/endpoints/{name}/packages/{package}/{version}",
    ),
    ("GET", "/admin/endpoints/{name}/validation-scans"),
    ("POST", "/admin/endpoints/{name}/validation-scans"),
    ("GET", "/admin/endpoints/{name}/validation-scans/{id}"),
    (
        "POST",
        "/admin/endpoints/{name}/validation-scans/{id}/$pause",
    ),
    (
        "POST",
        "/admin/endpoints/{name}/validation-scans/{id}/$resume",
    ),
    (
        "POST",
        "/admin/endpoints/{name}/validation-scans/{id}/$cancel",
    ),
    (
        "GET",
        "/admin/endpoints/{name}/validation-scans/{id}/summary",
    ),
    (
        "GET",
        "/admin/endpoints/{name}/validation-scans/{id}/failures",
    ),
    (
        "GET",
        "/admin/endpoints/{name}/validation-scans/{id}/export",
    ),
    ("POST", "/admin/secrets/$rewrap"),
    ("GET", "/admin/audit"),
];

/// The endpoint admin routes of the application (`build_app`): mounted only
/// when the FHIR server manager is on (`HFS_MANAGER=on`, the app state holds
/// the endpoint runtime); an empty router otherwise. Key ring, outbound
/// policy and authorizer come from the environment
/// ([`AdminEndpointsStateBuilder::env_defaults`](crate::handlers::admin_endpoints::AdminEndpointsStateBuilder::env_defaults));
/// the administrator credential reaches the authorizer through the server's
/// admin guard (`AdminUser`) or the admin tier's auth layer (`Principal`).
pub fn app_routes<S>(
    state: &AppState<S>,
    packages: &Arc<PackageManager>,
    package_upload_limit: usize,
) -> Router
where
    S: ResourceStorage
        + SearchProvider
        + helios_persistence::core::ExportDataProvider
        + Send
        + Sync
        + 'static,
{
    let Some(runtime) = state.endpoint_runtime() else {
        return Router::new();
    };
    // Validation scans: the process-global scan service (installed by the
    // server with the manager) gets this app's storage and validator.
    crate::validation_scan::install(
        state.storage_arc(),
        state.validation_shared(),
        state.config().default_fhir_version,
        Some(packages.package_store()),
    );
    let builder =
        AdminEndpointsState::builder(Arc::clone(&runtime.store), Arc::clone(&runtime.registry))
            .env_defaults(None)
            .packages(Arc::clone(packages), package_upload_limit)
            .storage(
                state.storage_arc(),
                Some(Arc::clone(state.write_observer())),
            );
    // With the dedicated audit store the events are table rows, not
    // resources: search them there (the admin trail, endpoint audit pages),
    // the storage search only for events written before the tables existed.
    let builder = match state.audit_events() {
        Some(table) => builder.audit_search(Arc::new(
            crate::handlers::admin_endpoints::hooks::ReaderAuditSearch::new(
                table.reader(),
                Some(Arc::new(
                    crate::handlers::admin_endpoints::hooks::StorageAuditSearch::new(
                        state.storage_arc(),
                    ),
                )),
            ),
        )),
        None => builder,
    };
    let admin = builder
        .audit(
            state.audit_sink().cloned(),
            state.audit_source_observer(),
            state.default_tenant(),
        )
        .server_base(state.base_url())
        .duplicate(Arc::new(crate::handlers::admin_sync::SyncDuplicate))
        .rewrap_participant(Arc::new(crate::handlers::admin_sync::SyncRewrap))
        .build();
    // Publish it for the manager console (one state for both, so console
    // writes reach the same audit sink, statistics and audit search); a
    // second app on the same runtime reuses the first one's service.
    let admin = runtime.admin_api.get_or_init(|| admin).clone();
    routes(admin)
}

/// The endpoint admin routes over `state`.
pub fn routes(state: AdminEndpointsState) -> Router {
    let upload = state.package_upload_limit();
    Router::new()
        .route(
            "/admin/endpoints",
            get(h::list_handler).post(h::create_handler),
        )
        .route(
            "/admin/endpoints/{name}",
            get(h::get_handler)
                .put(h::put_handler)
                .patch(h::patch_handler)
                .delete(h::delete_handler),
        )
        .route("/admin/endpoints/{name}/$enable", post(h::enable_handler))
        .route("/admin/endpoints/{name}/$disable", post(h::disable_handler))
        .route("/admin/endpoints/{name}/history", get(h::history_handler))
        .route(
            "/admin/endpoints/{name}/$duplicate",
            post(h::duplicate_handler),
        )
        .route(
            "/admin/endpoints/{name}/$test-auth",
            post(h::test_auth_handler),
        )
        .route(
            "/admin/endpoints/{name}/$verify-auth",
            post(h::verify_auth_handler),
        )
        .route(
            "/admin/endpoints/$verify-auth",
            post(h::verify_new_auth_handler),
        )
        .route(
            "/admin/endpoints/$verify-terminology",
            post(h::verify_terminology_handler),
        )
        .route("/admin/endpoints/{name}/stats", get(h::stats_handler))
        .route(
            "/admin/endpoints/{name}/tenant",
            get(h::tenant_usage_handler),
        )
        .route("/admin/endpoints/$leftover-data", get(h::leftover_handler))
        .route(
            "/admin/endpoints/$leftover-data/{tenant}",
            axum::routing::delete(h::purge_leftover_handler),
        )
        .route(
            "/admin/endpoints/{name}/provisioning",
            get(h::provisioning_handler),
        )
        .route(
            "/admin/endpoints/{name}/provisioning/$purge-and-retry",
            post(h::purge_and_retry_handler),
        )
        .route("/admin/endpoints/{name}/audit", get(h::audit_handler))
        .route("/admin/audit", get(h::admin_audit_handler))
        .route(
            "/admin/endpoints/{name}/packages",
            get(p::list_handler)
                .merge(post(p::install_handler).layer(DefaultBodyLimit::max(upload))),
        )
        .route(
            "/admin/endpoints/{name}/packages/{package}/{version}",
            get(p::detail_handler).delete(p::uninstall_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans",
            get(vs::list_handler).post(vs::start_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}",
            get(vs::get_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/$pause",
            post(vs::pause_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/$resume",
            post(vs::resume_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/$cancel",
            post(vs::cancel_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/summary",
            get(vs::summary_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/failures",
            get(vs::failures_handler),
        )
        .route(
            "/admin/endpoints/{name}/validation-scans/{id}/export",
            get(vs::export_handler),
        )
        .route("/admin/secrets/$rewrap", post(h::rewrap_handler))
        // `route_layer`: only matched routes are authorized, so an unknown
        // path still falls through to the app's 404.
        .route_layer(axum::middleware::from_fn_with_state(
            state.clone(),
            authorize,
        ))
        .with_state(state)
}

/// Authorizes the request, inserts the [`Actor`], and audits refused or
/// failed writes.
pub async fn authorize(
    State(state): State<AdminEndpointsState>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip());
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let decision = {
        let req = AdminRequest {
            method: &method,
            path: &path,
            headers: request.headers(),
            extensions: request.extensions(),
            peer,
        };
        let write = req.is_write();
        let endpoint = req.endpoint().map(str::to_string);
        (
            state.inner().authorizer.authorize_principal(req).await,
            write,
            endpoint,
        )
    };
    let (result, write, endpoint) = decision;
    let actor = match result {
        Ok((actor, principal)) => {
            if let Some(p) = principal {
                request.extensions_mut().insert(p);
            }
            actor
        }
        Err(e) => {
            if write {
                let anonymous = Actor {
                    subject: "unauthenticated".into(),
                    display: None,
                    via: "none".into(),
                };
                state
                    .inner()
                    .audit
                    .record(
                        &anonymous,
                        AdminEvent {
                            action: action_of(&method),
                            outcome: "4",
                            endpoint: endpoint.as_deref(),
                            description: format!("{method} {path} refused: {e}"),
                            details: vec![("change", "refused".into())],
                        },
                    )
                    .await;
            }
            return e.into_response();
        }
    };
    request.extensions_mut().insert(actor.clone());
    let response = next.run(request).await;
    let status = response.status();
    if write && (status.is_client_error() || status.is_server_error()) {
        state
            .inner()
            .audit
            .record(
                &actor,
                AdminEvent {
                    action: action_of(&method),
                    outcome: if status.is_server_error() { "8" } else { "4" },
                    endpoint: endpoint.as_deref(),
                    description: format!("{method} {path} failed with {}", status.as_u16()),
                    details: vec![("status", status.as_u16().to_string())],
                },
            )
            .await;
    }
    response
}

fn action_of(method: &axum::http::Method) -> AuditAction {
    match *method {
        axum::http::Method::POST => AuditAction::Create,
        axum::http::Method::DELETE => AuditAction::Delete,
        axum::http::Method::GET | axum::http::Method::HEAD => AuditAction::Read,
        _ => AuditAction::Update,
    }
}

#[cfg(test)]
mod access_rule_tests {
    use super::ROUTES;
    use axum::http::Method;
    use helios_admin_auth::console::access::{ApiNeed, admin_api_requirement};
    use helios_endpoints::SystemRole;

    /// What each admin API route needs from a console session. A route added
    /// to [`ROUTES`] without a line here fails the test: decide its role
    /// explicitly (the rule's default for an unknown shape is system-admin).
    fn expected(method: &str, path: &str) -> Option<&'static str> {
        Some(match (method, path) {
            ("GET", "/admin/endpoints") => "system:user (filtered)",
            ("GET", "/admin/audit") => "system:auditor",
            ("POST", "/admin/endpoints")
            | ("POST", "/admin/endpoints/$verify-auth")
            | ("POST", "/admin/endpoints/$verify-terminology")
            | ("GET", "/admin/endpoints/$leftover-data")
            | ("DELETE", "/admin/endpoints/$leftover-data/{tenant}")
            | ("DELETE", "/admin/endpoints/{name}")
            | ("POST", "/admin/endpoints/{name}/$duplicate")
            | ("POST", "/admin/endpoints/{name}/provisioning/$purge-and-retry")
            | ("POST", "/admin/secrets/$rewrap") => "system:system-admin",
            ("GET", p) if p.starts_with("/admin/endpoints/{name}") => "endpoint:viewer",
            ("PUT" | "PATCH" | "POST" | "DELETE", p)
                if p.starts_with("/admin/endpoints/{name}") =>
            {
                "endpoint:admin"
            }
            _ => return None,
        })
    }

    fn label(need: &ApiNeed) -> String {
        match need {
            ApiNeed::System(SystemRole::User) => "system:user (filtered)".into(),
            ApiNeed::System(r) => format!("system:{}", r.as_str()),
            ApiNeed::Endpoint(name, r) => {
                assert_eq!(name, "x", "endpoint taken from the path");
                format!("endpoint:{}", r.as_str())
            }
        }
    }

    #[test]
    fn every_admin_api_route_has_its_intended_access_rule() {
        for (method, path) in ROUTES {
            let want = expected(method, path)
                .unwrap_or_else(|| panic!("{method} {path}: no access rule decided"));
            let concrete = path
                .split('/')
                .map(|s| if s.starts_with('{') { "x" } else { s })
                .collect::<Vec<_>>()
                .join("/");
            let m = Method::from_bytes(method.as_bytes()).unwrap();
            let got = label(&admin_api_requirement(&m, &concrete));
            assert_eq!(got, want, "{method} {path}");
        }
    }
}
