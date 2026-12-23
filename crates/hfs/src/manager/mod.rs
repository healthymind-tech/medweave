//! FHIR server manager wiring (`docs/design/fhir-server-manager.md` §15).
//!
//! [`init`] runs once per process, after the primary storage is up and
//! before the app is built. It opens the endpoint store (PostgreSQL when the
//! primary is PostgreSQL, else the memory store fed from `HFS_ENDPOINTS_FILE`),
//! makes sure the default endpoint row exists, and — only with
//! `HFS_MANAGER=on` — builds the [`ManagerContext`] every manager package
//! hooks into: the registry and its watcher/LISTEN tasks (P1, [`endpoints`]),
//! console sign-in (P3, `install_console_auth`), sync workers (P6,
//! `install_sync`). Packages add routes to [`ManagerContext::routes`] (merged
//! into the app by [`attach`]) and background tasks to
//! [`ManagerContext::tasks`].
//!
//! With `HFS_MANAGER=off` (the default) [`init`] returns `None` and the app is
//! built exactly as before; on PostgreSQL the default endpoint row is still
//! written (rollout step R0), which nothing reads.

pub mod console_auth;
pub mod endpoints;
pub mod sync;
#[cfg(feature = "ui")]
pub mod ui;
pub mod validation_scan;

use std::sync::Arc;

use helios_endpoints::{EndpointRegistry, EndpointStore, OutboundPolicy, SecretKeyRing};
use helios_rest::ServerConfig;
use helios_rest::endpoint::EndpointRuntime;
use tracing::{info, warn};

/// `HFS_MANAGER=off|on` (design D-18).
pub const MANAGER_ENV: &str = "HFS_MANAGER";

/// `HFS_MANAGER_ALLOW_URL_TENANTS=true` lets the manager start with URL-path
/// tenant routing (`url_path` / `both`), which otherwise is refused: implicit
/// URL tenants would sit next to named endpoints (design §4.4).
pub const ALLOW_URL_TENANTS_ENV: &str = "HFS_MANAGER_ALLOW_URL_TENANTS";

/// Whether `HFS_MANAGER` switches the manager on (an on/off value, default
/// off; an unrecognised value, refused at startup, leaves it off).
pub fn manager_enabled() -> bool {
    helios_env_switch::env_switch_or(MANAGER_ENV, false, false)
}

/// The PostgreSQL primary, for the shared endpoint store and its LISTEN
/// session.
#[cfg(feature = "postgres")]
pub struct PgHandle {
    /// The backend's shared pool.
    pub pool: helios_endpoints::pg::deadpool_postgres::Pool,
    /// A dedicated-connection config for `LISTEN hfs_config`.
    pub listen: helios_endpoints::pg::tokio_postgres::Config,
    /// The pool's TLS connector, for the `LISTEN` sessions (#2746).
    pub tls: helios_persistence::backends::postgres::tls::PostgresTlsConnector,
}

#[cfg(feature = "postgres")]
impl PgHandle {
    /// From a PostgreSQL backend (pool + its retained connection settings,
    /// TLS included).
    pub fn from_backend(
        backend: &helios_persistence::backends::postgres::PostgresBackend,
    ) -> anyhow::Result<Self> {
        let c = backend.config();
        let tls = c
            .tls_settings()
            .connector()
            .map_err(|e| anyhow::anyhow!("PostgreSQL TLS for the LISTEN sessions: {e}"))?;
        Ok(Self {
            pool: backend.shared_pool(),
            listen: c.session_config("hfs-endpoint-config"),
            tls,
        })
    }
}

/// Placeholder when the binary has no PostgreSQL support.
#[cfg(not(feature = "postgres"))]
pub struct PgHandle;

