//! Job lifecycle scenarios, run against the memory store + memory queue
//! (`tests/lifecycle.rs`) and against PostgreSQL (`tests/pg_scan.rs`).
//! Each scenario uses its own endpoint, so scenarios can share a database.

use std::sync::Arc;
use std::time::{Duration, Instant};

use helios_persistence::core::{ClusterJobStore, JobKind, WorkerId};
use helios_validation_scan::{
    FailureFilter, IssueCount, ScanError, ScanRequest, ScanSpec, ScanState, ScanStore,
    ScanStoreError,
};

use super::{FakeEngine, service};

/// The counts of `seed(tenant, 25, 7)`.
pub fn assert_seed_counts(c: &helios_validation_scan::ScanCounters) {
    assert_eq!(c.planned, 32);
    assert_eq!(c.scanned, 32);
    assert_eq!(c.invalid, 8);
    assert_eq!(c.valid, 24);
    assert_eq!(c.warnings_only, 3);
    assert_eq!(c.by_type["Patient"].scanned, 25);
    assert_eq!(c.by_type["Patient"].invalid, 5);
    assert_eq!(c.by_type["Patient"].warnings_only, 3);
    assert_eq!(c.by_type["Observation"].planned, 7);
    assert_eq!(c.by_type["Observation"].invalid, 3);
    let k = IssueCount::key("error", "structure", "Patient.bad");
    assert_eq!((c.issues[&k].count, c.issues[&k].resources), (5, 5));
    let k = IssueCount::key("error", "code-invalid", "Observation.code");
    assert_eq!(c.issues[&k].count, 3);
    let k = IssueCount::key("warning", "invalid", "Patient");
    assert_eq!(c.issues[&k].count, 4);
    assert_eq!(c.issues.len(), 5);
}

async fn drain(s: &helios_validation_scan::ScanService, w: &WorkerId) {
    while s.work_next(w).await.unwrap() {}
}

