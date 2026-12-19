//! Axum application router for the Helios Terminology Server.
//!
//! [`create_app`] is the single entry point that wires every HTTP handler to
//! its route and attaches middleware.  It is called from `main.rs` during
//! server startup and from integration tests that use the crate as a library.
//!
//! ## Middleware stack (outermost → innermost)
//!
//! 1. **Tracing** — emits `tracing` spans for every request/response pair.
//! 2. **Timeout** — hard 30-second request deadline (non-configurable).
//! 3. **CORS** — configurable allowed origins; enabled by default with `*`.
//! 4. **Response compression** — gzip/deflate/br/zstd when the client sends
//!    `Accept-Encoding` (adds `Content-Encoding` + `Vary: Accept-Encoding`).
//! 5. **Request decompression** — bodies sent with `Content-Encoding` are
//!    decompressed before parsing; unsupported encodings get `415`.
//! 6. **Body-size limit** — `HTS_MAX_BODY_SIZE` (default 10 MiB), measured on
//!    the decompressed body.
//!
//! ## Route registration order
//!
//! Instance-level operation routes (e.g., `/CodeSystem/{id}/$lookup`) **must**
//! be registered before the bare `/{id}` CRUD routes.  Axum resolves routes in
//! registration order; placing the operation routes first prevents the CRUD
//! handler from capturing requests that end with an operation suffix.

