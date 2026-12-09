//! PostgreSQL package-job coordination (`hfs_package_jobs` + the advisory
//! install lock) — the cluster side of the IG package manager.
//!
//! Runs against an existing PostgreSQL named by `HFS_TEST_PG_HOST` /
//! `HFS_TEST_PG_PORT` (user, password `postgres`), in a database of its own
//! created for this run; without those variables the tests are skipped
//! (HealthyMind CI sets them, see docs/ops/ci.md).

#![cfg(feature = "postgres")]

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use helios_persistence::backends::postgres::PostgresBackend;
use helios_persistence::core::ResourceStorage;
use helios_persistence::core::package_jobs::PackageJobRecord;
use serde_json::json;

/// A backend over a fresh database of its own. Not shared between tests:
/// each `#[tokio::test]` has its own runtime, and pooled connections die
/// with the runtime that opened them.
async fn backend(name: &str) -> Option<Arc<PostgresBackend>> {
    let host = std::env::var("HFS_TEST_PG_HOST").ok()?;
    let port: u16 = std::env::var("HFS_TEST_PG_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(5432);
    let admin = format!("postgres://postgres:postgres@{host}:{port}/postgres");
    let db = format!("hm_coord_{}_{name}", std::process::id());
    let (client, conn) = tokio_postgres::connect(&admin, tokio_postgres::NoTls)
        .await
        .expect("connect to HFS_TEST_PG_HOST");
    let driver = tokio::spawn(conn);
    for sql in [
        format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"),
        format!("CREATE DATABASE {db}"),
    ] {
        client
            .batch_execute(&sql)
            .await
            .expect("create test database");
    }
    drop(client);
    let _ = driver.await;
    let backend = PostgresBackend::from_connection_string(&format!(
        "postgres://postgres:postgres@{host}:{port}/{db}"
    ))
    .await
    .expect("backend");
    backend.init_schema().await.expect("schema");
    Some(Arc::new(backend))
}

macro_rules! coordinator_or_skip {
    ($name:expr) => {
        match backend($name).await {
            Some(b) => b
                .package_job_coordinator()
                .expect("PostgreSQL backs a package job coordinator"),
            None => {
                eprintln!("skipped: HFS_TEST_PG_HOST is not set");
                return;
            }
        }
    };
}

fn job(id: &str, status: &str, terminal: bool) -> PackageJobRecord {
    PackageJobRecord {
        id: id.into(),
        tenant: "default".into(),
        kind: "install".into(),
        status: status.into(),
        terminal,
        view: json!({"id": id, "status": status}),
        cancel_requested: false,
        owner: "instance-a".into(),
        updated_at: Utc::now(),
    }
}

#[tokio::test]
async fn jobs_round_trip_and_update_in_place() {
    let c = coordinator_or_skip!("rt");
    let id = format!("job-rt-{}", uuid::Uuid::new_v4());
    assert!(c.load_job(&id).await.unwrap().is_none());

    c.save_job(&job(&id, "running", false)).await.unwrap();
    let loaded = c.load_job(&id).await.unwrap().expect("saved");
    assert_eq!(loaded.status, "running");
    assert_eq!(loaded.kind, "install");
    assert_eq!(loaded.tenant, "default");
    assert!(!loaded.terminal);
    assert!(!loaded.cancel_requested);
    assert_eq!(loaded.view["status"], "running");

    let mut done = job(&id, "completed", true);
    done.owner = "instance-b".into();
    c.save_job(&done).await.unwrap();
    let loaded = c.load_job(&id).await.unwrap().unwrap();
    assert_eq!(loaded.status, "completed");
    assert!(loaded.terminal);
    assert_eq!(loaded.owner, "instance-b");
    assert_eq!(loaded.view["status"], "completed");
}

#[tokio::test]
async fn cancel_is_requested_only_for_running_jobs() {
    let c = coordinator_or_skip!("cancel");
    let running = format!("job-c1-{}", uuid::Uuid::new_v4());
    let finished = format!("job-c2-{}", uuid::Uuid::new_v4());
    c.save_job(&job(&running, "running", false)).await.unwrap();
    c.save_job(&job(&finished, "completed", true))
        .await
        .unwrap();

    assert!(!c.cancel_requested(&running).await.unwrap());
    assert!(c.request_cancel(&running).await.unwrap());
    assert!(c.cancel_requested(&running).await.unwrap());
    assert!(
        c.load_job(&running)
            .await
            .unwrap()
            .unwrap()
            .cancel_requested
    );
    // A later progress save keeps the request.
    c.save_job(&job(&running, "running", false)).await.unwrap();
    assert!(c.cancel_requested(&running).await.unwrap());

    assert!(
        !c.request_cancel(&finished).await.unwrap(),
        "already terminal"
    );
    assert!(!c.cancel_requested(&finished).await.unwrap());
    assert!(!c.request_cancel("no-such-job").await.unwrap());
    assert!(!c.cancel_requested("no-such-job").await.unwrap());
}

#[tokio::test]
async fn jobs_are_listed_newest_first_and_limited() {
    let c = coordinator_or_skip!("list");
    let tag = uuid::Uuid::new_v4();
    let ids: Vec<String> = (0..3).map(|i| format!("job-l{i}-{tag}")).collect();
    for id in &ids {
        c.save_job(&job(id, "queued", false)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let listed = c.list_jobs(1000).await.unwrap();
    let ours: Vec<&str> = listed
        .iter()
        .map(|j| j.id.as_str())
        .filter(|id| id.ends_with(&tag.to_string()))
        .collect();
    assert_eq!(ours, [ids[2].as_str(), ids[1].as_str(), ids[0].as_str()]);
    assert_eq!(c.list_jobs(2).await.unwrap().len(), 2);
}

#[tokio::test]
async fn the_install_lock_is_exclusive_and_released_on_drop() {
    let c = coordinator_or_skip!("lock");
    let key = 4242;
    let guard = c.lock_installs(key).await.unwrap();

    // A second holder waits while the first holds the lock.
    let c2 = Arc::clone(&c);
    let waiter = tokio::spawn(async move { c2.lock_installs(key).await.map(|_g| ()) });
    tokio::time::sleep(Duration::from_millis(300)).await;
    if waiter.is_finished() {
        let r = waiter.await.unwrap();
        panic!("the second taker must block, got {:?}", r.err());
    }

    drop(guard);
    tokio::time::timeout(Duration::from_secs(10), waiter)
        .await
        .expect("released after the guard is dropped")
        .unwrap()
        .unwrap();

    // Another key is independent.
    let a = c.lock_installs(1).await.unwrap();
    let b = tokio::time::timeout(Duration::from_secs(5), c.lock_installs(2))
        .await
        .expect("a different key does not wait")
        .unwrap();
    drop((a, b));
}

/// The search-index freshness record (`hfs_reindex_freshness`) is kept in
/// the database: a second backend over it — a restart, or another instance —
/// sees the same pending types, first seen at the same instant, and the
/// record of a rebuilt type.
#[tokio::test]
async fn reindex_freshness_survives_a_new_backend() {
    use helios_fhir::FhirVersion;
    use helios_persistence::search::ReindexOperation;
    use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};

    let Some(first) = backend("freshness").await else {
        eprintln!("skipped: HFS_TEST_PG_HOST is not set");
        return;
    };
    let host = std::env::var("HFS_TEST_PG_HOST").unwrap();
    let port = std::env::var("HFS_TEST_PG_PORT").unwrap_or_else(|_| "5432".into());
    let url = format!(
        "postgres://postgres:postgres@{host}:{port}/hm_coord_{}_freshness",
        std::process::id()
    );
    let tenant = TenantContext::new(TenantId::new("fresh"), TenantPermissions::full_access());

    // The raw store: absent, then replaced whole.
    let store = first
        .reindex_freshness_store()
        .expect("PostgreSQL keeps it");
    assert!(store.load_freshness("other").await.unwrap().is_none());
    store
        .save_freshness("other", &json!({"v": 1, "n": 1}))
        .await
        .unwrap();
    store
        .save_freshness("other", &json!({"v": 1, "n": 2}))
        .await
        .unwrap();

    for (resource_type, resource) in [
        ("Patient", json!({"resourceType": "Patient", "id": "p1"})),
        (
            "Observation",
            json!({"resourceType": "Observation", "id": "o1", "status": "final", "code": {"text": "x"}}),
        ),
        (
            "SearchParameter",
            json!({"resourceType": "SearchParameter", "id": "pat-g", "url": "http://acme.org/SearchParameter/pat-g",
            "name": "g", "status": "active", "code": "g", "base": ["Patient"], "type": "token", "expression": "Patient.gender", "description": "g"}),
        ),
        (
            "SearchParameter",
            json!({"resourceType": "SearchParameter", "id": "obs-s", "url": "http://acme.org/SearchParameter/obs-s",
            "name": "s", "status": "active", "code": "s", "base": ["Observation"], "type": "token", "expression": "Observation.status", "description": "s"}),
        ),
    ] {
        first
            .create(&tenant, resource_type, resource, FhirVersion::default())
            .await
            .expect("seed");
    }
    let op = ReindexOperation::new(first.clone(), first.tenant_registries().clone())
        .with_freshness_store(first.reindex_freshness_store());
    let pending = op.freshness().pending(&tenant).await.unwrap();
    assert_eq!(pending.type_names(), ["Observation", "Patient"]);
    let since = pending.since.expect("since");
    // Patient rebuilt under the current parameters.
    let snapshot = op.freshness().snapshot("fresh").unwrap();
    op.freshness()
        .mark_indexed(
            "fresh",
            Some(&["Patient".to_string()]),
            snapshot,
            Utc::now(),
        )
        .await
        .unwrap();

    let second = Arc::new(
        PostgresBackend::from_connection_string(&url)
            .await
            .expect("second backend"),
    );
    // As `hfs` starts: the schema step loads the stored SearchParameters.
    second.init_schema().await.expect("schema");
    let store = second.reindex_freshness_store().unwrap();
    assert_eq!(
        store.load_freshness("other").await.unwrap(),
        Some(json!({"v": 1, "n": 2}))
    );
    let op = ReindexOperation::new(second.clone(), second.tenant_registries().clone())
        .with_freshness_store(second.reindex_freshness_store());
    let pending = op.freshness().pending(&tenant).await.unwrap();
    assert_eq!(pending.type_names(), ["Observation"]);
    assert_eq!(pending.since, Some(since));
    assert_eq!(pending.resources, 1);
}

/// Index revisions on PostgreSQL: schema init records every revision for a
/// database without resources and keeps that record; a database an older
/// build left with data (no record) gets none, so a tenant without a
/// freshness record has every type with data pending, reason `upgrade`.
#[tokio::test]
async fn index_revisions_follow_the_data_the_database_held_at_startup() {
    use helios_fhir::FhirVersion;
    use helios_persistence::core::reindex_freshness::{
        INDEX_REVISIONS, INDEX_REVISIONS_KEY, recorded_revisions,
    };
    use helios_persistence::search::{ReindexOperation, SpChangeKind};
    use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};

    let Some(first) = backend("revisions").await else {
        eprintln!("skipped: HFS_TEST_PG_HOST is not set");
        return;
    };
    let host = std::env::var("HFS_TEST_PG_HOST").unwrap();
    let port = std::env::var("HFS_TEST_PG_PORT").unwrap_or_else(|_| "5432".into());
    let url = format!(
        "postgres://postgres:postgres@{host}:{port}/hm_coord_{}_revisions",
        std::process::id()
    );
    let all: Vec<String> = INDEX_REVISIONS.iter().map(|r| r.id.to_string()).collect();
    let store = first.reindex_freshness_store().unwrap();
    let doc = store.load_freshness(INDEX_REVISIONS_KEY).await.unwrap();
    assert_eq!(recorded_revisions(doc.as_ref()), Some(all.clone()));

    let tenant = TenantContext::new(TenantId::new("rev"), TenantPermissions::full_access());
    first
        .create(
            &tenant,
            "Patient",
            json!({"resourceType": "Patient", "id": "p1"}),
            FhirVersion::default(),
        )
        .await
        .expect("seed");
    // Written by this build: nothing pending.
    let op = ReindexOperation::new(first.clone(), first.tenant_registries().clone())
        .with_freshness_store(first.reindex_freshness_store());
    assert!(op.freshness().pending(&tenant).await.unwrap().is_empty());

    // As an older build left it: no record of revisions, no tenant record.
    store
        .save_freshness(INDEX_REVISIONS_KEY, &json!({}))
        .await
        .unwrap();
    store.save_freshness("rev", &json!(null)).await.unwrap();
    let second = Arc::new(
        PostgresBackend::from_connection_string(&url)
            .await
            .expect("second backend"),
    );
    second.init_schema().await.expect("schema");
    let doc = second
        .reindex_freshness_store()
        .unwrap()
        .load_freshness(INDEX_REVISIONS_KEY)
        .await
        .unwrap();
    assert_eq!(recorded_revisions(doc.as_ref()), Some(Vec::new()));
    let op = ReindexOperation::new(second.clone(), second.tenant_registries().clone())
        .with_freshness_store(second.reindex_freshness_store());
    let pending = op.freshness().pending(&tenant).await.unwrap();
    assert_eq!(pending.type_names(), ["Patient"]);
    assert!(
        pending
            .changes
            .iter()
            .all(|c| c.kind == SpChangeKind::Upgrade),
        "{:?}",
        pending.changes
    );
}

/// `$reindex` job records in `hfs_reindex_jobs`: stored per tenant, listed
/// newest first, unfinished ones found for interruption, pruned; and the
/// driver's own record of a run survives a new process.
#[tokio::test]
async fn reindex_job_records_round_trip_and_survive_a_new_driver() {
    use helios_persistence::search::{ReindexOperation, ReindexRequest};
    use helios_persistence::tenant::{TenantContext, TenantId, TenantPermissions};

    let Some(b) = backend("reindexjobs").await else {
        eprintln!("skipped: HFS_TEST_PG_HOST is not set");
        return;
    };
    let store = b
        .reindex_job_store()
        .expect("PostgreSQL keeps reindex jobs");
    for (id, tenant, at, status) in [
        ("a", "t1", "2026-01-01T00:00:00Z", "completed"),
        ("b", "t1", "2026-01-02T00:00:00Z", "inprogress"),
        ("c", "t2", "2026-01-03T00:00:00Z", "queued"),
    ] {
        store
            .save_reindex_job(tenant, id, status, at, &json!({"job_id": id}))
            .await
            .unwrap();
    }
    // In place: a second save of `a` replaces it.
    store
        .save_reindex_job(
            "t1",
            "a",
            "completed",
            "2026-01-01T00:00:00Z",
            &json!({"job_id": "a", "v": 2}),
        )
        .await
        .unwrap();
    let ids = |jobs: Vec<helios_persistence::core::StoredReindexJob>| {
        jobs.into_iter().map(|j| j.job_id).collect::<Vec<_>>()
    };
    assert_eq!(
        ids(store.list_reindex_jobs("t1", 10).await.unwrap()),
        ["b", "a"]
    );
    let a = store.load_reindex_job("t1", "a").await.unwrap().unwrap();
    assert_eq!(a.document["v"], 2);
    assert!(
        chrono::DateTime::parse_from_rfc3339(&a.updated_at).is_ok(),
        "{}",
        a.updated_at
    );
    assert!(store.load_reindex_job("t2", "a").await.unwrap().is_none());
    let mut unfinished = ids(store.unfinished_reindex_jobs().await.unwrap());
    unfinished.sort();
    assert_eq!(unfinished, ["b", "c"]);
    store.prune_reindex_jobs("t1", 1).await.unwrap();
    assert_eq!(ids(store.list_reindex_jobs("t1", 10).await.unwrap()), ["b"]);
    assert_eq!(ids(store.list_reindex_jobs("t2", 10).await.unwrap()), ["c"]);

    // The driver over PostgreSQL records a real run.
    let tenant = TenantContext::new(TenantId::new("t3"), TenantPermissions::full_access());
    b.create(
        &tenant,
        "Patient",
        json!({"resourceType": "Patient", "id": "p1"}),
        helios_fhir::FhirVersion::default(),
    )
    .await
    .unwrap();
    let op = ReindexOperation::new(b.clone(), b.tenant_registries().clone())
        .with_job_store(b.reindex_job_store());
    let id = op
        .start(
            tenant.clone(),
            ReindexRequest::default(),
            Some("ada".into()),
        )
        .await
        .unwrap();
    let mut done = false;
    for _ in 0..500 {
        tokio::time::sleep(Duration::from_millis(20)).await;
        if store
            .load_reindex_job("t3", &id)
            .await
            .unwrap()
            .is_some_and(|r| r.document["status"] == "completed")
        {
            done = true;
            break;
        }
    }
    assert!(done, "the run's final record was written");
    let later = ReindexOperation::new(b.clone(), b.tenant_registries().clone())
        .with_job_store(b.reindex_job_store());
    let jobs = later.list_jobs_for_tenant("t3", 10).await;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].job_status(), "succeeded");
    assert_eq!(jobs[0].started_by.as_deref(), Some("ada"));
    assert_eq!(jobs[0].types.len(), 1);
}