/// Start → completed with exact counts; failure list, filters, exports.
pub async fn full_run(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("full", 25, 7);
    let s = service(store, cluster, engine.clone(), &["full"], "i1");
    let scan = s
        .start("full", ScanSpec::default(), Some("alice"))
        .await
        .unwrap();
    assert_eq!(scan.state, ScanState::Queued);
    assert_eq!(scan.settings["mode"], "enforce");
    assert_eq!(scan.created_by.as_deref(), Some("alice"));
    // One active scan per endpoint.
    assert!(matches!(
        s.start("full", ScanSpec::default(), None).await,
        Err(ScanError::Conflict(_))
    ));
    assert_eq!(s.live_count().await, 1);
    drain(&s, &WorkerId::new("w1")).await;
    let done = s.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed, "{:?}", done.error);
    assert!(done.finished_at.is_some());
    assert_seed_counts(&done.counters);
    assert_eq!(done.counters.percent(), Some(100));
    assert!(!done.safe_for_enforce());
    assert_eq!(done.counters.failures_recorded, 8);
    // 3 Patient pages (25 / 10), 1 Observation page.
    assert_eq!(engine.pages.lock().unwrap()["Patient"], 3);

    let all = s
        .failures("full", &scan.id, &FailureFilter::default(), 0, 100)
        .await
        .unwrap();
    assert_eq!(all.total, 8);
    assert_eq!(all.items[0].resource_type, "Observation");
    assert_eq!(all.items[0].issues.len(), 2);
    assert_eq!(all.items[0].version_id.as_deref(), Some("1"));
    let patients = s
        .failures(
            "full",
            &scan.id,
            &FailureFilter {
                resource_type: Some("Patient".into()),
                code: Some("code-invalid".into()),
            },
            0,
            2,
        )
        .await
        .unwrap();
    assert_eq!((patients.total, patients.items.len()), (5, 2));
    assert!(
        s.failures("other", &scan.id, &FailureFilter::default(), 0, 10)
            .await
            .is_err()
    );
    let rows = s
        .all_failures("full", &scan.id, &FailureFilter::default())
        .await
        .unwrap();
    assert_eq!(rows.len(), 8);
    let csv = helios_validation_scan::export::csv(&rows);
    // 8 × 2 errors, plus the warning of Patient p000.
    assert_eq!(csv.lines().count(), 1 + 17);
    assert_eq!(
        helios_validation_scan::export::ndjson(&rows)
            .lines()
            .count(),
        8
    );
    assert_eq!(s.last_completed("full").await.unwrap().unwrap().id, scan.id);
    // A completed scan cannot be paused, resumed or cancelled.
    assert!(matches!(
        s.pause("full", &scan.id).await,
        Err(ScanError::Conflict(_))
    ));
    assert!(matches!(
        s.resume("full", &scan.id).await,
        Err(ScanError::Conflict(_))
    ));
    assert_eq!(s.live_count().await, 0);

    // A type subset.
    let sub = s
        .start(
            "full",
            ScanSpec {
                resource_types: vec!["Observation".into()],
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    drain(&s, &WorkerId::new("w1")).await;
    let sub = s.get(&sub.id).await.unwrap();
    assert_eq!(sub.counters.planned, 7);
    assert_eq!(sub.counters.invalid, 3);
    assert!(!sub.counters.by_type.contains_key("Patient"));
}

/// Pause while running → paused at the page boundary → resume → the same
/// totals as an uninterrupted scan; a pause of a queued scan is immediate.
pub async fn pause_resume(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("pause", 25, 7);
    // Pages: Observation(1) then Patient(3); pause after the 2nd.
    *engine.act_at_page.lock().unwrap() = Some((2, ScanRequest::Pause));
    let s = service(store, cluster, engine.clone(), &["pause"], "i1");
    let scan = s.start("pause", ScanSpec::default(), None).await.unwrap();
    drain(&s, &WorkerId::new("w1")).await;
    let p = s.get(&scan.id).await.unwrap();
    assert_eq!(p.state, ScanState::Paused);
    assert_eq!(p.counters.scanned, 17, "7 Observations + one Patient page");
    assert_eq!(p.cursor.type_index, 1);
    assert!(p.cursor.after.is_some());
    assert!(p.finished_at.is_none());
    assert_eq!(s.live_count().await, 0);
    // Paused holds the endpoint's slot.
    assert!(matches!(
        s.start("pause", ScanSpec::default(), None).await,
        Err(ScanError::Conflict(_))
    ));
    // Nothing to claim while paused.
    assert!(!s.work_next(&WorkerId::new("w1")).await.unwrap());

    let r = s.resume("pause", &scan.id).await.unwrap();
    assert_eq!(r.state, ScanState::Queued);
    // Pause it again before a worker takes it: immediate.
    let q = s.pause("pause", &scan.id).await.unwrap();
    assert_eq!(q.state, ScanState::Paused);
    assert!(!s.work_next(&WorkerId::new("w1")).await.unwrap());
    s.resume("pause", &scan.id).await.unwrap();
    drain(&s, &WorkerId::new("w2")).await;
    let done = s.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed);
    assert_seed_counts(&done.counters);
    assert_eq!(done.counters.failures_recorded, 8);
    // Observation read once, Patient 3 pages in all (1 before, 2 after).
    let pages = engine.pages.lock().unwrap().clone();
    assert_eq!((pages["Observation"], pages["Patient"]), (1, 3));
}

/// Cancel while running keeps the partial counts; cancel of a paused scan;
/// a cancelled scan cannot be resumed and frees the slot.
pub async fn cancel(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("cancel", 25, 7);
    *engine.act_at_page.lock().unwrap() = Some((1, ScanRequest::Cancel));
    let s = service(store, cluster, engine.clone(), &["cancel"], "i1");
    let scan = s.start("cancel", ScanSpec::default(), None).await.unwrap();
    drain(&s, &WorkerId::new("w1")).await;
    let c = s.get(&scan.id).await.unwrap();
    assert_eq!(c.state, ScanState::Cancelled);
    assert_eq!(c.counters.scanned, 7);
    assert!(c.finished_at.is_some());
    assert!(matches!(
        s.resume("cancel", &scan.id).await,
        Err(ScanError::Conflict(_))
    ));
    // Cancel a paused scan.
    *engine.act_at_page.lock().unwrap() = None;
    let second = s.start("cancel", ScanSpec::default(), None).await.unwrap();
    s.pause("cancel", &second.id).await.unwrap();
    let x = s.cancel("cancel", &second.id).await.unwrap();
    assert_eq!(x.state, ScanState::Cancelled);
    assert_eq!(x.counters.scanned, 0);
    // Cancel of a queued scan: its job is gone too.
    let third = s.start("cancel", ScanSpec::default(), None).await.unwrap();
    s.cancel("cancel", &third.id).await.unwrap();
    assert!(!s.work_next(&WorkerId::new("w1")).await.unwrap());
    assert_eq!(s.get(&third.id).await.unwrap().state, ScanState::Cancelled);
}