use crate::operations::batch::batch_handler;
use crate::operations::batch_validate::{cs_batch_validate_handler, vs_batch_validate_handler};
use axum::extract::DefaultBodyLimit;
use axum::{
    Router,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use std::sync::Arc;
use std::time::Duration;
use tower_http::{
    compression::CompressionLayer, cors::CorsLayer, decompression::RequestDecompressionLayer,
    timeout::TimeoutLayer, trace::TraceLayer,
};

use crate::config::HtsConfig;
use crate::import::BundleImportBackend;
use crate::operations::closure::closure_handler;
use crate::operations::compare::{
    compare_by_id_post, compare_handler, get_compare_by_id, get_compare_handler,
};
use crate::operations::crud::{
    create_code_system, create_concept_map, create_value_set, delete_code_system,
    delete_concept_map, delete_value_set, read_code_system, read_concept_map, read_value_set,
    update_code_system, update_concept_map, update_value_set,
};
use crate::operations::expand::{
    expand_by_id_post, expand_handler, get_expand_by_id, get_expand_handler,
};
use crate::operations::health::health_handler;
use crate::operations::import_bundle::import_handler;
use crate::operations::lookup::{
    get_lookup_by_id, get_lookup_handler, lookup_by_id_post, lookup_handler,
};
use crate::operations::metadata::metadata_handler;
use crate::operations::search::{search_code_systems, search_concept_maps, search_value_sets};
use crate::operations::subsumes::{get_subsumes_handler, subsumes_handler};
use crate::operations::translate::{
    get_translate_by_id, get_translate_handler, translate_by_id_post, translate_handler,
};
use crate::operations::validate_code::{
    get_validate_code_handler, get_vs_validate_by_id, get_vs_validate_code_handler,
    validate_code_handler, vs_validate_by_id_post, vs_validate_code_handler,
};
use crate::state::AppState;
use crate::traits::TerminologyBackend;

/// Redirects the bare root URL to the HTS UI home (`/ui/hts`).
///
/// Mounted by [`create_app`] only when `config.ui_enabled` is true, so a UI-off
/// deployment keeps axum's default 405 on `GET /` instead of pointing operators
/// at a 404. Returns a 308 (permanent) mirroring the trailing-slash
/// canonicalization pattern in `helios-hts-ui`'s `home.rs`; the sibling
/// `POST /` FHIR batch route on the same path is unaffected because axum merges
/// compatible method routers per path.
async fn root_redirect() -> Response {
    Redirect::permanent("/ui/hts").into_response()
}

/// Build the Axum application router with all middleware and routes.
///
/// Accepts the runtime [`HtsConfig`] (for CORS and other settings) and the
/// shared [`AppState`] (backend + pools).  Returns a fully configured Axum
/// [`Router`] ready to be bound to a TCP listener.
///
/// # Panics
///
/// Does not panic.  Invalid CORS origin strings are silently dropped because
/// [`CorsLayer`] validates origins lazily at request time.
/// The cluster-shared administrator session store, set by the `hts` binary
/// before [`create_app`] when it runs on PostgreSQL (see
/// `helios_admin_auth::store`). Unset: sessions stay per process.
pub static ADMIN_SESSION_STORE: std::sync::OnceLock<
    std::sync::Arc<dyn helios_admin_auth::AdminSessionStore>,
> = std::sync::OnceLock::new();

pub fn create_app<B>(config: &HtsConfig, state: AppState<B>) -> Router
where
    B: TerminologyBackend + BundleImportBackend + crate::admin::TerminologyAdmin + Clone + 'static,
{
    let cors = build_cors(config);
    let audit = state.audit.clone();

    // Terminology management (`HTS_ADMIN_UI=true`): the `/admin` API and its
    // background job worker. Built before the UI so the console can mount the
    // same router under its own prefix.
    let admin = if config.admin_ui {
        build_admin(config, &state)
    } else {
        None
    };

    // Administrator sign-in (`HTS_ADMIN_PASSWORD`). Fails closed: with the
    // admin API on and no password, every admin endpoint answers 503. The
    // same gate guards `/admin`, the console's `/ui/hts/api/admin` mount of
    // it, and the console's management pages.
    let gate = helios_admin_auth::AdminGate::configure(
        "HTS",
        config
            .admin_auth
            .clone()
            .unwrap_or_else(|| helios_admin_auth::AdminSettings::from_env("HTS")),
        config.admin_ui,
        helios_hts_ui::ADMIN_COOKIE,
    );
    // Multi-instance: share administrator sessions and the lockout through
    // the database when the binary opened a store (PostgreSQL backend).
    if let (Some(auth), Some(store)) = (gate.auth(), ADMIN_SESSION_STORE.get()) {
        auth.attach_store(store.clone());
    }
    let bearer = crate::write_guard::bearer_provider_from_env();
    let writes_gate = writes_gate(&gate, config.require_auth_for_writes, bearer.is_some());
    let admin = admin.map(|router| {
        router
            // Inside the admin gate: who the administrator is, for the audit trail.
            .layer(axum::middleware::from_fn(crate::audit::capture_admin_user))
            .layer(axum::middleware::from_fn_with_state(
                helios_admin_auth::Guard {
                    gate: gate.clone(),
                    protects: |_, _| true,
                    style: helios_admin_auth::Style::Api { fhir: false },
                },
                helios_admin_auth::guard,
            ))
    });

    let allowed_hosts =
        crate::allowed_hosts::AllowedHosts::new(&config.host, &config.allowed_hosts);
    if !allowed_hosts.is_enforced() && config.allowed_hosts.trim().is_empty() {
        tracing::warn!(
            host = %config.host,
            "The Host header of requests is not checked on this bind address; \
             set HTS_ALLOWED_HOSTS to the names this server is reached by"
        );
    }

    if state.max_expansion_size_ceiling < state.max_expansion_size {
        tracing::warn!(
            max_expansion_size = state.max_expansion_size,
            max_expansion_size_ceiling = state.max_expansion_size_ceiling,
            "HTS_MAX_EXPANSION_SIZE_CEILING is below HTS_MAX_EXPANSION_SIZE; \
             the X-TOO-COSTLY-THRESHOLD header is capped at HTS_MAX_EXPANSION_SIZE instead"
        );
    }

    // Optional HTS administrative UI (crates/hts-ui) mounted at `/ui` so
    // routes resolve as `/ui/hts`, `/ui/hts/assets/*`, etc. The crate owns
    // the `/hts` prefix internally so this mount point stays `/ui`, the same
    // place HFS mounts its own UI. On by default; opt out with
    // `HTS_UI_ENABLED=false`.
    //
    // Upstream URL policy (design doc §7 degraded state contract):
    //   1. `HTS_UI_UPSTREAM_URL` when set — lets a developer point the UI at
    //      a remote HTS without a rebuild;
    //   2. otherwise loopback to *this* binary's `127.0.0.1:{port}`. Not
    //      `config.host` because that may be `0.0.0.0` for external binds;
    //      the loopback client always uses the loopback interface.
    //
    // Bundled data footprint powers the dashboard's "Bundled data: X MB"
    // tile. `None` when no `HTS_BOOTSTRAP_DIR` was configured — the tile
    // then shows an em-dash rather than a misleading zero.
    let hts_ui = if config.ui_enabled {
        let upstream_url = std::env::var("HTS_UI_UPSTREAM_URL")
            .unwrap_or_else(|_| format!("http://127.0.0.1:{}", config.port));
        let upstream = helios_hts_ui::UpstreamClient::new(upstream_url).map(|client| {
            // The console's management pages call `/admin` over loopback with
            // the administrator's credential; the page guard has already
            // required the browser to sign in.
            match gate.auth() {
                Some(auth) => client.with_admin_authorization(auth.service_authorization()),
                None => client,
            }
        });
        let upstream = upstream.unwrap_or_else(|err| {
            // reqwest's builder fails only under very degenerate conditions
            // (e.g. no TLS backend, which cannot happen here — we use
            // default_features = false with no TLS feature). Log loudly if
            // it ever does and fall back to a client aimed at a closed loopback
            // port so the dashboard degrades cleanly instead of the whole
            // binary crashing.
            tracing::error!(
                ?err,
                "hts-ui: upstream client build failed; UI will render only the degraded banner"
            );
            helios_hts_ui::UpstreamClient::new("http://127.0.0.1:1")
                .expect("closed loopback URL should always parse")
        });
        // The expand workbench offers thresholds up to the ceiling this
        // server enforces, not a compiled-in copy of its default.
        let upstream =
            upstream.with_expansion_size_ceiling(u64::from(state.expansion_size_ceiling()));
        let bundled_data_bytes = if config.bootstrap_dir.is_empty() {
            None
        } else {
            match dir_size_bytes(std::path::Path::new(&config.bootstrap_dir)) {
                Ok(bytes) => Some(bytes),
                Err(err) => {
                    tracing::warn!(
                        dir = %config.bootstrap_dir,
                        error = %err,
                        "hts-ui: could not compute bootstrap dir size; the tile will read `—`"
                    );
                    None
                }
            }
        };
        let ui_state = std::sync::Arc::new(helios_hts_ui::HtsUiState {
            fhir_version: FHIR_VERSION_LABEL,
            version: env!("CARGO_PKG_VERSION"),
            upstream,
            bundled_data_bytes,
            // Rolling `/metrics` samples for the Home request-rate chart.
            // Filled every 15 s by the sampler below (and by the Home page).
            metrics_ring: Default::default(),
        });
        helios_hts_ui::spawn_metrics_sampler(&ui_state);
        Some(helios_hts_ui::router_with_admin_and_frame_ancestors(
            ui_state,
            admin.clone(),
            gate.clone(),
            &ui_frame_ancestors(std::env::var("HTS_UI_FRAME_ANCESTORS").ok().as_deref()),
        ))
    } else {
        None
    };

    let router = tx_api_router(
        state,
        crate::write_guard::WriteGuard {
            gate: writes_gate,
            max_body_size: config.max_body_size,
            bearer,
            readonly: false,
        },
    )
    // Writes a page on another origin sends are refused (#2947).
    .layer(axum::middleware::from_fn({
        let allowed = crate::cross_origin::AllowedOrigins::from_config(
            config.enable_cors,
            &config.cors_origins,
        );
        move |request, next| {
            crate::cross_origin::refuse_foreign_writes(allowed.clone(), request, next)
        }
    }));

    // Merge the optional UI router before wrapping the whole app in the
    // observability / cors / timeout / trace layers so the UI benefits from
    // the same shared middleware stack (metrics + trace spans).
    //
    // `GET /` -> 308 `/ui/hts`: reviewer-requested landing so browsers hitting
    // the bare root URL end up on the HTS UI home instead of seeing axum's
    // "405 Method Not Allowed" for the POST-only FHIR batch endpoint.
    // Registered inside the `ui_enabled` branch so a UI-off deployment keeps
    // the current 405 behavior (redirecting to `/ui/hts` when that route is
    // not mounted would send operators to a 404). `Redirect::permanent`
    // (308) is the idiomatic choice mirrored from `hts-ui/src/home.rs`
    // trailing-slash canonicalization; the existing `POST /` batch handler
    // is unaffected because axum's `Router::route` merges compatible method
    // routers on the same path.
    let router = match admin {
        Some(admin) => router.nest("/admin", admin),
        None => router,
    };

    // The audit trail (`HTS_AUDIT_*`): `GET /AuditEvent` over the store, for
    // the administrator only, and the recording layer around the terminology
    // API and `/admin` (not the console's pages).
    let router = match &audit {
        Some(audit) => {
            // The trail is sensitive: without an administrator password it is
            // locked rather than open (unlike reads of the terminology).
            let trail_gate = match &gate {
                helios_admin_auth::AdminGate::Open => {
                    helios_admin_auth::AdminGate::Locked(Arc::from(
                        "the audit trail needs HTS_ADMIN_PASSWORD or HTS_ADMIN_PASSWORD_FILE",
                    ))
                }
                other => other.clone(),
            };
            let router = match &audit.search {
                Some(search) => router.merge(
                    crate::audit::router(Arc::clone(search))
                        .route_layer(axum::middleware::from_fn(crate::audit::capture_admin_user))
                        .route_layer(axum::middleware::from_fn_with_state(
                            helios_admin_auth::Guard {
                                gate: trail_gate,
                                protects: |_, _| true,
                                style: helios_admin_auth::Style::Api { fhir: true },
                            },
                            helios_admin_auth::guard,
                        )),
                ),
                None => router,
            };
            router.layer(axum::middleware::from_fn_with_state(
                Arc::clone(&audit.middleware),
                helios_audit::middleware::audit_middleware,
            ))
        }
        None => router,
    };
    let router = if let Some(ui) = hts_ui {
        router.route("/", get(root_redirect)).nest("/ui", ui)
    } else {
        router
    };

    router
        // Raise the body-size limit from axum's 2 MiB default to the
        // configured ceiling. The decompression layer below replaces the
        // request body before extractors read it, so this limit applies to
        // the *decompressed* bytes — a small highly-compressed payload
        // cannot bypass `HTS_MAX_BODY_SIZE`.
        .layer(DefaultBodyLimit::max(config.max_body_size))
        // Decompress request bodies sent with `Content-Encoding` (gzip,
        // deflate, br, zstd); unsupported encodings get 415. Compress
        // responses when the client sends `Accept-Encoding`.
        .layer(RequestDecompressionLayer::new())
        .layer(CompressionLayer::new())
        // Observability: `/metrics` (state-free) + per-request metrics/trace span.
        .merge(helios_observability::metrics::router())
        // Refuse a request addressed to a host this server does not answer
        // to, on every route, `/ui` and `/metrics` included.
        .layer(axum::middleware::from_fn(move |request, next| {
            crate::allowed_hosts::refuse_unknown_hosts(allowed_hosts.clone(), request, next)
        }))
        // A panic in a handler is answered with 500 and an OperationOutcome
        // instead of a closed connection; the layers below see that 500.
        .layer(axum::middleware::from_fn(
            helios_observability::panics::catch_panic,
        ))
        .layer(axum::middleware::from_fn(
            helios_observability::middleware::track,
        ))
        .layer(cors)
        // `POST /import?finalize=true` stops waiting on its closure rebuild
        // after `AppState::import_finalize_wait` (20 s) and answers 202, so
        // keep that below this limit if either changes.
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(config.request_timeout.max(1)),
        ))
        // Method and path only: the default span logs the query string (#2149).
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(helios_observability::middleware::request_span),
        )
}

