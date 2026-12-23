//! The endpoint data lifecycle in the manager console (`manager::lifecycle`):
//! the delete dialog (purge or keep, shared-tenant guard, typed name), the
//! overview's leftover-data note and its purge, the duplicate dialog's
//! target-tenant notice (purge and continue, another name) and its
//! free-name suggestion.
//!
//! The backend here is a fake over a memory endpoint store with tenant
//! counts in a map: the rules themselves (and real storage) are covered by
//! `helios-rest`'s admin endpoint suite; this checks what the console makes
//! of the backend's answers.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use helios_endpoints::store::EndpointRevision;
use helios_endpoints::sync::DuplicateRequest;
use helios_endpoints::{
    Actor, Endpoint, EndpointName, EndpointRegistry, EndpointSpec, EndpointStatus, EndpointStore,
    FhirRelease, MemoryEndpointStore,
};
use helios_ui::manager::{
    BackendError, DeleteOutcome, DuplicateOutcome, EndpointRouting, LeftoverData, ManagerBackend,
    ManagerRuntime, SecretChanges, StoreBackend, TenantUsage, set_manager, sorted_counts,
};
use http_body_util::BodyExt;
use tokio::sync::{Mutex, MutexGuard};
use tower::ServiceExt;

static LOCK: Mutex<()> = Mutex::const_new(());

/// Tenant counts plus a memory endpoint store.
struct DataBackend {
    store: Arc<dyn EndpointStore>,
    inner: StoreBackend,
    data: StdMutex<BTreeMap<String, BTreeMap<String, u64>>>,
    /// Endpoints (name) treated as also living on a tenant (tenant → names).
    sharers: StdMutex<BTreeMap<String, Vec<String>>>,
    purges: StdMutex<Vec<String>>,
    /// Sync job names touching each endpoint.
    jobs: StdMutex<BTreeMap<String, Vec<String>>>,
    duplicates: StdMutex<Vec<DuplicateRequest>>,
}

impl DataBackend {
    fn total(&self, tenant: &str) -> u64 {
        self.data
            .lock()
            .unwrap()
            .get(tenant)
            .map(|m| m.values().sum())
            .unwrap_or(0)
    }

    fn put(&self, tenant: &str, ty: &str, n: u64) {
        self.data
            .lock()
            .unwrap()
            .entry(tenant.into())
            .or_default()
            .insert(ty.into(), n);
    }

    fn purge(&self, tenant: &str) -> u64 {
        let n = self.total(tenant);
        self.data.lock().unwrap().remove(tenant);
        self.purges.lock().unwrap().push(tenant.into());
        n
    }

    async fn deleted_on(&self, tenant: &str) -> Vec<String> {
        self.store
            .list(true)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.spec.status == EndpointStatus::Deleted && e.tenant_id() == tenant)
            .map(|e| e.name().to_string())
            .collect()
    }

    async fn live_on(&self, tenant: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .store
            .list(false)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.tenant_id() == tenant)
            .map(|e| e.name().to_string())
            .collect();
        v.extend(
            self.sharers
                .lock()
                .unwrap()
                .get(tenant)
                .cloned()
                .unwrap_or_default(),
        );
        v
    }
}

#[async_trait]
impl ManagerBackend for DataBackend {
    async fn list(&self) -> Result<Vec<Endpoint>, BackendError> {
        self.inner.list().await
    }
    async fn get(&self, name: &str) -> Result<Option<Endpoint>, BackendError> {
        self.inner.get(name).await
    }
    async fn create(
        &self,
        spec: EndpointSpec,
        secrets: SecretChanges,
        actor: &Actor,
    ) -> Result<Endpoint, BackendError> {
        self.inner.create(spec, secrets, actor).await
    }
    async fn update(
        &self,
        name: &str,
        expected_revision: u64,
        spec: EndpointSpec,
        secrets: SecretChanges,
        actor: &Actor,
    ) -> Result<Endpoint, BackendError> {
        self.inner
            .update(name, expected_revision, spec, secrets, actor)
            .await
    }
    async fn set_status(
        &self,
        name: &str,
        expected_revision: u64,
        status: EndpointStatus,
        actor: &Actor,
    ) -> Result<Endpoint, BackendError> {
        self.inner
            .set_status(name, expected_revision, status, actor)
            .await
    }
    async fn history(&self, name: &str) -> Result<Vec<EndpointRevision>, BackendError> {
        self.inner.history(name).await
    }