/// A worker dies mid-scan (its lease is never renewed); another instance
/// reclaims the job after the lease expires, continues from the last
/// checkpoint and the totals are exact; the dead worker is fenced out.
pub async fn crash_recovery(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("crash", 25, 7);
    let a = service(
        store.clone(),
        cluster.clone(),
        engine.clone(),
        &["crash"],
        "a",
    );
    let b = service(
        store.clone(),
        cluster.clone(),
        engine.clone(),
        &["crash"],
        "b",
    );
    let scan = a.start("crash", ScanSpec::default(), None).await.unwrap();

    // Instance A claims the job and records a plan and the Observation page
    // (as its worker would), then dies without finishing.
    let (lease, _) = cluster
        .claim_next(
            JobKind::ValidationScan,
            &WorkerId::new("a-w"),
            a.config().lease,
        )
        .await
        .unwrap()
        .expect("claimable");
    let cj = lease.job_id.as_str().to_string();
    let token = lease.fencing_token as i64;
    let begun = store.begin(&scan.id, &cj, token).await.unwrap();
    assert_eq!(begun.state, ScanState::Running);
    let mut counters = helios_validation_scan::ScanCounters {
        planned: 32,
        ..Default::default()
    };
    counters
        .by_type
        .entry("Patient".into())
        .or_default()
        .planned = 25;
    counters
        .by_type
        .entry("Observation".into())
        .or_default()
        .planned = 7;
    let mut failures = Vec::new();
    for i in 0..7 {
        let r = super::res("Observation", &format!("o{i:03}"), i % 3 == 0, false);
        let issues = helios_validation_scan::ScanEngine::validate(
            engine.as_ref(),
            Arc::new(super::endpoint("crash")),
            "Observation",
            r,
        )
        .await;
        counters.add("Observation", &issues);
        if issues.iter().any(|i| i.is_error()) {
            failures.push(helios_validation_scan::FailingResource::from_issues(
                "Observation",
                &format!("o{i:03}"),
                Some("1".into()),
                &issues,
                10,
            ));
        }
    }
    let cursor = helios_validation_scan::ScanCursor {
        planned: true,
        types: vec!["Observation".into(), "Patient".into()],
        type_index: 1,
        after: None,
        until: Some(chrono::Utc::now()),
    };
    store
        .checkpoint(&scan.id, &cj, token, &cursor, &counters, &failures, 10_000)
        .await
        .unwrap();

    // While A's lease is live, B finds nothing to claim.
    assert!(!b.work_next(&WorkerId::new("b-w")).await.unwrap());
    tokio::time::sleep(a.config().lease + Duration::from_millis(100)).await;
    assert!(b.work_next(&WorkerId::new("b-w")).await.unwrap());
    let done = b.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed, "{:?}", done.error);
    assert_seed_counts(&done.counters);
    assert_eq!(done.counters.failures_recorded, 8);
    let pages = engine.pages.lock().unwrap().clone();
    assert_eq!(
        pages.get("Observation"),
        None,
        "B continued after A's checkpoint"
    );
    assert_eq!(pages["Patient"], 3);
    // A comes back from the dead: every write is refused.
    assert_eq!(
        store
            .checkpoint(&scan.id, &cj, token, &cursor, &counters, &[], 10_000)
            .await,
        Err(ScanStoreError::LeaseLost)
    );
    assert_eq!(
        store
            .finish(&scan.id, &cj, token, ScanState::Failed, Some("zombie"))
            .await,
        Err(ScanStoreError::LeaseLost)
    );
    assert_eq!(b.get(&scan.id).await.unwrap().state, ScanState::Completed);
}