/// The terminology FHIR API (operations, CRUD, search, batch, `/import`,
/// `/health`, `/metadata`) with its write guard and admin-user capture, and
/// no other middleware: [`create_app`] wraps it for the standalone server,
/// and the embedded service of `hfs` ([`crate::embedded`]) mounts it at `/tx`
/// and drives it in-process through `LoopbackTerminology`.
pub fn tx_api_router<B>(state: AppState<B>, guard: crate::write_guard::WriteGuard) -> Router
where
    B: TerminologyBackend + BundleImportBackend + crate::admin::TerminologyAdmin + Clone + 'static,
{
    Router::new()
        // ── Batch / transaction ───────────────────────────────────────────────
        .route("/", post(batch_handler::<B>))
        // ── Utility ──────────────────────────────────────────────────────────
        .route("/health", get(health_handler::<B>))
        // ── Capabilities ─────────────────────────────────────────────────────
        .route("/metadata", get(metadata_handler::<B>))
        // ── CodeSystem operations ─────────────────────────────────────────────
        .route(
            "/CodeSystem/$lookup",
            get(get_lookup_handler::<B>).post(lookup_handler::<B>),
        )
        .route(
            "/CodeSystem/$validate-code",
            get(get_validate_code_handler::<B>).post(validate_code_handler::<B>),
        )
        .route(
            "/CodeSystem/$hm-explore",
            get(crate::explore::explore_handler::<B>),
        )
        .route(
            "/CodeSystem/$subsumes",
            get(get_subsumes_handler::<B>).post(subsumes_handler::<B>),
        )
        // ── Bundle import ─────────────────────────────────────────────────────
        .route("/import", post(import_handler::<B>))
        // ── ValueSet operations ───────────────────────────────────────────────
        .route(
            "/ValueSet/$expand",
            get(get_expand_handler::<B>).post(expand_handler::<B>),
        )
        .route(
            "/ValueSet/$validate-code",
            get(get_vs_validate_code_handler::<B>).post(vs_validate_code_handler::<B>),
        )
        .route(
            "/ValueSet/$compare",
            get(get_compare_handler::<B>).post(compare_handler::<B>),
        )
        .route(
            "/ValueSet/$batch-validate-code",
            post(vs_batch_validate_handler::<B>),
        )
        .route(
            "/CodeSystem/$batch-validate-code",
            post(cs_batch_validate_handler::<B>),
        )
        // ── ConceptMap operations ─────────────────────────────────────────────
        .route(
            "/ConceptMap/$translate",
            get(get_translate_handler::<B>).post(translate_handler::<B>),
        )
        .route("/ConceptMap/$closure", post(closure_handler::<B>))
        // `$closure` is a system-level operation (`[base]/$closure`).
        .route("/$closure", post(closure_handler::<B>))
        // ── Resource CRUD + Search ────────────────────────────────────────────────
        // GET /CodeSystem searches; POST /CodeSystem creates.
        .route(
            "/CodeSystem",
            get(search_code_systems::<B>).post(create_code_system::<B>),
        )
        // Instance-level CodeSystem operations MUST be registered before /{id} CRUD.
        .route(
            "/CodeSystem/{id}/$lookup",
            get(get_lookup_by_id::<B>).post(lookup_by_id_post::<B>),
        )
        .route(
            "/CodeSystem/{id}",
            get(read_code_system::<B>)
                .put(update_code_system::<B>)
                .delete(delete_code_system::<B>),
        )
        // GET /ValueSet searches; POST /ValueSet creates.
        .route(
            "/ValueSet",
            get(search_value_sets::<B>).post(create_value_set::<B>),
        )
        // Instance-level operations MUST be registered before /{id} so Axum
        // matches /ValueSet/abc/$expand before /ValueSet/{id}.
        .route(
            "/ValueSet/{id}/$expand",
            get(get_expand_by_id::<B>).post(expand_by_id_post::<B>),
        )
        .route(
            "/ValueSet/{id}/$validate-code",
            get(get_vs_validate_by_id::<B>).post(vs_validate_by_id_post::<B>),
        )
        .route(
            "/ValueSet/{id}/$compare",
            get(get_compare_by_id::<B>).post(compare_by_id_post::<B>),
        )
        .route(
            "/ValueSet/{id}",
            get(read_value_set::<B>)
                .put(update_value_set::<B>)
                .delete(delete_value_set::<B>),
        )
        // GET /ConceptMap searches; POST /ConceptMap creates.
        .route(
            "/ConceptMap",
            get(search_concept_maps::<B>).post(create_concept_map::<B>),
        )
        // Instance-level ConceptMap operations.
        .route(
            "/ConceptMap/{id}/$translate",
            get(get_translate_by_id::<B>).post(translate_by_id_post::<B>),
        )
        .route(
            "/ConceptMap/{id}",
            get(read_concept_map::<B>)
                .put(update_concept_map::<B>)
                .delete(delete_concept_map::<B>),
        )
        .with_state(state)
        .route_layer(axum::middleware::from_fn(crate::audit::capture_admin_user))
        // Terminology writes need the administrator (`HTS_REQUIRE_AUTH_FOR_WRITES`).
        // A route layer, so only matched routes are guarded, and inside the
        // decompression layer below, so a batch body is classified decompressed.
        .route_layer(axum::middleware::from_fn_with_state(
            guard,
            crate::write_guard::guard,
        ))
}

