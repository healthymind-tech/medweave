//! `ValueSet/$compare` (see `src/operations/compare.rs`).
//!
//! The self-contained tests below pin each way of reaching an answer. The
//! HL7 tx-ecosystem suites `compare` and `related2` are replayed as the HL7
//! runner sends them (the suite's setup as `tx-resource` parameters) when
//! the IG's `tests` folder is at hand: `HTS_TX_TESTS_DIR`, or the local
//! checkout the reference comparison uses. Runs on SQLite by default and on
//! PostgreSQL with `HTS_TEST_BACKEND=postgres`.

mod common;

use axum::http::StatusCode;
use common::TestApp;
use serde_json::{Value, json};

const CS: &str = "http://hts.test/CodeSystem/cmp";

/// root → {A → {A1, A2}, B → {B1, B2}}, C (version 1); version 2 adds A3.
fn code_system(version: &str) -> Value {
    let mut a = vec![json!({"code": "A1"}), json!({"code": "A2"})];
    if version == "2" {
        a.push(json!({"code": "A3"}));
    }
    json!({
        "resourceType": "CodeSystem", "url": CS, "version": version,
        "status": "active", "content": "complete", "hierarchyMeaning": "is-a",
        "concept": [{"code": "root", "concept": [
            {"code": "A", "concept": a},
            {"code": "B", "concept": [{"code": "B1"}, {"code": "B2"}]},
            {"code": "C"}
        ]}]
    })
}

fn vs(url: &str, compose: Value) -> Value {
    json!({"resourceType": "ValueSet", "url": url, "version": "1", "status": "active",
           "compose": compose})
}

fn is_a(code: &str) -> Value {
    json!({"system": CS, "filter": [{"property": "concept", "op": "is-a", "value": code}]})
}

fn codes(list: &[&str]) -> Value {
    json!({"system": CS, "concept": list.iter().map(|c| json!({"code": c})).collect::<Vec<_>>()})
}

async fn compare(app: &TestApp, this: Value, other: Value) -> (StatusCode, Value) {
    let body = json!({"resourceType": "Parameters", "parameter": [
        {"name": "thisValueSet", "resource": this},
        {"name": "otherValueSet", "resource": other},
        {"name": "diagnostics", "valueBoolean": true},
        {"name": "tx-resource", "resource": code_system("1")},
        {"name": "tx-resource", "resource": code_system("2")},
    ]});
    app.post_fhir("/ValueSet/$compare", body.to_string()).await
}