    async fn tenant_usage(&self, name: &str) -> Result<TenantUsage, BackendError> {
        let e = self.inner.get(name).await?.ok_or(BackendError::NotFound)?;
        let tenant = e.tenant_id().to_string();
        let counts = self
            .data
            .lock()
            .unwrap()
            .get(&tenant)
            .cloned()
            .unwrap_or_default();
        let sync_jobs = self
            .jobs
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .unwrap_or_default();
        Ok(TenantUsage {
            total: Some(counts.values().sum()),
            by_type: sorted_counts(&counts),
            last_write: None,
            sync_jobs,
            shared_with: self
                .live_on(&tenant)
                .await
                .into_iter()
                .filter(|n| n != name)
                .collect(),
            tenant,
        })
    }

    async fn delete(
        &self,
        name: &str,
        expected_revision: u64,
        purge: bool,
        actor: &Actor,
    ) -> Result<DeleteOutcome, BackendError> {
        let u = self.tenant_usage(name).await?;
        if purge && !u.purge_allowed() {
            return Err(BackendError::Forbidden("shared".into()));
        }
        let removed = purge.then(|| self.purge(&u.tenant));
        self.inner
            .set_status(name, expected_revision, EndpointStatus::Deleted, actor)
            .await?;
        let sync_jobs_removed = self
            .jobs
            .lock()
            .unwrap()
            .remove(name)
            .map_or(0, |v| v.len());
        Ok(DeleteOutcome {
            tenant: u.tenant,
            removed,
            sync_jobs_removed,
        })
    }

    async fn tenant_free(&self, name: &str) -> bool {
        self.live_on(name).await.is_empty() && self.total(name) == 0
    }

    async fn leftover_data(&self) -> Vec<LeftoverData> {
        let mut out = Vec::new();
        let tenants: BTreeSet<String> = self.data.lock().unwrap().keys().cloned().collect();
        for t in tenants {
            let gone = self.deleted_on(&t).await;
            if gone.is_empty() || !self.live_on(&t).await.is_empty() || self.total(&t) == 0 {
                continue;
            }
            let counts = self.data.lock().unwrap().get(&t).cloned().unwrap();
            out.push(LeftoverData {
                total: counts.values().sum(),
                by_type: sorted_counts(&counts),
                tenant: t,
                endpoints: gone,
                deleted_at: chrono::Utc::now(),
            });
        }
        out
    }

    async fn purge_leftover(&self, tenant: &str, _actor: &Actor) -> Result<u64, BackendError> {
        if !self.live_on(tenant).await.is_empty() {
            return Err(BackendError::Forbidden("in use".into()));
        }
        Ok(self.purge(tenant))
    }

    async fn duplicate_with(
        &self,
        _source: &str,
        request: DuplicateRequest,
        purge_leftover: bool,
        actor: &Actor,
    ) -> Result<DuplicateOutcome, BackendError> {
        let tenant = request.name.clone();
        if let Some(by) = self.live_on(&tenant).await.into_iter().next() {
            return Err(BackendError::Duplicate {
                field: "storage.tenantId".into(),
                value: tenant,
                by,
            });
        }
        let total = self.total(&tenant);
        if total > 0 {
            let gone = self.deleted_on(&tenant).await;
            if !(purge_leftover && !gone.is_empty()) {
                return Err(BackendError::TenantHoldsData {
                    tenant,
                    resources: total,
                    deleted_endpoints: gone,
                });
            }
            self.purge(&tenant);
        }
        let mut spec = EndpointSpec::named(
            EndpointName::parse(&request.name).map_err(|_| BackendError::NotFound)?,
            request.name.clone(),
        );
        // As the sync duplicate: no code, the store derives one (a fresh
        // `{name}-N` when a deleted endpoint retired the name's code).
        spec.code = None;
        self.inner.create(spec, SecretChanges::new(), actor).await?;
        self.duplicates.lock().unwrap().push(request.clone());
        Ok(DuplicateOutcome {
            endpoint: request.name,
            job_id: Some("job-1".into()),
        })
    }
}