/// The gate for state-changing terminology requests: the admin gate when
/// `HTS_REQUIRE_AUTH_FOR_WRITES` is on (default: on when a password is set),
/// else open — logged, since anyone can then rewrite the terminology.
pub fn writes_gate(
    admin: &helios_admin_auth::AdminGate,
    require: Option<bool>,
    bearer: bool,
) -> helios_admin_auth::AdminGate {
    use helios_admin_auth::AdminGate;
    let has_password = matches!(admin, AdminGate::Password(_));
    if !require.unwrap_or(has_password || bearer) {
        if has_password {
            tracing::warn!(
                "HTS_REQUIRE_AUTH_FOR_WRITES=false: CodeSystem/ValueSet/ConceptMap create, \
                 update and delete, /import and write batches are open to anyone"
            );
        } else {
            tracing::warn!(
                "terminology writes (CodeSystem/ValueSet/ConceptMap create, update and delete, \
                 /import, write batches) are unauthenticated: set HTS_ADMIN_PASSWORD to require \
                 the administrator for them"
            );
        }
        return AdminGate::Open;
    }
    match admin {
        AdminGate::Open if bearer => {
            tracing::info!(
                "terminology writes require a SMART/OIDC bearer token (no HTS_ADMIN_PASSWORD, so \
                 the administrator credential is not available)"
            );
            AdminGate::Locked(std::sync::Arc::from(
                "terminology writes need a bearer token with write scopes on the terminology types",
            ))
        }
        AdminGate::Open => {
            tracing::error!(
                "HTS_REQUIRE_AUTH_FOR_WRITES=true but no HTS_ADMIN_PASSWORD is set: terminology \
                 writes answer 503 until one is"
            );
            AdminGate::Locked(std::sync::Arc::from(
                "terminology writes are locked: HTS_REQUIRE_AUTH_FOR_WRITES=true needs \
                 HTS_ADMIN_PASSWORD or HTS_ADMIN_PASSWORD_FILE",
            ))
        }
        gate => {
            tracing::info!("terminology writes require the administrator credential");
            gate.clone()
        }
    }
}