/// Caps, concurrency bound, throttle and a failing plan.
pub async fn limits(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("limits", 25, 7);
    *engine.validate_delay.lock().unwrap() = Duration::from_millis(5);
    let s = service(store, cluster, engine.clone(), &["limits"], "i1");
    let scan = s
        .start(
            "limits",
            ScanSpec {
                concurrency: Some(3),
                max_per_second: Some(100),
                max_failures: Some(3),
                issues_per_resource: Some(1),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let t0 = Instant::now();
    drain(&s, &WorkerId::new("w1")).await;
    let elapsed = t0.elapsed();
    let done = s.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed);
    assert_seed_counts(&done.counters);
    assert_eq!(done.counters.failures_recorded, 3);
    assert_eq!(done.counters.failures_dropped, 5);
    let page = s
        .failures("limits", &scan.id, &FailureFilter::default(), 0, 10)
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    assert!(
        page.items
            .iter()
            .all(|f| f.issues.len() == 1 && f.error_count == 2)
    );
    let peak = engine
        .max_in_flight
        .load(std::sync::atomic::Ordering::SeqCst);
    assert!((2..=3).contains(&peak), "peak in flight {peak}");
    // 32 resources at 100/s: at least ~0.3 s (the last page sleeps too).
    assert!(
        elapsed >= Duration::from_millis(280),
        "throttle not applied: {elapsed:?}"
    );

    *engine.fail_plan.lock().unwrap() = true;
    let bad = s.start("limits", ScanSpec::default(), None).await.unwrap();
    drain(&s, &WorkerId::new("w1")).await;
    let bad = s.get(&bad.id).await.unwrap();
    assert_eq!(bad.state, ScanState::Failed);
    assert!(bad.error.unwrap().contains("storage is down"));
    // Unknown endpoint / bad type names.
    assert!(matches!(
        s.start("nope", ScanSpec::default(), None).await,
        Err(ScanError::NotFound(_))
    ));
    assert!(matches!(
        s.start(
            "limits",
            ScanSpec {
                resource_types: vec!["not a type".into()],
                ..Default::default()
            },
            None
        )
        .await,
        Err(ScanError::Invalid(_))
    ));
}

/// Workers spawned by `set_engine` pick a scan up without a hand-driven
/// claim (the production path).
pub async fn background_workers(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    let engine = Arc::new(FakeEngine::default());
    engine.seed("bg", 25, 7);
    *engine.store.lock().unwrap() = Some(store.clone());
    let mut cfg = super::config();
    cfg.enabled = true;
    let s = Arc::new(helios_validation_scan::ScanService::new(
        store,
        cluster,
        super::registry(&["bg"]),
        cfg,
        "bg",
    ));
    assert!(s.set_engine(engine.clone()));
    assert!(!s.set_engine(engine));
    let scan = s.start("bg", ScanSpec::default(), None).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let st = s.get(&scan.id).await.unwrap();
        if st.state == ScanState::Completed {
            assert_seed_counts(&st.counters);
            break;
        }
        assert!(Instant::now() < deadline, "background scan stuck: {st:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    s.shutdown();
}

/// `excludePackageResources` and `excludeAuditEvents`: on by default,
/// counted separately, off-able; naming AuditEvent scans it anyway.
pub async fn exclusions(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    use super::res;
    let engine = Arc::new(FakeEngine::default());
    engine.seed("excl", 25, 7);
    engine.put(
        "excl",
        (0..4)
            .map(|i| res("AuditEvent", &format!("a{i}"), i % 2 == 0, false))
            .collect(),
    );
    engine.put(
        "excl",
        (0..3)
            .map(|i| res("StructureDefinition", &format!("sd{i}"), true, false))
            .collect(),
    );
    {
        let mut p = engine.packaged.lock().unwrap();
        for i in 0..3 {
            p.insert(("StructureDefinition".into(), format!("sd{i}")));
        }
        // A package example among the Patients (p000 is invalid).
        p.insert(("Patient".into(), "p000".into()));
    }
    let s = service(store, cluster, engine.clone(), &["excl"], "i1");
    let w = WorkerId::new("w1");

    // Defaults: both exclusions on.
    let scan = s.start("excl", ScanSpec::default(), None).await.unwrap();
    assert!(scan.spec.exclude_package_resources && scan.spec.exclude_audit_events);
    drain(&s, &w).await;
    let done = s.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed, "{:?}", done.error);
    let c = &done.counters;
    assert_eq!(c.skipped_audit_events, 4);
    assert!(!c.by_type.contains_key("AuditEvent"));
    assert_eq!(c.planned, 35);
    assert_eq!(c.skipped_package, 4);
    assert_eq!(c.by_type["StructureDefinition"].skipped, 3);
    assert_eq!(c.by_type["StructureDefinition"].scanned, 0);
    assert_eq!(c.by_type["Patient"].skipped, 1);
    assert_eq!(c.scanned, 31);
    assert_eq!(c.invalid, 7);
    assert_eq!(c.percent(), Some(100));
    let failing = s
        .failures("excl", &scan.id, &FailureFilter::default(), 0, 100)
        .await
        .unwrap();
    assert!(
        failing
            .items
            .iter()
            .all(|f| f.resource_type != "StructureDefinition" && f.resource_id != "p000")
    );

    // Both off: everything is scanned.
    let scan = s
        .start(
            "excl",
            ScanSpec {
                exclude_package_resources: false,
                exclude_audit_events: false,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    drain(&s, &w).await;
    let c = s.get(&scan.id).await.unwrap().counters;
    assert_eq!((c.planned, c.scanned), (39, 39));
    assert_eq!((c.skipped_package, c.skipped_audit_events), (0, 0));
    assert_eq!(c.invalid, 8 + 2 + 3);

    // Naming AuditEvent scans them even with the default exclusion.
    let scan = s
        .start(
            "excl",
            ScanSpec {
                resource_types: vec!["AuditEvent".into()],
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    assert!(!scan.spec.exclude_audit_events);
    drain(&s, &w).await;
    let c = s.get(&scan.id).await.unwrap().counters;
    assert_eq!((c.scanned, c.invalid, c.skipped_audit_events), (4, 2, 0));
}

/// `excludePackageResources` also skips the server's built-in definitions:
/// the SearchParameters / CompartmentDefinitions it seeds from the FHIR
/// specification (canonical URLs under http://hl7.org/fhir/). A fresh
/// endpoint's verdict is about its own data, not about spec-level warnings
/// on `_content`; the endpoint's own definitions are still scanned.
pub async fn builtin_definitions(store: Arc<dyn ScanStore>, cluster: Arc<dyn ClusterJobStore>) {
    use serde_json::json;
    let engine = Arc::new(FakeEngine::default());
    engine.seed("bi", 5, 1);
    engine.put(
        "bi",
        vec![
            json!({"resourceType": "SearchParameter", "id": "Patient-name", "url": "http://hl7.org/fhir/SearchParameter/Patient-name", "bad": false, "warn": true}),
            json!({"resourceType": "SearchParameter", "id": "Resource-content", "url": "http://hl7.org/fhir/SearchParameter/Resource-content", "bad": false, "warn": true}),
            json!({"resourceType": "SearchParameter", "id": "mrn", "url": "https://example.org/fhir/SearchParameter/mrn", "bad": true, "warn": false}),
            json!({"resourceType": "CompartmentDefinition", "id": "patient", "url": "http://hl7.org/fhir/CompartmentDefinition/patient", "bad": false, "warn": true}),
        ],
    );
    let s = service(store, cluster, engine.clone(), &["bi"], "i1");
    let w = WorkerId::new("w1");

    let scan = s.start("bi", ScanSpec::default(), None).await.unwrap();
    drain(&s, &w).await;
    let done = s.get(&scan.id).await.unwrap();
    assert_eq!(done.state, ScanState::Completed, "{:?}", done.error);
    let c = &done.counters;
    assert_eq!(c.skipped_package, 3, "the three spec-seeded definitions");
    assert_eq!(c.by_type["SearchParameter"].skipped, 2);
    assert_eq!(
        c.by_type["SearchParameter"].scanned, 1,
        "the endpoint's own SearchParameter"
    );
    assert_eq!(c.by_type["CompartmentDefinition"].skipped, 1);
    assert_eq!(
        c.invalid,
        2 + 1,
        "seeded p000 and o000, and the own SearchParameter"
    );
    assert_eq!(c.percent(), Some(100));

    // Off: the built-in definitions are scanned like everything else.
    let scan = s
        .start(
            "bi",
            ScanSpec {
                exclude_package_resources: false,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    drain(&s, &w).await;
    let c = s.get(&scan.id).await.unwrap().counters;
    assert_eq!(c.skipped_package, 0);
    assert_eq!(c.by_type["SearchParameter"].scanned, 3);
    s.shutdown();
}
