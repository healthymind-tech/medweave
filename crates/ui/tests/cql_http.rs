//! The CQL logic console through the mounted router, over a static
//! conformance source seeded with real IG content: a measure library
//! published with CQL and ELM (EXM124), a WHO SMART library published with
//! CQL only, a Measure and a PlanDefinition.
//!
//! Fixtures (`tests/fixtures/cql/`, shared with the `cql::*` unit tests):
//! EXM124 Library + Measure from hl7.fhir.us.cqfmeasures 5.0.0, the
//! RecommendImmunization Library from hl7.fhir.uv.cpg 2.0.0 (both with ELM
//! annotations stripped to keep them small), and IMMZD18SBCG / its logic
//! library from smart.who.int.immunizations 1.0.0 — that library's ELM
//! compiled by the cql-workbench engine (no locators), its PlanDefinition
//! without `text`/`contained`.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use base64::Engine as _;
use helios_fhir::FhirVersion;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

const EXM124_CQL: &str = include_str!("fixtures/cql/exm124.cql");
const EXM124_ELM: &str = include_str!("fixtures/cql/exm124.elm.json");
const WHO_CQL: &str = include_str!("fixtures/cql/who-bcg.cql");
const WHO_ELM: &str = include_str!("fixtures/cql/who-bcg.elm.json");
const MEASURE: &str = include_str!("fixtures/cql/measure-exm124.json");
const PLAN: &str = include_str!("fixtures/cql/plandefinition-who-bcg.json");

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

fn libraries() -> Vec<Value> {
    vec![
        json!({
            "resourceType": "Library", "id": "EXM124-FHIR",
            "url": "http://hl7.org/fhir/us/cqfmeasures/Library/EXM124-FHIR",
            "version": "9.0.000", "name": "EXM124", "status": "active",
            "type": {"coding": [{"code": "logic-library"}]},
            "content": [
                {"contentType": "text/cql", "data": b64(EXM124_CQL)},
                {"contentType": "application/elm+json", "data": b64(EXM124_ELM)}
            ]
        }),
        json!({
            "resourceType": "Library", "id": "IMMZD18SBCGLogic",
            "url": "http://smart.who.int/immunizations/Library/IMMZD18SBCGLogic",
            "name": "IMMZD18SBCGLogic", "status": "active",
            "content": [{"contentType": "text/cql", "data": b64(WHO_CQL)}]
        }),
        json!({
            "resourceType": "Library", "id": "evil",
            "url": "http://example.test/Library/evil", "name": "Evil", "status": "draft",
            "content": [{"contentType": "text/cql",
                "data": b64("library Evil\n// <script>alert(1)</script>\ndefine \"X\": '<img src=x onerror=alert(1)>'\n")}]
        }),
    ]
}

fn app() -> Router {
    let source = helios_ui::StaticConformanceSource::empty()
        .with("Library", FhirVersion::R4, libraries())
        .with(
            "Measure",
            FhirVersion::R4,
            vec![serde_json::from_str(MEASURE).unwrap()],
        )
        .with(
            "PlanDefinition",
            FhirVersion::R4,
            vec![serde_json::from_str(PLAN).unwrap()],
        );
    helios_ui::mount_with_conformance_source(
        Router::new(),
        "9.9.9",
        None,
        helios_ui::NlSearch::default(),
        None,
        None,
        "default".to_string(),
        Arc::new(source),
        FhirVersion::R4,
        None,
        "http://localhost:8080".to_string(),
        None,
    )
}

async fn get(path: &str) -> (StatusCode, String) {
    let response = app()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn content_map_lists_and_filters_artifacts() {
    let (status, html) = get("/ui/cql").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("href=\"/ui/cql/library/EXM124-FHIR\""));
    assert!(html.contains("href=\"/ui/cql/measure/EXM124-FHIR\""));
    assert!(html.contains("href=\"/ui/cql/plan/IMMZD18SBCG\""));
    assert!(
        html.contains("data-graph=\""),
        "the relationship graph is embedded"
    );
    assert!(html.contains("/ui/assets/cql-viz.js"));

    let (_, html) = get("/ui/cql?type=Measure").await;
    assert!(html.contains("href=\"/ui/cql/measure/EXM124-FHIR\""));
    assert!(!html.contains("href=\"/ui/cql/plan/IMMZD18SBCG\""));

    let (_, html) = get("/ui/cql?q=smart.who.int").await;
    assert!(html.contains("href=\"/ui/cql/library/IMMZD18SBCGLogic\""));
    assert!(!html.contains("href=\"/ui/cql/library/EXM124-FHIR\""));

    // A malformed package filter is reported, never sent anywhere.
    let (status, html) = get("/ui/cql?package=..%2Fetc").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("name#version"));
}