/// Wire the admin core to this app's backend and caches and start its worker.
///
/// Returns `None` (admin stays off, with an error logged) when the data
/// directory cannot be created, rather than failing the whole server.
pub fn build_admin<B>(config: &HtsConfig, state: &AppState<B>) -> Option<Router>
where
    B: TerminologyBackend + BundleImportBackend + crate::admin::TerminologyAdmin + Clone + 'static,
{
    let admin_config = crate::admin::AdminConfig::from_hts(config);
    let ops: Arc<dyn crate::admin::TerminologyAdmin> = state.backend.clone();
    let importer: Arc<dyn BundleImportBackend> = state.importing_backend().clone();
    // Embedded in hfs: admin-job imports are paced so FHIR traffic on the
    // same database keeps its latency (`HFS_TERMINOLOGY_IMPORT_*`).
    let importer: Arc<dyn BundleImportBackend> = match &state.import_throttle {
        Some(policy) => {
            tracing::info!(?policy, "terminology admin imports are throttled");
            Arc::new(crate::import::throttle::ThrottledBackend::new(
                importer,
                policy.clone(),
            ))
        }
        None => importer,
    };
    let on_change = {
        let st = state.clone();
        Arc::new(move || {
            st.clear_expand_cache();
            st.backend().invalidate_caches();
        }) as Arc<dyn Fn() + Send + Sync>
    };
    let core = match crate::admin::AdminCore::new(
        admin_config,
        ops,
        importer,
        state.active_resource_store(),
        on_change,
    ) {
        Ok(core) => core,
        Err(err) => {
            tracing::error!(%err, "HTS_ADMIN_UI: cannot create the admin data directory; admin API disabled");
            return None;
        }
    };
    if let Some(audit) = &state.audit {
        core.audit.attach_sink(
            Arc::clone(&audit.middleware.sink),
            audit.middleware.config.source_observer.clone(),
        );
    }
    if tokio::runtime::Handle::try_current().is_ok() {
        // Embedded in hfs: the job worker (uploads, imports, package
        // installs) runs on the niced terminology-import runtime (§8.2).
        match &state.import_runtime {
            Some(handle) => {
                let c = core.clone();
                handle.spawn(async move { crate::admin::jobs::start_worker(c) });
            }
            None => crate::admin::jobs::start_worker(core.clone()),
        }
        let c = core.clone();
        tokio::spawn(async move {
            let n = c.uploads.purge_stale(chrono::Duration::days(7)).await;
            if n > 0 {
                tracing::info!(removed = n, "purged stale incomplete uploads");
            }
        });
    } else {
        tracing::error!("HTS_ADMIN_UI: no Tokio runtime at router build; jobs will not run");
    }
    tracing::info!(
        data_dir = %core.config.data_dir.display(),
        import_dir = ?core.config.import_dir,
        registry = ?core.config.registry_url,
        "terminology admin API enabled at /admin"
    );
    Some(crate::admin::routes::router(core))
}

