//! Runs the HL7 tx-ecosystem `ndc` suite in process against an HTS SQLite
//! database that holds an NDC import, writing each response to a directory
//! for comparison with the expected responses. Ignored unless asked for:
//!
//! ```text
//! NDC_SUITE_DB=hts.db NDC_SUITE_TESTS=…/tx-ig/tests NDC_SUITE_OUT=out \
//!   cargo test -p helios-hts --test ndc_suite -- --ignored --nocapture
//! ```
#![cfg(feature = "sqlite")]

use axum::body::Body;
use axum::http::Request;
use helios_hts::{backends::SqliteTerminologyBackend, config::HtsConfig, state::AppState};
use serde_json::{Value, json};
use tower::ServiceExt;

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn run_ndc_suite() {
    let (Ok(db), Ok(tests), Ok(out)) = (
        std::env::var("NDC_SUITE_DB"),
        std::env::var("NDC_SUITE_TESTS"),
        std::env::var("NDC_SUITE_OUT"),
    ) else {
        eprintln!("NDC_SUITE_DB / NDC_SUITE_TESTS / NDC_SUITE_OUT not set");
        return;
    };
    let suite = std::env::var("NDC_SUITE_NAME").unwrap_or_else(|_| "ndc".into());
    helios_hts::wire::pin(Some(helios_hts::wire::WireRelease::R4));
    let backend = SqliteTerminologyBackend::new(&db).expect("open db");
    let state = AppState::new(backend);
    let router = helios_hts::server::create_app(&HtsConfig::default(), state);
    let cases: Value =
        serde_json::from_slice(&std::fs::read(format!("{tests}/test-cases.json")).unwrap())
            .unwrap();
    let suite = cases["suites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == suite.as_str())
        .expect("suite");
    let setup: Vec<Value> = suite["setup"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|f| {
                    let r: Value = serde_json::from_slice(
                        &std::fs::read(format!("{tests}/{}", f.as_str().unwrap())).unwrap(),
                    )
                    .unwrap();
                    json!({"name": "tx-resource", "resource": r})
                })
                .collect()
        })
        .unwrap_or_default();
    let only = std::env::var("NDC_SUITE_ONLY").ok();
    std::fs::create_dir_all(&out).unwrap();
    for t in suite["tests"].as_array().unwrap() {
        let name = t["name"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| !name.contains(o)) {
            continue;
        }
        let op = match t["operation"].as_str().unwrap() {
            "expand" => "ValueSet/$expand",
            "validate-code" => "ValueSet/$validate-code",
            "cs-validate-code" => "CodeSystem/$validate-code",
            "lookup" => "CodeSystem/$lookup",
            other => panic!("{other}"),
        };
        let mut req: Value = serde_json::from_slice(
            &std::fs::read(format!("{tests}/{}", t["request"].as_str().unwrap())).unwrap(),
        )
        .unwrap();
        req["parameter"]
            .as_array_mut()
            .unwrap()
            .extend(setup.iter().cloned());
        let started = std::time::Instant::now();
        let resp = router
            .clone()
            .oneshot(
                Request::post(format!("/{op}"))
                    .header("content-type", "application/fhir+json")
                    .header("accept", "application/fhir+json")
                    .body(Body::from(req.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = resp.status();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        eprintln!("{name}: {status} in {:?}", started.elapsed());
        let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        std::fs::write(
            format!("{out}/{name}.json"),
            serde_json::to_vec_pretty(&json!({"status": status.as_u16(), "body": v})).unwrap(),
        )
        .unwrap();
    }
}