struct Fixture {
    app: Router,
    backend: Arc<DataBackend>,
    _guard: MutexGuard<'static, ()>,
}

async fn fixture() -> Fixture {
    let guard = LOCK.lock().await;
    let store: Arc<dyn EndpointStore> = Arc::new(MemoryEndpointStore::new());
    store
        .create(
            EndpointSpec::default_endpoint("default", FhirRelease::R4),
            &Actor::bootstrap(),
        )
        .await
        .unwrap();
    for name in ["twcore", "lab"] {
        let spec = EndpointSpec::named(EndpointName::parse(name).unwrap(), name.to_uppercase());
        store.create(spec, &Actor::bootstrap()).await.unwrap();
    }
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let backend = Arc::new(DataBackend {
        store: store.clone(),
        inner: StoreBackend::new(store.clone()).with_registry(registry.clone()),
        data: Default::default(),
        sharers: Default::default(),
        purges: Default::default(),
        jobs: Default::default(),
        duplicates: Default::default(),
    });
    backend.put("twcore", "StructureDefinition", 3021);
    backend.put("twcore", "ValueSet", 1204);
    backend.put("twcore", "Patient", 7);
    set_manager(
        ManagerRuntime::new(backend.clone(), registry).with_routing(EndpointRouting::TenantHeader),
    );
    let app = helios_ui::mount_with_conformance_source(
        Router::new(),
        "9.9.9",
        Some(std::path::PathBuf::from("../../data")),
        helios_ui::NlSearch::default(),
        None,
        None,
        "default".to_string(),
        Arc::new(helios_ui::StaticConformanceSource::from_data_dir(
            std::path::Path::new("../../data"),
        )),
        helios_fhir::FhirVersion::R4,
        None,
        "http://localhost:8080/fhir".to_string(),
        None,
    );
    Fixture {
        app,
        backend,
        _guard: guard,
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

async fn get(app: &Router, uri: &str) -> (StatusCode, String) {
    let (s, _, b) = send(app, Request::get(uri).body(Body::empty()).unwrap()).await;
    (s, b)
}

async fn post(app: &Router, uri: &str, form: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    send(
        app,
        Request::post(uri)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.to_string()))
            .unwrap(),
    )
    .await
}