/// Recursively size a directory in bytes. Small utility used at HTS-UI
/// mount time to compute the "Bundled data: X MiB" dashboard tile.
///
/// Returns `Err` on the first I/O failure so operator-facing errors don't
/// mix "partial walk succeeded" with "walk failed" — callers log and fall
/// back to `None` for the tile.
fn dir_size_bytes(dir: &std::path::Path) -> std::io::Result<u64> {
    let mut total: u64 = 0;
    let mut stack: Vec<std::path::PathBuf> = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_dir() {
            for entry in std::fs::read_dir(&path)? {
                stack.push(entry?.path());
            }
        } else if meta.is_file() {
            total = total.saturating_add(meta.len());
        }
        // Symlinks and other non-file entries: skip silently — the bootstrap
        // directory contract is "regular files under a directory tree".
    }
    Ok(total)
}

/// Compile-time FHIR version label rendered in the HTS UI topbar.
///
/// The `hts` binary is built for exactly one FHIR version (features are
/// mutually exclusive in this crate's build matrix). R4 is the workspace
/// default; the CI matrix and Docker images set exactly one of the four.
#[cfg(feature = "R4")]
const FHIR_VERSION_LABEL: &str = "R4";
#[cfg(all(feature = "R4B", not(feature = "R4")))]
const FHIR_VERSION_LABEL: &str = "R4B";
#[cfg(all(feature = "R5", not(feature = "R4"), not(feature = "R4B")))]
const FHIR_VERSION_LABEL: &str = "R5";
#[cfg(all(
    feature = "R6",
    not(feature = "R4"),
    not(feature = "R4B"),
    not(feature = "R5")
))]
const FHIR_VERSION_LABEL: &str = "R6";
#[cfg(not(any(feature = "R4", feature = "R4B", feature = "R5", feature = "R6")))]
const FHIR_VERSION_LABEL: &str = "R4";