#[tokio::test]
async fn library_page_shows_highlighted_source_and_declarations() {
    let (status, html) = get("/ui/cql/library/EXM124-FHIR?define=Numerator").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<span class=\"ds-cql-k\">library</span>"));
    assert!(html.contains("id=\"L44\""));
    assert!(html.contains("Pap Test"));
    assert!(html.contains("MATGlobalCommonFunctions"));
    assert!(html.contains("data-define=\"Numerator\""));
    assert!(html.contains("data-elm-mode=\"embedded\""));
    // The Measure that uses it is listed.
    assert!(html.contains("Measure/EXM124-FHIR"));
}

#[tokio::test]
async fn cql_text_is_escaped() {
    let (status, html) = get("/ui/cql/library/evil").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("<script>alert(1)"));
    assert!(!html.contains("<img src=x"));
    assert!(
        html.contains("&#60;script&#62;alert(1)") || html.contains("&lt;script&gt;alert(1)"),
        "the comment is shown as text"
    );
}

#[tokio::test]
async fn embedded_elm_analysis_is_json_with_graph_and_trees() {
    let (status, body) = get("/ui/cql/library/EXM124-FHIR/analysis").await;
    assert_eq!(status, StatusCode::OK);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["status"], "ok");
    assert_eq!(v["source"], "embedded");
    let defines = v["analysis"]["defines"].as_array().unwrap();
    let ip = defines
        .iter()
        .find(|d| d["name"] == "Initial Population")
        .unwrap();
    assert_eq!(ip["tree"]["kind"], "and");
    assert_eq!(ip["lines"], json!([44, 47]));
    let nodes = v["analysis"]["graph"]["nodes"].as_array().unwrap();
    assert!(nodes.iter().any(|n| n["kind"] == "retrieve"));
}

#[tokio::test]
async fn missing_and_invalid_ids_are_not_found() {
    assert_eq!(get("/ui/cql/library/nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/ui/cql/library/a%20b").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/ui/cql/measure/nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/ui/cql/plan/nope").await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        get("/ui/cql/library/nope/analysis").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn measure_and_plan_views_link_to_defines() {
    let (status, html) = get("/ui/cql/measure/EXM124-FHIR").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Proportion"));
    assert!(html.contains("/ui/cql/library/EXM124-FHIR?define=Initial+Population#cql-graph"));

    let (status, html) = get("/ui/cql/plan/IMMZD18SBCG").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("ds-cql-action--d0"));
    assert!(html.contains("/ui/cql/library/IMMZD18SBCGLogic?define=Bacille"));
    assert!(html.contains("payload.contentString"));
}

/// Engine off → "unavailable"; a stub engine → compiled ELM, then cached.
/// One test, because the engine URL is process-wide.
#[tokio::test]
async fn cql_only_libraries_compile_through_the_engine() {
    let (_, body) = get("/ui/cql/library/IMMZD18SBCGLogic/analysis").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["status"], "unavailable");
    assert_eq!(v["reason"], "engine-not-configured");
    let (_, html) = get("/ui/cql/library/IMMZD18SBCGLogic").await;
    assert!(html.contains("data-elm-mode=\"none\""));

    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    let stub = Router::new().route(
        "/compile-all",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let seen = seen.clone();
            async move {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let names: Vec<String> = body["libraries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l["name"].as_str().unwrap().to_string())
                    .collect();
                assert_eq!(names[0], "IMMZD18SBCGLogic");
                axum::Json(json!({
                    "errors": [],
                    "libraries": [{"name": "IMMZD18SBCGLogic",
                        "elm": serde_json::from_str::<Value>(WHO_ELM).unwrap()}]
                }))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
    helios_ui::set_cql_engine_url(Some(&format!("http://{addr}"))).unwrap();

    let (_, body) = get("/ui/cql/library/IMMZD18SBCGLogic/analysis").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["status"], "ok", "{body}");
    assert_eq!(v["source"], "engine");
    assert_eq!(v["cached"], false);
    // Its includes are not on this endpoint: reported, not fatal.
    assert!(
        v["missing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m == "WHOCommon")
    );
    assert!(
        v["analysis"]["defines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["name"] == "Bacille Calmette–Guérin (BCG) dose 1")
    );
    let (_, html) = get("/ui/cql/library/IMMZD18SBCGLogic").await;
    assert!(html.contains("data-elm-mode=\"engine\""));

    let (_, body) = get("/ui/cql/library/IMMZD18SBCGLogic/analysis").await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["cached"], true);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

    helios_ui::set_cql_engine_url(None).unwrap();
}