/// The `<input name=… value=…>` tag (radio cards carry no id).
fn input_value<'a>(html: &'a str, name: &str, value: &str) -> &'a str {
    let at = html
        .find(&format!(r#"name="{name}" value="{value}""#))
        .unwrap_or_else(|| panic!("no {name}={value}"));
    let start = html[..at].rfind('<').unwrap();
    let end = at + html[at..].find('>').unwrap();
    &html[start..=end]
}

fn input<'a>(html: &'a str, id: &str) -> &'a str {
    let at = html
        .find(&format!(r#"id="{id}""#))
        .unwrap_or_else(|| panic!("no #{id}"));
    let start = html[..at].rfind('<').unwrap();
    let end = at + html[at..].find('>').unwrap();
    &html[start..=end]
}

#[tokio::test]
async fn the_danger_zone_opens_the_delete_dialog() {
    let f = fixture().await;
    let (s, html) = get(&f.app, "/ui/e/twcore/config").await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        html.contains(r#"href="/ui/e/twcore/delete" hx-boost="false" data-dialog-href"#),
        "danger zone links the dialog"
    );
}

#[tokio::test]
async fn the_dialog_shows_the_tenant_and_defaults_to_keep() {
    let f = fixture().await;
    let (s, html) = get(&f.app, "/ui/e/twcore/delete").await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("<html"), "a full page without HX-Request");
    assert!(html.contains("Data in tenant twcore"));
    assert!(html.contains(r#"data-tenant-total="4232""#), "{html}");
    assert!(html.contains("4,232 resources in 3 resource types"));
    assert!(html.contains("StructureDefinition") && html.contains("3,021"));
    // Purge is offered, never preselected: the irreversible choice is
    // always explicit (G2-19).
    let purge = input(&html, "f-data-purge");
    assert!(
        !purge.contains("checked") && !purge.contains("disabled"),
        "{purge}"
    );
    assert!(input(&html, "f-data-keep").contains("checked"));
    assert!(html.contains(r#"data-typed-confirm="twcore""#));
    assert!(html.contains("Delete endpoint and its data"));
    assert!(html.contains("Delete endpoint, keep data"));

    // The modal's fragment.
    let (s, _, frag) = send(
        &f.app,
        Request::get("/ui/e/twcore/delete")
            .header("HX-Request", "true")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(!frag.contains("<html"), "fragment only");
    assert!(frag.contains(r#"id="ep-delete-title""#));

    // zh-Hant.
    let (_, _, zh) = send(
        &f.app,
        Request::get("/ui/e/twcore/delete")
            .header(header::COOKIE, "hfs_lang=zh-Hant")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(zh.contains("刪除端點及其資料") && zh.contains("刪除端點，保留資料"));

    // The default endpoint is never deleted.
    let (s, _) = get(&f.app, "/ui/e/default/delete").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn delete_with_data_purges_and_says_how_much() {
    let f = fixture().await;
    let (s, h, _) = post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=purge&confirm=wrong",
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(h.get(header::LOCATION).is_none());
    assert_eq!(f.backend.total("twcore"), 4232, "nothing happened");

    let (s, h, _) = post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=purge&confirm=twcore",
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = h[header::LOCATION].to_str().unwrap().to_string();
    assert_eq!(to, "/ui?deleted=twcore&tenant=twcore&purged=4232");
    assert_eq!(f.backend.total("twcore"), 0);
    let (_, html) = get(&f.app, &to).await;
    assert!(
        html.contains("Endpoint twcore was deleted together with its data: 4,232 resources removed from tenant twcore."),
        "{html}"
    );
    assert!(!html.contains("leftover-note"), "nothing left over");
}

#[tokio::test]
async fn delete_keeping_data_leaves_a_leftover_note_that_can_be_purged() {
    let f = fixture().await;
    let (s, h, _) = post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=keep&confirm=twcore",
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = h[header::LOCATION].to_str().unwrap().to_string();
    assert_eq!(to, "/ui?deleted=twcore&tenant=twcore");
    assert_eq!(f.backend.total("twcore"), 4232, "kept");

    let (_, html) = get(&f.app, &to).await;
    assert!(html.contains("its stored FHIR data was kept in tenant twcore"));
    assert!(html.contains("Leftover data"));
    assert!(
        html.contains("Tenant twcore still holds 4,232 resources from deleted endpoint twcore.")
    );
    assert!(html.contains(r#"action="/ui/leftover/twcore/purge""#));

    // Purge from the note.
    let (s, _, _) = post(&f.app, "/ui/leftover/twcore/purge", "confirm=other").await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, h, _) = post(&f.app, "/ui/leftover/twcore/purge", "confirm=twcore").await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let to = h[header::LOCATION].to_str().unwrap().to_string();
    assert_eq!(to, "/ui?leftover_purged=twcore&count=4232");
    assert_eq!(f.backend.total("twcore"), 0);
    let (_, html) = get(&f.app, &to).await;
    assert!(html.contains("Leftover data of tenant twcore purged: 4,232 resources removed."));
    assert!(!html.contains("leftover-note"));
}

#[tokio::test]
async fn a_shared_tenant_can_only_be_kept() {
    let f = fixture().await;
    f.backend
        .sharers
        .lock()
        .unwrap()
        .insert("twcore".into(), vec!["mirror".into()]);
    let (_, html) = get(&f.app, "/ui/e/twcore/delete").await;
    let purge = input(&html, "f-data-purge");
    assert!(
        purge.contains("disabled") && !purge.contains("checked"),
        "{purge}"
    );
    assert!(input(&html, "f-data-keep").contains("checked"));
    assert!(html.contains("Not available: tenant is also used by endpoint mirror."));

    // A forged purge is refused and changes nothing.
    let (s, _, html) = post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=purge&confirm=twcore",
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains(r#"id="f-data-err""#));
    assert_eq!(f.backend.total("twcore"), 4232);
    assert!(f.backend.purges.lock().unwrap().is_empty());
    assert!(
        f.backend.get("twcore").await.unwrap().is_some(),
        "still live"
    );
}

#[tokio::test]
async fn duplicate_onto_leftover_data_offers_purge_and_continue() {
    let f = fixture().await;
    // Delete twcore keeping its data, then duplicate lab under that name.
    post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=keep&confirm=twcore",
    )
    .await;
    let form = "name=twcore&display_name=Again&duplicate_data=current&duplicate_packages=on";
    let (s, _, html) = post(&f.app, "/ui/e/lab/duplicate", form).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        html.contains("Tenant twcore still holds 4,232 resources from deleted endpoint twcore. Purge that leftover data and continue, or pick another name."),
        "{html}"
    );
    for raw in ["postgres", "internal error", "storage copy failed"] {
        assert!(!html.contains(raw), "raw error text: {raw}");
    }
    assert!(html.contains(r#"name="purge_leftover" value="1""#));
    assert!(
        html.contains(r#"data-fill-value="twcore-2""#),
        "another name offered"
    );
    // The form keeps what was chosen.
    assert!(input_value(&html, "duplicate_data", "current").contains("checked"));
    assert!(input(&html, "f-duplicate_packages").contains("checked"));
    assert!(!input(&html, "f-duplicate_auth").contains("checked"));
    assert!(f.backend.duplicates.lock().unwrap().is_empty());

    // Purge and continue.
    let (s, h, _) = post(
        &f.app,
        "/ui/e/lab/duplicate",
        &format!("{form}&purge_leftover=1"),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    assert_eq!(h[header::LOCATION], "/ui/e/twcore?created=1");
    assert_eq!(f.backend.total("twcore"), 0);
    assert_eq!(f.backend.duplicates.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn duplicate_refuses_a_tenant_in_use_and_data_of_no_endpoint() {
    let f = fixture().await;
    f.backend
        .sharers
        .lock()
        .unwrap()
        .insert("busy".into(), vec!["holder".into()]);
    let (s, _, html) = post(&f.app, "/ui/e/lab/duplicate", "name=busy&display_name=B").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("Tenant busy is in use by endpoint holder. Pick another name."));

    f.backend.put("legacy", "Patient", 2);
    let (s, _, html) = post(
        &f.app,
        "/ui/e/lab/duplicate",
        "name=legacy&display_name=L&purge_leftover=1",
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(html.contains("Tenant legacy already holds 2 resources that belong to no endpoint."));
    assert!(
        !html.contains(r#"name="purge_leftover""#),
        "no purge offered"
    );
    assert_eq!(f.backend.total("legacy"), 2);
}

#[tokio::test]
async fn the_suggested_name_skips_tenants_that_hold_data() {
    let f = fixture().await;
    let (_, html) = get(&f.app, "/ui/e/lab/duplicate").await;
    assert!(input(&html, "f-name").contains(r#"value="lab-copy""#));
    f.backend.put("lab-copy", "Patient", 1);
    f.backend
        .sharers
        .lock()
        .unwrap()
        .insert("lab-copy-2".into(), vec!["x".into()]);
    let (_, html) = get(&f.app, "/ui/e/lab/duplicate").await;
    assert!(
        input(&html, "f-name").contains(r#"value="lab-copy-3""#),
        "{}",
        input(&html, "f-name")
    );
    // The default endpoint's copies too.
    f.backend.put("default-copy", "ValueSet", 9);
    let (_, html) = get(&f.app, "/ui/e/default/duplicate").await;
    assert!(input(&html, "f-name").contains(r#"value="default-copy-2""#));
}

#[tokio::test]
async fn the_dialog_says_which_sync_jobs_go_with_the_endpoint() {
    let f = fixture().await;
    let (_, html) = get(&f.app, "/ui/e/twcore/delete").await;
    assert!(!html.contains("data-sync-jobs"), "none: no notice");
    f.backend.jobs.lock().unwrap().insert(
        "twcore".into(),
        vec!["duplicate default -> twcore".into(), "twcore to lab".into()],
    );
    let (_, html) = get(&f.app, "/ui/e/twcore/delete").await;
    assert!(html.contains(r#"data-sync-jobs="2""#), "{html}");
    assert!(
        html.contains(
            "2 sync jobs that use this endpoint will be removed: duplicate default -&#62; twcore, twcore to lab"
        ),
        "{html}"
    );
    post(
        &f.app,
        "/ui/e/twcore/delete",
        "revision=1&data=keep&confirm=twcore",
    )
    .await;
    assert!(f.backend.jobs.lock().unwrap().get("twcore").is_none());
}