fn build_cors(config: &HtsConfig) -> CorsLayer {
    if !config.enable_cors {
        return CorsLayer::new();
    }

    if config.cors_origins.trim() == "*" {
        CorsLayer::permissive()
    } else {
        use axum::http::{Method, header};

        let origins: Vec<axum::http::HeaderValue> = config
            .cors_origins
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();

        // With explicit origins the browser enforces the allow-lists below;
        // include `Content-Encoding` so clients can send compressed bodies
        // and `Accept-Language` so they can request designation languages.
        CorsLayer::new()
            .allow_origin(origins)
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PUT,
                Method::DELETE,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::CONTENT_TYPE,
                header::ACCEPT,
                header::ACCEPT_LANGUAGE,
                header::AUTHORIZATION,
                header::CONTENT_ENCODING,
            ])
    }
}

/// The pages allowed to show the UI inside a frame, from the value of
/// `HTS_UI_FRAME_ANCESTORS`: nobody when it is unset or empty, otherwise
/// `self` and the exact origins it lists. A list with an entry that is
/// neither is refused as a whole, with a warning, and nobody may frame the UI.
fn ui_frame_ancestors(setting: Option<&str>) -> helios_hts_ui::FrameAncestors {
    match helios_hts_ui::FrameAncestors::parse(setting.unwrap_or_default()) {
        Ok(policy) => policy,
        Err(err) => {
            tracing::warn!(
                error = %err,
                "HTS_UI_FRAME_ANCESTORS is not a list of origins; no page may frame the UI"
            );
            helios_hts_ui::FrameAncestors::none()
        }
    }
}

#[cfg(test)]
mod ui_frame_ancestors_tests {
    use super::ui_frame_ancestors;

    #[test]
    fn nobody_may_frame_the_ui_unless_the_setting_lists_an_origin() {
        assert!(ui_frame_ancestors(None).is_none());
        assert!(ui_frame_ancestors(Some("")).is_none());
        assert_eq!(
            ui_frame_ancestors(Some("https://portal.example.org")).content_security_policy(),
            "frame-ancestors https://portal.example.org"
        );
    }

    #[test]
    fn a_setting_with_a_bad_entry_lets_nobody_frame_the_ui() {
        assert!(ui_frame_ancestors(Some("self, *")).is_none());
    }
}
