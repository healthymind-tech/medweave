//! The validation scan page through the mounted UI router: unavailable
//! state, the start form (type filter with counts, settings preview), a scan
//! started from the form and run to the end, the verdict line, the totals by
//! type and by issue, the drill-down (links to the resource, filters,
//! paging), downloads, pause / resume / cancel, the live fragments, the
//! enforce hint fragment and a translated page.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use helios_endpoints::{Endpoint, EndpointRegistry, EndpointSnapshot, EndpointSpec, FhirRelease};
use helios_persistence::core::WorkerId;
use helios_persistence::core::cluster_job_store::testing::InMemoryClusterJobStore;
use helios_validation_scan::{
    MemoryScanStore, ScanConfig, ScanEngine, ScanIssue, ScanItem, ScanPage, ScanService,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

fn app() -> Router {
    helios_ui::mount_with_conformance_source(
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
    )
}

/// 30 Patients (every 3rd invalid: two errors; every 10th with a warning)
/// and 4 Observations (all valid).
struct Engine;

/// Once set: 3 AuditEvents exist and Patients p01, p02 are package-installed.
static EXTRAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn extras() -> bool {
    EXTRAS.load(std::sync::atomic::Ordering::SeqCst)
}

fn data(rt: &str) -> Vec<Value> {
    match rt {
        "AuditEvent" if extras() => (0..3)
            .map(|i| json!({"resourceType": "AuditEvent", "id": format!("a{i}"), "i": 1}))
            .collect(),
        "Patient" => (0..30)
            .map(|i| json!({"resourceType": "Patient", "id": format!("p{i:02}"), "i": i}))
            .collect(),
        "Observation" => (0..4)
            .map(|i| json!({"resourceType": "Observation", "id": format!("o{i}"), "i": 1}))
            .collect(),
        _ => Vec::new(),
    }
}

#[async_trait::async_trait]
impl ScanEngine for Engine {
    fn settings(&self, _e: &Endpoint) -> Value {
        json!({"inherited": false, "mode": "log", "terminology": "embedded",
               "storedProfiles": true, "metaProfiles": true, "fhirVersion": "4.0.1",
               "requiredProfiles": [{"resourceType": "Observation",
                                     "profile": "http://hl7.org/fhir/StructureDefinition/vitalsigns"}]})
    }
    async fn plan(
        &self,
        _e: &Endpoint,
        requested: &[String],
        _until: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<(String, u64)>, String> {
        Ok(["AuditEvent", "Observation", "Patient"]
            .into_iter()
            .filter(|t| !data(t).is_empty())
            .filter(|t| requested.is_empty() || requested.iter().any(|r| r == t))
            .map(|t| (t.to_string(), data(t).len() as u64))
            .collect())
    }
    async fn page(
        &self,
        _e: &Endpoint,
        rt: &str,
        cursor: Option<&str>,
        _until: chrono::DateTime<chrono::Utc>,
        limit: u32,
    ) -> Result<ScanPage, String> {
        let rest: Vec<Value> = data(rt)
            .into_iter()
            .filter(|r| r["id"].as_str().unwrap() > cursor.unwrap_or(""))
            .collect();
        let more = rest.len() > limit as usize;
        let items: Vec<ScanItem> = rest
            .into_iter()
            .take(limit as usize)
            .map(|r| ScanItem {
                id: r["id"].as_str().unwrap().into(),
                version_id: Some("2".into()),
                resource: Some(r),
            })
            .collect();
        Ok(ScanPage {
            next: more.then(|| items.last().unwrap().id.clone()),
            items,
        })
    }
    async fn package_resources(
        &self,
        _e: &Endpoint,
    ) -> Result<std::collections::HashSet<(String, String)>, String> {
        Ok(if extras() {
            ["p01", "p02"]
                .into_iter()
                .map(|id| ("Patient".to_string(), id.to_string()))
                .collect()
        } else {
            Default::default()
        })
    }
    async fn validate(&self, _e: Arc<Endpoint>, rt: &str, r: Value) -> Vec<ScanIssue> {
        let i = r["i"].as_u64().unwrap();
        let mut v = Vec::new();
        if rt == "Patient" && i.is_multiple_of(3) {
            v.push(ScanIssue::new(
                "error",
                "structure",
                "Patient.foo",
                "Unknown element 'foo'",
            ));
            v.push(ScanIssue::new(
                "error",
                "value",
                "Patient.birthDate",
                "Not a date",
            ));
        }
        if rt == "Patient" && i.is_multiple_of(10) {
            v.push(ScanIssue::new(
                "warning",
                "invalid",
                "Patient",
                "Best practice",
            ));
        }
        v
    }
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn get(uri: &str) -> Request<Body> {
    Request::builder().uri(uri).body(Body::empty()).unwrap()
}

fn post_form(uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ORIGIN, "http://localhost")
        .header(header::HOST, "localhost")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn select(html: &str, css: &str) -> Vec<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse(css).unwrap();
    doc.select(&sel)
        .map(|e| {
            e.text()
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

/// The `tab=` value of each result-tab link (the segmented strip is links).
fn tab_keys(html: &str, css: &str) -> Vec<String> {
    attr(html, css, "href")
        .iter()
        .map(|h| {
            h.split(['?', '&'])
                .find_map(|p| p.strip_prefix("tab="))
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

fn attr(html: &str, css: &str, name: &str) -> Vec<String> {
    let doc = scraper::Html::parse_document(html);
    let sel = scraper::Selector::parse(css).unwrap();
    doc.select(&sel)
        .filter_map(|e| e.value().attr(name).map(str::to_string))
        .collect()
}

async fn drain(svc: &ScanService) {
    while svc.work_next(&WorkerId::new("w")).await.unwrap() {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn validation_scan_page_end_to_end() {
    let app = app();

    // Without the service: an explained, empty page.
    let (s, _, html) = send(&app, get("/ui/validation-scan")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(html.contains("HFS_MANAGER=on"), "{html}");

    let endpoint = Endpoint {
        id: "id-default".into(),
        revision: 1,
        spec: EndpointSpec::default_endpoint("default", FhirRelease::R4),
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
        created_by: None,
        updated_by: None,
    };
    let registry = Arc::new(EndpointRegistry::new(
        EndpointSnapshot::new(1, vec![endpoint]).unwrap(),
    ));
    let mut cfg = ScanConfig::from_lookup(&|_| None);
    cfg.enabled = false;
    cfg.defaults.page_size = 10;
    cfg.defaults.max_per_second = 0;
    let svc = Arc::new(ScanService::new(
        Arc::new(MemoryScanStore::new()),
        Arc::new(InMemoryClusterJobStore::new()),
        registry,
        cfg,
        "ui-test",
    ));
    assert!(svc.set_engine(Arc::new(Engine)));
    assert!(helios_validation_scan::install_global(svc.clone()));

    // The start form: types with counts, the settings preview, no scan yet.
    let (s, _, html) = send(&app, get("/ui/validation-scan")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        attr(&html, "input[name=type]", "value"),
        vec!["Observation", "Patient"]
    );
    assert_eq!(select(&html, ".ds-vscan-type__count"), vec!["4", "30"]);
    let settings = select(&html, "#vscan-settings dd").join(" | ");
    assert!(settings.contains("vitalsigns"), "{settings}");
    assert!(settings.contains("Enforce"), "{settings}");
    assert!(html.contains("No scan yet"));
    // The enforce hint before any scan.
    let (_, _, hint) = send(&app, get("/ui/validation-scan/hint")).await;
    assert!(hint.contains("No validation scan yet"), "{hint}");

    // Start from the form: redirected to the scan.
    let (s, h, _) = send(
        &app,
        post_form("/ui/validation-scan/start", "concurrency=3"),
    )
    .await;
    assert_eq!(s, StatusCode::SEE_OTHER);
    let loc = h[header::LOCATION].to_str().unwrap().to_string();
    assert!(loc.starts_with("/ui/validation-scan?scan="), "{loc}");
    let id = loc.split("scan=").nth(1).unwrap().to_string();
    // A second start is refused while one is active.
    let (_, h2, _) = send(&app, post_form("/ui/validation-scan/start", "")).await;
    assert!(h2[header::LOCATION].to_str().unwrap().contains("error="));
    // Queued: the start button is disabled, status polls.
    let (_, _, html) = send(&app, get(&loc)).await;
    assert_eq!(attr(&html, "#vscan-start", "disabled").len(), 1);
    assert_eq!(attr(&html, "#vscan-status", "hx-trigger"), vec!["every 2s"]);

    drain(&svc).await;
    let (s, _, html) = send(&app, get(&loc)).await;
    assert_eq!(s, StatusCode::OK);
    // Verdict: 10 of 34 invalid (Patients 0,3,…,27).
    assert_eq!(
        select(&html, "#vscan-verdict"),
        vec!["Not safe to enable enforce yet: 10 invalid of 34."]
    );
    assert!(
        attr(&html, "#vscan-status", "hx-trigger").is_empty(),
        "no polling once done"
    );
    // The result tabs: by issue (the default), by type, failing
    // resources, history — each a plain link that keeps the scan.
    assert_eq!(
        tab_keys(&html, "#vscan-tabs a"),
        vec!["issues", "types", "failures", "history"]
    );
    assert_eq!(
        tab_keys(&html, "#vscan-tabs a[aria-current]"),
        vec!["issues"]
    );
    assert_eq!(select(&html, "#vscan-kpis .ds-kpi__value")[1], "10");
    let issues = attr(&html, "#vscan-by-issue tbody tr", "data-severity");
    assert_eq!(issues.len(), 3, "{issues:?}");
    assert_eq!(issues[0], "error", "errors first: {issues:?}");
    assert!(
        select(&html, "#vscan-by-type").is_empty(),
        "one panel at a time"
    );
    // By type: only the types with findings, worst first; all on demand.
    let (_, _, types) = send(&app, get(&format!("{loc}&tab=types"))).await;
    assert_eq!(
        attr(&types, "#vscan-by-type tbody tr", "data-type"),
        vec!["Patient"]
    );
    let (_, _, types) = send(&app, get(&format!("{loc}&tab=types&all=1"))).await;
    assert_eq!(
        attr(&types, "#vscan-by-type tbody tr", "data-type"),
        vec!["Observation", "Patient"]
    );
    assert_eq!(
        attr(&types, "#vscan-by-type td[data-invalid]", "data-invalid"),
        vec!["0", "10"]
    );
    // A type link opens the failing resources tab filtered to that type.
    let type_link = attr(&types, "#vscan-by-type a", "href")[0].clone();
    assert!(
        type_link.contains("tab=failures") && type_link.contains("type=Patient"),
        "{type_link}"
    );
    let (_, _, deep) = send(
        &app,
        get(&format!("/ui/validation-scan?scan={id}&type=Patient")),
    )
    .await;
    assert_eq!(
        tab_keys(&deep, "#vscan-tabs a[aria-current]"),
        vec!["failures"],
        "a ?type= deep link lands on the failing resources"
    );
    assert_eq!(
        attr(&deep, "#vscan-filter-type option[selected]", "value"),
        vec!["Patient"]
    );
    // The drill-down: 25 per page, links to the resource editor.
    let (_, _, html) = send(&app, get(&format!("{loc}&tab=failures"))).await;
    let refs = attr(&html, ".ds-vscan-item", "data-ref");
    assert_eq!(refs.len(), 10);
    assert_eq!(refs[0], "Patient/p00");
    assert_eq!(
        attr(&html, ".ds-vscan-item__ref", "href")[0],
        "/ui/editor?type=Patient&id=p00"
    );
    assert!(
        select(&html, ".ds-vscan-item")
            .join(" ")
            .contains("Unknown element 'foo'")
    );
    assert_eq!(
        select(&html, "#vscan-failures-total"),
        vec!["10 failing resources · page 1 of 1"]
    );
    // Filter by code (the issue row links there).
    let (_, _, html) = send(&app, get(&loc)).await;
    let code_link = attr(&html, "#vscan-by-issue a", "href")[0].clone();
    assert!(code_link.contains("code="), "{code_link}");
    assert!(code_link.contains("tab=failures"), "{code_link}");
    let (_, _, frag) = send(
        &app,
        get(&format!(
            "/ui/validation-scan/failures?scan={id}&type=Observation"
        )),
    )
    .await;
    assert_eq!(
        select(&frag, ".ds-vscan-list__empty"),
        vec!["No failing resources."]
    );
    // The live status poll of a scan that has stopped reloads the page once.
    let poll = Request::builder()
        .uri(format!("/ui/validation-scan/status?scan={id}"))
        .header("hx-request", "true")
        .body(Body::empty())
        .unwrap();
    let (s, h, _) = send(&app, poll).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["hx-refresh"], "true");
    // History.
    let (_, _, html) = send(&app, get(&format!("{loc}&tab=history"))).await;
    assert_eq!(select(&html, "#vscan-history tbody tr").len(), 1);

    // Downloads.
    let (s, h, csv) = send(
        &app,
        get(&format!("/ui/validation-scan/{id}/export?format=csv")),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/csv")
    );
    // Header, 10 × 2 errors, and the warning of p00.
    assert_eq!(csv.lines().count(), 1 + 10 * 2 + 1, "{csv}");
    let (_, _, nd) = send(
        &app,
        get(&format!(
            "/ui/validation-scan/{id}/export?format=ndjson&type=Patient"
        )),
    )
    .await;
    assert_eq!(nd.lines().count(), 10);

    // The enforce hint now names the scan.
    let (_, _, hint) = send(&app, get("/ui/validation-scan/hint")).await;
    assert!(hint.contains("10 invalid of 34"), "{hint}");
    assert!(hint.contains("ds-alert--danger"), "{hint}");

    // Pause (queued) → resume → cancel.
    let (_, h, _) = send(
        &app,
        post_form("/ui/validation-scan/start", "type=Observation"),
    )
    .await;
    let loc2 = h[header::LOCATION].to_str().unwrap().to_string();
    let id2 = loc2.split("scan=").nth(1).unwrap().to_string();
    let (_, _, _) = send(
        &app,
        post_form(&format!("/ui/validation-scan/{id2}/pause"), ""),
    )
    .await;
    let (_, _, html) = send(&app, get(&loc2)).await;
    assert_eq!(select(&html, "#vscan-run-state .ds-badge"), vec!["Paused"]);
    assert_eq!(attr(&html, "#vscan-resume", "type").len(), 1);
    send(
        &app,
        post_form(&format!("/ui/validation-scan/{id2}/resume"), ""),
    )
    .await;
    drain(&svc).await;
    let (_, _, html) = send(&app, get(&loc2)).await;
    assert_eq!(
        select(&html, "#vscan-verdict"),
        vec!["Safe to enable enforce: 0 invalid of 4."]
    );
    let (_, h, _) = send(
        &app,
        post_form(&format!("/ui/validation-scan/{id2}/cancel"), ""),
    )
    .await;
    assert!(
        h[header::LOCATION].to_str().unwrap().contains("error="),
        "a completed scan cannot be cancelled"
    );

    // Exclusions: the form offers both, checked by default.
    let (_, _, html) = send(&app, get("/ui/validation-scan")).await;
    assert_eq!(attr(&html, "#vscan-exclude-packages", "checked").len(), 1);
    assert_eq!(attr(&html, "#vscan-exclude-audit", "checked").len(), 1);
    assert_eq!(attr(&html, "input[name=excludes]", "value"), vec!["1"]);
    EXTRAS.store(true, std::sync::atomic::Ordering::SeqCst);
    // As the browser posts the default form.
    let (_, h, _) = send(
        &app,
        post_form(
            "/ui/validation-scan/start",
            "excludes=1&exclude_packages=1&exclude_audit=1",
        ),
    )
    .await;
    let loc3 = h[header::LOCATION].to_str().unwrap().to_string();
    assert!(!loc3.contains("error="), "{loc3}");
    drain(&svc).await;
    let (_, _, html) = send(&app, get(&loc3)).await;
    assert_eq!(
        select(&html, "#vscan-verdict"),
        vec!["Not safe to enable enforce yet: 10 invalid of 32."]
    );
    assert_eq!(
        select(&html, "#vscan-skipped .ds-status"),
        vec![
            "2 package or built-in resources skipped",
            "3 AuditEvents skipped"
        ]
    );
    let (_, _, types) = send(&app, get(&format!("{loc3}&tab=types&all=1"))).await;
    assert_eq!(
        attr(&types, "#vscan-by-type tbody tr", "data-type"),
        vec!["Observation", "Patient"],
        "AuditEvent is not planned"
    );
    assert_eq!(
        attr(&types, "#vscan-by-type td[data-skipped]", "data-skipped"),
        vec!["0", "2"]
    );
    let run = select(&html, ".ds-vscan-run__settings dd").join(" | ");
    assert!(run.contains("4.0.1 | Yes | Yes"), "{run}");
    // Both unchecked: everything is scanned, nothing skipped.
    let (_, h, _) = send(&app, post_form("/ui/validation-scan/start", "excludes=1")).await;
    let loc4 = h[header::LOCATION].to_str().unwrap().to_string();
    drain(&svc).await;
    let (_, _, html) = send(&app, get(&loc4)).await;
    assert_eq!(
        select(&html, "#vscan-verdict"),
        vec!["Not safe to enable enforce yet: 10 invalid of 37."]
    );
    assert!(select(&html, "#vscan-skipped .ds-status").is_empty());
    let (_, _, types) = send(&app, get(&format!("{loc4}&tab=types&all=1"))).await;
    assert_eq!(
        attr(&types, "#vscan-by-type tbody tr", "data-type").len(),
        3
    );
    assert!(attr(&types, "#vscan-by-type td[data-skipped]", "data-skipped").is_empty());
    let (_, _, zh) = send(&app, get(&format!("{loc3}&lang=zh-Hant"))).await;
    assert_eq!(
        select(&zh, "#vscan-skipped .ds-status"),
        vec!["已略過 2 筆套件或內建資源", "已略過 3 筆 AuditEvent"]
    );

    // Translated.
    let (_, _, html) = send(&app, get(&format!("{loc}&lang=zh-Hant"))).await;
    assert!(html.contains("驗證掃描"));
    assert_eq!(
        select(&html, "#vscan-verdict"),
        vec!["尚不宜開啟強制模式：34 筆中 10 筆無效。"]
    );
}