/// Everything the manager packages share (design §15, P1 "Provides").
/// Some fields are read only by later packages' hooks (P3 console auth, P4
/// admin API, P6 sync).
#[allow(dead_code)]
pub struct ManagerContext {
    /// Server configuration.
    pub config: ServerConfig,
    /// The PostgreSQL primary's shared pool, when the primary is PostgreSQL.
    #[cfg(feature = "postgres")]
    pub pool: Option<helios_endpoints::pg::deadpool_postgres::Pool>,
    /// The endpoint registry.
    pub registry: Arc<EndpointRegistry>,
    /// The endpoint store.
    pub store: Arc<dyn EndpointStore>,
    /// `HFS_SECRET_KEYS`; `None` = storing secrets is refused (D-12).
    pub key_ring: Option<Arc<SecretKeyRing>>,
    /// `HFS_OUTBOUND_ALLOW` SSRF policy (D-13).
    pub outbound: Arc<OutboundPolicy>,
    /// Routers merged into the app by [`attach`].
    pub routes: Vec<axum::Router>,
    /// Where the app publishes the endpoint admin service (P4) it builds;
    /// the console (P5) writes through the same state.
    pub admin_api: helios_rest::endpoint::AdminApiSlot,
    /// Background tasks (aborted when the context is dropped at shutdown).
    pub tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl ManagerContext {
    /// The runtime the REST app builder installs the dispatcher from.
    pub fn runtime(&self) -> EndpointRuntime {
        EndpointRuntime::new(Arc::clone(&self.registry), Arc::clone(&self.store))
            .with_admin_api_slot(Arc::clone(&self.admin_api))
    }
}

impl Drop for ManagerContext {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// Opens the endpoint store and, with `HFS_MANAGER=on`, the manager context.
pub async fn init(
    config: &ServerConfig,
    pg: Option<PgHandle>,
) -> anyhow::Result<Option<ManagerContext>> {
    init_with(config, pg, manager_enabled(), |name| {
        std::env::var(name).ok()
    })
    .await
}

/// [`init`] with the switch and the environment injected (tests).
pub async fn init_with(
    config: &ServerConfig,
    pg: Option<PgHandle>,
    enabled: bool,
    env: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Option<ManagerContext>> {
    #[cfg(feature = "postgres")]
    let (store, pool, listen): (Arc<dyn EndpointStore>, _, _) = match pg {
        Some(pg) => (
            Arc::new(helios_endpoints::pg::PgEndpointStore::new(pg.pool.clone())),
            Some(pg.pool),
            Some((pg.listen, pg.tls)),
        ),
        None => (
            Arc::new(helios_endpoints::MemoryEndpointStore::new()),
            None,
            None,
        ),
    };
    #[cfg(not(feature = "postgres"))]
    let (store, listen): (Arc<dyn EndpointStore>, endpoints::Listen) = {
        let _ = pg;
        (Arc::new(helios_endpoints::MemoryEndpointStore::new()), None)
    };
    #[cfg(feature = "postgres")]
    let persistent = pool.is_some();
    #[cfg(not(feature = "postgres"))]
    let persistent = false;

    if !enabled {
        // Rollout R0: the schema and the default endpoint row exist before
        // anyone switches the manager on. Best effort — nothing reads it yet.
        if persistent {
            if let Err(e) = endpoints::ensure_default(store.as_ref(), config).await {
                warn!(error = %e, "could not write the default endpoint row (HFS_MANAGER is off; ignored)");
            }
        }
        return Ok(None);
    }

    if config.multitenancy.routing_mode.supports_url_path()
        && !helios_env_switch::switch_or(
            ALLOW_URL_TENANTS_ENV,
            env(ALLOW_URL_TENANTS_ENV).as_deref(),
            false,
            false,
        )
    {
        anyhow::bail!(
            "HFS_MANAGER=on cannot be combined with HFS_TENANT_ROUTING_MODE=url_path/both: \
             implicit URL tenants would sit next to named endpoints. Use header_only, or set \
             {ALLOW_URL_TENANTS_ENV}=true to accept it"
        );
    }

    let key_ring = SecretKeyRing::from_lookup(&env)
        .map_err(|e| anyhow::anyhow!("HFS_SECRET_KEYS is invalid: {e}"))?
        .map(Arc::new);
    if key_ring.is_none() {
        info!("HFS_SECRET_KEYS is not set: endpoint secrets cannot be stored");
    }
    let outbound = Arc::new(OutboundPolicy::parse(
        &env(helios_endpoints::outbound::ALLOW_ENV).unwrap_or_default(),
    ));

    let registry = endpoints::open_registry(store.as_ref(), config, &env).await?;
    let mut ctx = ManagerContext {
        config: config.clone(),
        #[cfg(feature = "postgres")]
        pool,
        registry,
        store,
        key_ring,
        outbound,
        routes: Vec::new(),
        admin_api: Default::default(),
        tasks: Vec::new(),
    };

    // Package hooks, in integration order (P1 → P6). Each package adds one
    // `install_*` line here.
    endpoints::install(&mut ctx, listen, persistent);
    #[cfg(feature = "ui")]
    ui::install_ui(&ctx);

    info!(
        endpoints = ctx.registry.snapshot().endpoints().len(),
        epoch = ctx.registry.snapshot().epoch(),
        "FHIR server manager is ON"
    );
    warn_auth_off(
        ctx.registry.snapshot().endpoints(),
        helios_auth::AuthConfig::from_env().effective_mode(),
    );
    Ok(Some(ctx))
}

/// The endpoints whose FHIR API is open to anonymous callers, as
/// `(name, writes open too)`: auth mode `off` (reads and writes) or
/// `write-protect` (reads), set on the endpoint or inherited from the
/// server's effective mode (`HFS_AUTH_MODE`, legacy `HFS_AUTH_ENABLED`).
pub fn open_endpoints(
    endpoints: &[Arc<helios_endpoints::Endpoint>],
    server_mode: helios_auth::AuthMode,
) -> Vec<(String, bool)> {
    use helios_endpoints::model::AuthMode as Ep;
    let server = match server_mode {
        helios_auth::AuthMode::Off => Ep::Off,
        helios_auth::AuthMode::WriteProtect => Ep::WriteProtect,
        helios_auth::AuthMode::Full => Ep::Full,
    };
    endpoints
        .iter()
        .filter_map(|e| match e.spec.auth.as_ref().map_or(server, |a| a.mode) {
            Ep::Off => Some((e.name().to_string(), true)),
            Ep::WriteProtect => Some((e.name().to_string(), false)),
            Ep::Full => None,
        })
        .collect()
}

/// Logs a warning naming every endpoint whose FHIR API is open
/// ([`open_endpoints`]). Console access rules do not protect such an
/// endpoint: hiding it in the console is not access control, anyone who
/// can reach the server can read (and with auth `off` write) its data.
fn warn_auth_off(
    endpoints: &[Arc<helios_endpoints::Endpoint>],
    server_mode: helios_auth::AuthMode,
) {
    let open = open_endpoints(endpoints, server_mode);
    let names = |writes: bool| {
        open.iter()
            .filter(|(_, w)| *w == writes)
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (off, reads) = (names(true), names(false));
    if !off.is_empty() {
        warn!(
            endpoints = %off,
            "FHIR authentication is off on these endpoints: their FHIR API admits every caller, \
             whatever console roles say (console roles only govern the console)"
        );
    }
    if !reads.is_empty() {
        warn!(
            endpoints = %reads,
            "FHIR authentication is write-protect on these endpoints: anyone can read their data \
             without a credential, whatever console roles say (set auth to full to protect reads)"
        );
    }
}

/// The ops bundle with the manager runtime attached (unchanged when off).
pub fn with_endpoints(
    mut ops: helios_rest::OperationsBundle,
    manager: Option<&ManagerContext>,
) -> helios_rest::OperationsBundle {
    ops.endpoints = manager.map(ManagerContext::runtime);
    ops
}

/// Merges the manager's routes into `app` and keeps the context (its tasks)
/// alive for the life of the process.
pub fn attach(manager: Option<ManagerContext>, app: axum::Router) -> axum::Router {
    let Some(mut ctx) = manager else {
        return app;
    };
    // The built-in authorization server resolves endpoint names to their
    // public base URLs (`aud`) through the registry.
    let _ = crate::idp::REGISTRY.set(Arc::clone(&ctx.registry));
    let _ = crate::idp_console::ENDPOINT_STORE.set(Arc::clone(&ctx.store));
    let app = std::mem::take(&mut ctx.routes)
        .into_iter()
        .fold(app, |app, routes| app.merge(routes));
    // The tasks run until the process exits.
    std::mem::forget(ctx);
    app
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `write-protect` (reads open) counts as open next to `off`, set on the
    /// endpoint or inherited from the server's effective mode.
    #[test]
    fn open_endpoints_include_write_protect_and_inherited_modes() {
        use helios_endpoints::model::AuthMode as M;
        let ep = |name: &str, mode: Option<M>| {
            let mut spec = helios_endpoints::EndpointSpec::named(
                helios_endpoints::EndpointName::parse(name).unwrap(),
                name,
            );
            spec.auth = mode.map(|mode| helios_endpoints::EndpointAuth {
                mode,
                ..Default::default()
            });
            Arc::new(helios_endpoints::Endpoint {
                id: name.into(),
                revision: 1,
                spec,
                created_at: chrono::Utc::now(),
                updated_at: chrono::Utc::now(),
                created_by: None,
                updated_by: None,
            })
        };
        let all = [
            ep("off", Some(M::Off)),
            ep("wp", Some(M::WriteProtect)),
            ep("full", Some(M::Full)),
            ep("inherit", None),
        ];
        assert_eq!(
            open_endpoints(&all, helios_auth::AuthMode::Full),
            vec![("off".to_string(), true), ("wp".to_string(), false)]
        );
        assert_eq!(
            open_endpoints(&all, helios_auth::AuthMode::WriteProtect),
            vec![
                ("off".to_string(), true),
                ("wp".to_string(), false),
                ("inherit".to_string(), false)
            ]
        );
        assert_eq!(
            open_endpoints(&all, helios_auth::AuthMode::Off).last(),
            Some(&("inherit".to_string(), true))
        );
    }

    #[tokio::test]
    async fn off_builds_nothing_on_memory() {
        let cfg = ServerConfig::for_testing();
        assert!(
            init_with(&cfg, None, false, |_| None)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn on_builds_a_context_with_the_default_endpoint() {
        let cfg = ServerConfig::for_testing();
        let ctx = init_with(&cfg, None, true, |_| None)
            .await
            .unwrap()
            .unwrap();
        let snap = ctx.registry.snapshot();
        assert!(snap.default_endpoint().is_some());
        assert!(ctx.key_ring.is_none());
        let ops = with_endpoints(helios_rest::OperationsBundle::default(), Some(&ctx));
        assert!(ops.endpoints.is_some());
        let app = attach(Some(ctx), axum::Router::new());
        drop(app);
    }

    #[tokio::test]
    async fn on_refuses_url_tenants_unless_allowed() {
        let mut cfg = ServerConfig::for_testing();
        cfg.multitenancy.routing_mode = helios_rest::config::TenantRoutingMode::UrlPath;
        assert!(init_with(&cfg, None, true, |_| None).await.is_err());
        let ok = init_with(&cfg, None, true, |k| {
            (k == ALLOW_URL_TENANTS_ENV).then(|| "true".to_string())
        })
        .await
        .unwrap();
        assert!(ok.is_some());
    }

    #[tokio::test]
    async fn bad_key_ring_fails_startup() {
        let cfg = ServerConfig::for_testing();
        let r = init_with(&cfg, None, true, |k| {
            (k == helios_endpoints::secret::KEYS_ENV).then(|| "garbage".to_string())
        })
        .await;
        assert!(r.is_err());
    }
}