fn param(body: &Value, name: &str) -> Value {
    body["parameter"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["name"] == name))
        .map(|p| {
            p.as_object()
                .unwrap()
                .iter()
                .find(|(k, _)| k.starts_with("value"))
                .map(|(_, v)| v.clone())
                .unwrap()
        })
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn filters_are_related_by_subsumption_without_expanding() {
    let app = TestApp::new().await;
    let (status, body) = compare(
        &app,
        vs("http://hts.test/vs/a", json!({"include": [is_a("A")]})),
        vs(
            "http://hts.test/vs/root",
            json!({"include": [is_a("root")]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(param(&body, "result"), "subset", "{body}");
    assert_eq!(param(&body, "performed-expansion"), false);
    assert_eq!(
        param(&body, "message"),
        "The valueSet http://hts.test/vs/a|1 is a sub-set of the valueSet http://hts.test/vs/root|1"
    );

    // Unrelated branches of a tree share nothing.
    let (_, body) = compare(
        &app,
        vs("http://hts.test/vs/a", json!({"include": [is_a("A")]})),
        vs("http://hts.test/vs/b", json!({"include": [is_a("B")]})),
    )
    .await;
    assert_eq!(param(&body, "result"), "disjoint", "{body}");
}

#[tokio::test]
async fn code_lists_are_compared_by_definition() {
    let app = TestApp::new().await;
    let (_, body) = compare(
        &app,
        vs(
            "http://hts.test/vs/1",
            json!({"include": [codes(&["A", "A1", "B1"])]}),
        ),
        vs(
            "http://hts.test/vs/2",
            json!({"include": [codes(&["B1", "C", "A1"])]}),
        ),
    )
    .await;
    assert_eq!(param(&body, "result"), "overlapping", "{body}");
    assert_eq!(param(&body, "common-codes"), "A1,B1");
    assert_eq!(param(&body, "missing-codes"), "A");
    assert_eq!(param(&body, "extra-codes"), "C");
    assert_eq!(param(&body, "performed-expansion"), false);
}

#[tokio::test]
async fn mixed_definitions_are_compared_by_expansion() {
    let app = TestApp::new().await;
    let (_, body) = compare(
        &app,
        vs("http://hts.test/vs/a", json!({"include": [is_a("A")]})),
        vs(
            "http://hts.test/vs/l",
            json!({"include": [codes(&["A", "A1", "A2", "A3"])]}),
        ),
    )
    .await;
    assert_eq!(param(&body, "result"), "same", "{body}");
    assert_eq!(param(&body, "performed-expansion"), true);
}

/// Whole-system includes of two versions of a code system are not the same
/// code set merely because both include everything (tx.fhir.org answers
/// `same` here; version 2 has a code version 1 lacks).
#[tokio::test]
async fn whole_systems_of_different_versions_are_expanded() {
    let app = TestApp::new().await;
    let (_, body) = compare(
        &app,
        vs(
            "http://hts.test/vs/v1",
            json!({"include": [{"system": CS, "version": "1"}]}),
        ),
        vs(
            "http://hts.test/vs/v2",
            json!({"include": [{"system": CS, "version": "2"}]}),
        ),
    )
    .await;
    assert_eq!(param(&body, "result"), "subset", "{body}");
    assert_eq!(param(&body, "extra-codes"), "A3");
}

/// A value set over a code system this server does not have cannot be
/// expanded: the answer is indeterminate, with the reason.
#[tokio::test]
async fn failed_expansion_is_indeterminate() {
    let app = TestApp::new().await;
    let unknown = |code: &str| {
        json!({"include": [{"system": "http://hts.test/unknown",
                            "filter": [{"property": "concept", "op": "is-a", "value": code}]}]})
    };
    let (_, body) = compare(
        &app,
        vs("http://hts.test/vs/u1", unknown("X")),
        vs("http://hts.test/vs/u2", unknown("Y")),
    )
    .await;
    assert_eq!(param(&body, "result"), "indeterminate", "{body}");
    let message = param(&body, "message");
    assert!(
        message
            .as_str()
            .unwrap()
            .starts_with("Unable to compare http://hts.test/vs/u1|1 and http://hts.test/vs/u2|1: Both expansions failed"),
        "{message}"
    );
}

/// An expansion over the limit tx.fhir.org compares (10000 codes).
#[tokio::test]
async fn too_large_expansion_is_indeterminate() {
    let app = TestApp::new().await;
    let big = "http://hts.test/CodeSystem/big";
    let concepts: Vec<Value> = (0..10_001)
        .map(|i| json!({"code": format!("c{i}")}))
        .collect();
    let body = json!({"resourceType": "Parameters", "parameter": [
        {"name": "thisValueSet", "resource": vs("http://hts.test/vs/big", json!({"include": [{"system": big}]}))},
        {"name": "otherValueSet", "resource": vs("http://hts.test/vs/one", json!({"include": [{"system": big, "concept": [{"code": "c1"}]}]}))},
        {"name": "tx-resource", "resource": {"resourceType": "CodeSystem", "url": big, "status": "active",
            "content": "complete", "concept": concepts}},
    ]});
    let (status, body) = app.post_fhir("/ValueSet/$compare", body.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Whole system vs. a list: a superset by definition, no expansion needed.
    assert_eq!(param(&body, "result"), "superset", "{body}");

    let body = json!({"resourceType": "Parameters", "parameter": [
        {"name": "thisValueSet", "resource": vs("http://hts.test/vs/big", json!({"include": [{"system": big}],
            "exclude": [{"system": big, "concept": [{"code": "c0"}]}]}))},
        {"name": "otherValueSet", "resource": vs("http://hts.test/vs/one", json!({"include": [{"system": big, "concept": [{"code": "c1"}]}]}))},
        {"name": "tx-resource", "resource": {"resourceType": "CodeSystem", "url": big, "status": "active",
            "content": "complete", "concept": (0..10_002).map(|i| json!({"code": format!("c{i}")})).collect::<Vec<_>>()}},
    ]});
    let (_, body) = app.post_fhir("/ValueSet/$compare", body.to_string()).await;
    assert_eq!(param(&body, "result"), "indeterminate", "{body}");
    assert_eq!(
        param(&body, "message"),
        "Unable to compare http://hts.test/vs/big|1 and http://hts.test/vs/one|1: This expansion \
         failed: The value set 'http://hts.test/vs/big' expansion has too many codes to produce (>10000)"
    );
}

#[tokio::test]
async fn value_sets_by_url_get_and_instance_level() {
    let app = TestApp::new().await;
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"resource": code_system("1")},
        {"resource": {"resourceType": "ValueSet", "id": "cmp-a", "url": "http://hts.test/vs/a",
            "version": "1", "status": "active", "compose": {"include": [is_a("A")]}}},
        {"resource": {"resourceType": "ValueSet", "id": "cmp-all", "url": "http://hts.test/vs/all",
            "version": "1", "status": "active", "compose": {"include": [{"system": CS}]}}},
    ]});
    app.import_bundle_ok(&bundle.to_string()).await;

    let (status, body) = app
        .get_fhir("/ValueSet/$compare?thisUrl=http://hts.test/vs/all&otherUrl=http://hts.test/vs/a")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(param(&body, "result"), "superset", "{body}");

    let (status, body) = app
        .get_fhir("/ValueSet/cmp-a/$compare?otherUrl=http://hts.test/vs/all")
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(param(&body, "result"), "subset", "{body}");

    let (status, body) = app
        .post_fhir(
            "/ValueSet/cmp-a/$compare",
            json!({"resourceType": "Parameters", "parameter": [
                {"name": "otherUrl", "valueUri": "http://hts.test/vs/a"}]})
            .to_string(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(param(&body, "result"), "same", "{body}");

    let (status, _) = app
        .get_fhir(
            "/ValueSet/$compare?thisUrl=http://hts.test/vs/nope&otherUrl=http://hts.test/vs/a",
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = app
        .get_fhir("/ValueSet/$compare?otherUrl=http://hts.test/vs/a")
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ── The HL7 tx-ecosystem suites ────────────────────────────────────────────────

fn tx_tests_dir() -> Option<std::path::PathBuf> {
    let dir = std::env::var("HTS_TX_TESTS_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::PathBuf::from("/home/brian/.cache/mw-vs-fhirsmith/tools/tx-ig/tests")
        });
    dir.join("test-cases.json").is_file().then_some(dir)
}

/// The parameters of a `$compare` answer, by name, for comparison.
fn answer(body: &Value) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = body["parameter"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            (p["name"].as_str().unwrap_or_default().to_owned(), {
                let mut p = p.clone();
                p.as_object_mut().unwrap().remove("name");
                p
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.to_string().cmp(&b.1.to_string()))
    });
    out
}

/// Tests whose expected answer depends on data the test store lacks: the
/// full SNOMED CT International edition (is-a 404684003 has more than
/// 10000 codes there), and a tx.fhir.org answer HTS deliberately does not
/// give (see [`whole_systems_of_different_versions_are_expanded`]).
const NOT_EXPECTED_TO_MATCH: &[&str] = &[
    "related-unk-snomed-both-filter",
    "related-unk-snomed-filter-vs-enum",
    "related-ver-all-diff-cs-version",
];

#[tokio::test]
async fn tx_ecosystem_compare_suites() {
    let Some(dir) = tx_tests_dir() else {
        eprintln!("tx-ecosystem tests not found (HTS_TX_TESTS_DIR): skipped");
        return;
    };
    let read = |p: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join(p)).unwrap()).unwrap()
    };
    let cases = read("test-cases.json");
    let app = TestApp::new().await;
    let (mut passed, mut failed) = (0, Vec::new());
    for suite in cases["suites"].as_array().unwrap() {
        if !matches!(suite["name"].as_str(), Some("compare" | "related2")) {
            continue;
        }
        let setup: Vec<Value> = suite["setup"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!({"name": "tx-resource", "resource": read(p.as_str().unwrap())}))
            .collect();
        for test in suite["tests"].as_array().unwrap() {
            let name = test["name"].as_str().unwrap();
            let mut request = read(test["request"].as_str().unwrap());
            request["parameter"]
                .as_array_mut()
                .unwrap()
                .extend(setup.iter().cloned());
            let expected = read(test["response"].as_str().unwrap());
            let (status, got) = app
                .post_fhir("/ValueSet/$compare", request.to_string())
                .await;
            let ok = status == StatusCode::OK && answer(&got) == answer(&expected);
            if NOT_EXPECTED_TO_MATCH.contains(&name) {
                eprintln!("{name} (not expected to match): {status} {got}");
                continue;
            }
            if ok {
                passed += 1;
            } else {
                failed.push(format!("{name}: {status}\n  got  {got}\n  want {expected}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} passed; failed:\n{}",
        passed,
        failed.join("\n")
    );
    assert_eq!(passed, 61 - NOT_EXPECTED_TO_MATCH.len());
}
