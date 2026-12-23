//! Required-binding validation against a terminology server
//! (`HFS_VALIDATION_TERMINOLOGY=remote|remote-only|auto`, `HFS_VALIDATION_TERMINOLOGY_FAIL`).
//!
//! A mock HTS answers `POST /ValueSet/$validate-code`, records every request
//! body, knows a configurable set of value sets and answers `404` +
//! OperationOutcome `not-found` for the rest — what a real server does for an
//! IG value set that was never loaded.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Json;
use axum_test::TestServer;
use helios_persistence::backends::sqlite::SqliteBackend;
use helios_rest::config::ValidationConfig;
use helios_rest::{ServerConfig, create_app_with_config};
use serde_json::{Value, json};
use tokio::net::TcpListener;

#[derive(Clone, Default)]
struct MockHts {
    requests: Arc<Mutex<Vec<Value>>>,
    /// value set url → codes it contains.
    known: Arc<HashMap<String, Vec<String>>>,
    /// code system url → its `content` (`GET /CodeSystem?url=`).
    code_systems: Arc<HashMap<String, String>>,
    /// value set url → its `compose` (`GET /ValueSet?url=`).
    composes: Arc<HashMap<String, Value>>,
    /// Code systems a negative answer blames via `x-caused-by-unknown-system`.
    blame_unknown_system: Option<String>,
    /// Code system a negative answer names via `x-unknown-system`.
    name_unknown_system: Option<String>,
    /// `GET /CodeSystem?url=` fails (500), as in an outage.
    code_system_search_fails: bool,
    /// Code systems `CodeSystem/$validate-code` does not know at all
    /// (UNKNOWN_CODESYSTEM), as a server without BCP-47 support.
    unknown_code_systems: Arc<Vec<String>>,
    /// `GET /CodeSystem?url=` answers only after this long.
    code_system_search_delay_ms: u64,
}

#[derive(serde::Deserialize)]
struct UrlQuery {
    url: String,
}

fn searchset(resources: Vec<Value>) -> Json<Value> {
    Json(json!({
        "resourceType": "Bundle", "type": "searchset", "total": resources.len(),
        "entry": resources.into_iter().map(|r| json!({ "resource": r })).collect::<Vec<_>>()
    }))
}

async fn search_code_systems(
    State(state): State<MockHts>,
    axum::extract::Query(q): axum::extract::Query<UrlQuery>,
) -> Result<Json<Value>, StatusCode> {
    if state.code_system_search_fails {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    if state.code_system_search_delay_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(
            state.code_system_search_delay_ms,
        ))
        .await;
    }
    Ok(searchset(
        state
            .code_systems
            .get(&q.url)
            .map(
                |content| json!({ "resourceType": "CodeSystem", "url": q.url, "content": content }),
            )
            .into_iter()
            .collect(),
    ))
}

async fn search_value_sets(
    State(state): State<MockHts>,
    axum::extract::Query(q): axum::extract::Query<UrlQuery>,
) -> Json<Value> {
    searchset(
        state
            .composes
            .get(&q.url)
            .map(|compose| json!({ "resourceType": "ValueSet", "url": q.url, "version": "1.0.0", "compose": compose }))
            .into_iter()
            .collect(),
    )
}

/// `CodeSystem/$validate-code`: `known` doubles as code system url → codes;
/// an absent code is HTS's `invalid-code` answer.
async fn validate_code_in_system(
    State(state): State<MockHts>,
    Json(body): Json<Value>,
) -> Json<Value> {
    // Not recorded: the request counts above are about value set checks.
    let url = param(&body, "url")
        .and_then(|p| p["valueUri"].as_str())
        .unwrap_or_default()
        .to_string();
    let code = param(&body, "code")
        .and_then(|p| p["valueCode"].as_str())
        .unwrap_or_default()
        .to_string();
    if state.unknown_code_systems.contains(&url) {
        return Json(json!({ "resourceType": "Parameters", "parameter": [
            { "name": "result", "valueBoolean": false },
            { "name": "issues", "resource": { "resourceType": "OperationOutcome", "issue": [{
                "severity": "error", "code": "not-found",
                "extension": [{ "url": "http://hl7.org/fhir/StructureDefinition/operationoutcome-message-id",
                                "valueString": "UNKNOWN_CODESYSTEM" }],
                "details": { "text": format!("A definition for CodeSystem '{url}' could not be found, so the code cannot be validated") }
            }]}}
        ]}));
    }
    let found = state
        .known
        .get(&url)
        .is_some_and(|codes| codes.contains(&code));
    let mut parameter = vec![json!({ "name": "result", "valueBoolean": found })];
    if !found {
        parameter.push(json!({"name": "issues", "resource": {"resourceType": "OperationOutcome",
            "issue": [{"severity": "error", "code": "code-invalid",
                "details": {"coding": [{"system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                                        "code": "invalid-code"}],
                            "text": format!("Unknown code '{code}' in the CodeSystem '{url}'")}}]}}));
    }
    Json(json!({ "resourceType": "Parameters", "parameter": parameter }))
}

fn param<'a>(body: &'a Value, name: &str) -> Option<&'a Value> {
    body["parameter"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
}

async fn validate_code(
    State(state): State<MockHts>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    state.requests.lock().unwrap().push(body.clone());
    let url = param(&body, "url")
        .and_then(|p| p["valueUri"].as_str())
        .unwrap_or_default();
    let Some(codes) = state.known.get(url) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "resourceType": "OperationOutcome",
                "issue": [{ "severity": "error", "code": "not-found",
                            "diagnostics": format!("ValueSet {url} not found") }]
            })),
        );
    };
    let code = param(&body, "code")
        .and_then(|p| p["valueCode"].as_str())
        .or_else(|| param(&body, "coding").and_then(|p| p["valueCoding"]["code"].as_str()))
        .or_else(|| {
            param(&body, "codeableConcept")
                .and_then(|p| p["valueCodeableConcept"]["coding"][0]["code"].as_str())
        })
        .unwrap_or_default();
    let result = codes.iter().any(|c| c == code);
    let mut parameter = vec![json!({ "name": "result", "valueBoolean": result })];
    if let (false, Some(system)) = (result, &state.blame_unknown_system) {
        parameter.push(json!({ "name": "x-caused-by-unknown-system", "valueCanonical": system }));
    }
    if let (false, Some(system)) = (result, &state.name_unknown_system) {
        parameter.push(json!({ "name": "x-unknown-system", "valueCanonical": system }));
    }
    (
        StatusCode::OK,
        Json(json!({ "resourceType": "Parameters", "parameter": parameter })),
    )
}

async fn start_mock_hts(known: &[(&str, &[&str])]) -> (String, Arc<Mutex<Vec<Value>>>) {
    start_mock(MockHts {
        known: Arc::new(
            known
                .iter()
                .map(|(url, codes)| {
                    (
                        url.to_string(),
                        codes.iter().map(|c| c.to_string()).collect(),
                    )
                })
                .collect(),
        ),
        ..MockHts::default()
    })
    .await
}

async fn start_mock(mut state: MockHts) -> (String, Arc<Mutex<Vec<Value>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    state.requests = Arc::clone(&requests);
    let router = Router::new()
        .route(
            "/ValueSet/$validate-code",
            axum::routing::post(validate_code),
        )
        .route("/CodeSystem", axum::routing::get(search_code_systems))
        .route(
            "/CodeSystem/$validate-code",
            axum::routing::post(validate_code_in_system),
        )
        .route("/ValueSet", axum::routing::get(search_value_sets))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (base_url, requests)
}

fn hfs(ts_url: &str, terminology: &str, fail: &str) -> TestServer {
    let backend = SqliteBackend::in_memory().expect("sqlite");
    backend.init_schema().expect("schema");
    let config = ServerConfig {
        terminology_server: Some(ts_url.to_string()),
        validation: ValidationConfig {
            terminology: terminology.to_string(),
            terminology_fail: fail.to_string(),
            // Required bindings only: extensible checks (on by default)
            // would add their own round trips to the request counts below.
            extensible_bindings: "off".to_string(),
            ..Default::default()
        },
        // The outage cases point at a closed port. Linux refuses at once;
        // Windows retries the SYN for about two seconds per connection, and
        // one validation makes several terminology calls, which ran past
        // for_testing()'s 5 s request timeout (408) on windows-latest.
        request_timeout: 60,
        ..ServerConfig::for_testing()
    };
    TestServer::new(create_app_with_config(backend, config)).expect("server")
}

const IG_VS: &str = "http://example.org/ValueSet/marital-status-ig";
const PROFILE: &str = "http://example.org/StructureDefinition/ig-patient";

/// A profile binding `Patient.maritalStatus` (required) to a versioned IG
/// value set — the shape every IG StructureDefinition has.
async fn upload_profile(server: &TestServer) {
    let response = server
        .put("/StructureDefinition/ig-patient")
        .json(&json!({
            "resourceType": "StructureDefinition",
            "id": "ig-patient",
            "url": PROFILE,
            "name": "IgPatient",
            "status": "active",
            "kind": "resource",
            "abstract": false,
            "type": "Patient",
            "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
            "derivation": "constraint",
            "differential": { "element": [
                { "id": "Patient", "path": "Patient" },
                { "id": "Patient.maritalStatus", "path": "Patient.maritalStatus",
                  "binding": { "strength": "required", "valueSet": format!("{IG_VS}|1.0.0") } }
            ] }
        }))
        .await;
    assert!(response.status_code().is_success(), "{}", response.text());
}

fn patient(gender: &str, marital: &str) -> Value {
    json!({
        "resourceType": "Patient",
        "gender": gender,
        "maritalStatus": { "coding": [{ "system": "http://example.org/cs", "code": marital }] }
    })
}

async fn validate(server: &TestServer, resource: &Value, profile: bool) -> Value {
    let path = if profile {
        format!("/Patient/$validate?profile={PROFILE}")
    } else {
        "/Patient/$validate".to_string()
    };
    let response = server.post(&path).json(resource).await;
    response.assert_status_ok();
    response.json()
}

fn binding_issues(outcome: &Value) -> Vec<(String, String, String)> {
    outcome["issue"]
        .as_array()
        .unwrap()
        .iter()
        // `code-invalid`: a verdict; `exception`: the check could not be
        // performed (an outage).
        .filter(|i| i["code"] == "code-invalid" || i["code"] == "exception")
        .map(|i| {
            (
                i["severity"].as_str().unwrap().to_string(),
                i["expression"][0].as_str().unwrap_or_default().to_string(),
                i["details"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

/// `remote`: core bindings are answered by the embedded value sets without a
/// round-trip; IG bindings go to the server with `url` and `valueSetVersion`
/// split out of the `url|version` canonical.
#[tokio::test]
async fn remote_mode_checks_core_bindings_locally_and_splits_versioned_canonicals() {
    let (ts_url, requests) = start_mock_hts(&[(IG_VS, &["M", "S"])]).await;
    let server = hfs(&ts_url, "remote", "open");
    upload_profile(&server).await;

    // Core binding, bogus code: an error (with the HL7 validator's "System
    // URI could not be determined" for a bare code), and the server was
    // never asked.
    let outcome = validate(&server, &patient("unknownx", "M"), false).await;
    let issues = binding_issues(&outcome);
    assert_eq!(issues.len(), 2, "{outcome:#}");
    assert!(
        issues
            .iter()
            .all(|i| i.0 == "error" && i.1 == "Patient.gender")
    );
    assert!(
        requests.lock().unwrap().is_empty(),
        "core bindings never reach HTS"
    );

    // IG binding: one request, split canonical, verdict honoured.
    let outcome = validate(&server, &patient("male", "X"), true).await;
    let issues = binding_issues(&outcome);
    assert_eq!(issues.len(), 1, "{outcome:#}");
    assert_eq!(issues[0].0, "error");
    assert_eq!(issues[0].1, "Patient.maritalStatus");
    {
        let reqs = requests.lock().unwrap();
        assert_eq!(reqs.len(), 1, "{reqs:#?}");
        assert_eq!(param(&reqs[0], "url").unwrap()["valueUri"], IG_VS);
        assert_eq!(
            param(&reqs[0], "valueSetVersion").unwrap()["valueString"],
            "1.0.0"
        );
        assert_eq!(
            param(&reqs[0], "codeableConcept").unwrap()["valueCodeableConcept"]["coding"][0]["code"],
            "X"
        );
    }

    // A valid IG code passes; the verdict is cached per (value set, value).
    let outcome = validate(&server, &patient("male", "M"), true).await;
    assert!(binding_issues(&outcome).is_empty(), "{outcome:#}");
    let outcome = validate(&server, &patient("male", "M"), true).await;
    assert!(binding_issues(&outcome).is_empty(), "{outcome:#}");
    assert_eq!(
        requests.lock().unwrap().len(),
        2,
        "second identical check is served from cache"
    );
}

/// `remote-only`: every required binding goes to the server (the pre-H3
/// behaviour), still with the canonical split.
#[tokio::test]
async fn remote_only_sends_core_bindings_to_the_server() {
    let (ts_url, requests) = start_mock_hts(&[(
        "http://hl7.org/fhir/ValueSet/administrative-gender",
        &["male", "female", "other", "unknown"],
    )])
    .await;
    let server = hfs(&ts_url, "remote-only", "open");

    let outcome = validate(
        &server,
        &json!({ "resourceType": "Patient", "gender": "unknownx" }),
        false,
    )
    .await;
    let issues = binding_issues(&outcome);
    assert_eq!(issues.len(), 2, "{outcome:#}");
    assert!(issues.iter().all(|i| i.0 == "error"));
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 1, "{reqs:#?}");
    assert_eq!(
        param(&reqs[0], "url").unwrap()["valueUri"],
        "http://hl7.org/fhir/ValueSet/administrative-gender"
    );
    assert_eq!(
        param(&reqs[0], "valueSetVersion").unwrap()["valueString"],
        "4.0.1"
    );
}

/// The unresolvable-ValueSet policy: `open` warns, `closed-required` errors
/// on a value set the server does not know but still only warns on an
/// outage, `closed` errors on both.
#[tokio::test]
async fn unknown_value_set_policy_is_explicit() {
    let (ts_url, requests) = start_mock_hts(&[]).await; // knows nothing
    // A port nothing listens on: an outage.
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);

    for (fail, unknown_severity, outage_severity) in [
        ("open", "warning", "warning"),
        ("closed-required", "error", "warning"),
        ("closed", "error", "error"),
    ] {
        let server = hfs(&ts_url, "remote", fail);
        upload_profile(&server).await;
        let outcome = validate(&server, &patient("male", "M"), true).await;
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{fail}: {outcome:#}");
        assert_eq!(issues[0].0, unknown_severity, "{fail}: unknown value set");
        assert_eq!(issues[0].1, "Patient.maritalStatus");
        assert!(
            issues[0].2.contains("could not be performed"),
            "{fail}: {}",
            issues[0].2
        );

        let server = hfs(&dead_url, "remote", fail);
        upload_profile(&server).await;
        let outcome = validate(&server, &patient("male", "M"), true).await;
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{fail}: {outcome:#}");
        assert_eq!(issues[0].0, outage_severity, "{fail}: outage");
    }

    // The unknown value set was asked about once per server instance (three
    // instances above), never once per coded element: the negative answer
    // is cached.
    let server = hfs(&ts_url, "remote", "open");
    upload_profile(&server).await;
    let before = requests.lock().unwrap().len();
    for marital in ["M", "S", "D"] {
        validate(&server, &patient("male", marital), true).await;
    }
    assert_eq!(
        requests.lock().unwrap().len(),
        before + 1,
        "a 404 is remembered for the value set, not retried per code"
    );
}

/// A `404` with an OperationOutcome: the warning names what the server said
/// (here the mock's `diagnostics`), not only the status; the severity is the
/// fail policy's, unchanged.
#[tokio::test]
async fn a_refusal_names_the_servers_reason() {
    let (ts_url, _) = start_mock_hts(&[]).await; // knows nothing
    for (fail, severity) in [("open", "warning"), ("closed-required", "error")] {
        let server = hfs(&ts_url, "remote", fail);
        upload_profile(&server).await;
        let outcome = validate(&server, &patient("male", "M"), true).await;
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{fail}: {outcome:#}");
        assert_eq!(issues[0].0, severity, "{fail}");
        let text = &issues[0].2;
        assert!(text.contains("could not be performed"), "{fail}: {text}");
        assert!(text.contains("returned 404 Not Found"), "{fail}: {text}");
        assert!(
            text.contains(&format!("ValueSet {IG_VS} not found")),
            "{fail}: the server's issue text is missing: {text}"
        );
    }
}

const GENES: &str = "http://www.genenames.org";

fn gene_patient(code: &str) -> Value {
    json!({
        "resourceType": "Patient",
        "maritalStatus": { "coding": [{ "system": GENES, "code": code }] }
    })
}

/// A negative `$validate-code` that only reflects a code system the server
/// has no content for (a `content: not-present` stub such as HGNC in
/// `hl7.terminology`) cannot be checked: a warning, like the HL7 validator's
/// "A definition for CodeSystem … could not be found, so the code cannot be
/// validated" — not an invalid code. An enumerated `include.concept` list is
/// still a real membership answer, and the server can say so itself with
/// `x-caused-by-unknown-system`.
#[tokio::test]
async fn codes_of_contentless_code_systems_cannot_be_checked() {
    let stub = |compose: Value| MockHts {
        known: Arc::new(HashMap::from([(
            IG_VS.to_string(),
            vec!["HGNC:1".to_string()],
        )])),
        code_systems: Arc::new(HashMap::from([(
            GENES.to_string(),
            "not-present".to_string(),
        )])),
        composes: Arc::new(HashMap::from([(IG_VS.to_string(), compose)])),
        ..MockHts::default()
    };

    // The value set takes the whole stub system: unverifiable -> warning.
    let (ts_url, _) = start_mock(stub(json!({ "include": [{ "system": GENES }] }))).await;
    for (fail, severity) in [
        ("open", "warning"),
        ("closed-required", "warning"),
        ("closed", "error"),
    ] {
        let server = hfs(&ts_url, "remote", fail);
        upload_profile(&server).await;
        let outcome = validate(&server, &gene_patient("HGNC:1100"), true).await;
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{fail}: {outcome:#}");
        assert_eq!(issues[0].0, severity, "{fail}: {outcome:#}");
        assert!(
            issues[0].2.contains("could not be performed"),
            "{}",
            issues[0].2
        );
        assert!(issues[0].2.contains(GENES), "{}", issues[0].2);
    }

    // An enumerated list for the same stub system is a real answer: error.
    let (ts_url, _) = start_mock(stub(json!({
        "include": [{ "system": GENES, "concept": [{ "code": "HGNC:1" }] }]
    })))
    .await;
    let server = hfs(&ts_url, "remote", "open");
    upload_profile(&server).await;
    let outcome = validate(&server, &gene_patient("HGNC:1100"), true).await;
    let issues = binding_issues(&outcome);
    assert_eq!(issues.len(), 1, "{outcome:#}");
    assert_eq!(issues[0].0, "error", "{outcome:#}");
    assert!(
        issues[0].2.contains("does not pass validation"),
        "{}",
        issues[0].2
    );

    // A code system with real content: the negative answer stands.
    let (ts_url, _) = start_mock(MockHts {
        code_systems: Arc::new(HashMap::from([(GENES.to_string(), "complete".to_string())])),
        ..stub(json!({ "include": [{ "system": GENES }] }))
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    upload_profile(&server).await;
    let outcome = validate(&server, &gene_patient("HGNC:1100"), true).await;
    assert_eq!(binding_issues(&outcome)[0].0, "error", "{outcome:#}");

    // The server blames an unknown code system itself.
    let (ts_url, _) = start_mock(MockHts {
        blame_unknown_system: Some("http://example.org/cs".to_string()),
        ..MockHts {
            known: Arc::new(HashMap::from([(IG_VS.to_string(), vec!["M".to_string()])])),
            ..MockHts::default()
        }
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    upload_profile(&server).await;
    let outcome = validate(&server, &patient("male", "X"), true).await;
    let issues = binding_issues(&outcome);
    assert_eq!(issues.len(), 1, "{outcome:#}");
    assert_eq!(issues[0].0, "warning", "{outcome:#}");
    assert!(
        issues[0].2.contains("http://example.org/cs"),
        "{}",
        issues[0].2
    );
}

const CURRENCIES: &str = "http://hl7.org/fhir/ValueSet/currencies";
const ISO_4217: &str = "urn:iso:std:iso:4217";

/// `Money.currency` is a bare `code` bound (required) to `currencies`, which
/// takes all of ISO 4217 — a code system no FHIR package carries. A server
/// without its content cannot infer a system for any code and answers
/// `false`; that used to be reported as two errors per Money ("The System URI
/// could not be determined for the code 'USD'…", "…does not pass
/// validation…"), ~100,000 of them in one Synthea load. It is "cannot be
/// checked" (a warning), as for a Coding of a contentless system; with the
/// code system's content on the server a wrong code is still an error.
#[tokio::test]
async fn bare_codes_of_contentless_code_systems_cannot_be_checked() {
    let invoice = |currency: &str| {
        json!({
            "resourceType": "Invoice",
            "status": "issued",
            "totalNet": { "value": 12.5, "currency": currency }
        })
    };
    let check = |server: TestServer, currency: &'static str| async move {
        let response = server
            .post("/Invoice/$validate")
            .json(&invoice(currency))
            .await;
        response.assert_status_ok();
        let outcome: Value = response.json();
        (binding_issues(&outcome), outcome)
    };
    let mock = |content: Option<&str>, compose: Value| MockHts {
        // The server knows the value set and finds no code in it.
        known: Arc::new(HashMap::from([(CURRENCIES.to_string(), Vec::new())])),
        code_systems: Arc::new(
            content
                .map(|c| (ISO_4217.to_string(), c.to_string()))
                .into_iter()
                .collect(),
        ),
        composes: Arc::new(HashMap::from([(CURRENCIES.to_string(), compose)])),
        ..MockHts::default()
    };
    let whole_system = || json!({ "include": [{ "system": ISO_4217 }] });

    // No ISO 4217 at all, or only a `content: not-present` stub: a warning.
    for content in [None, Some("not-present")] {
        let (ts_url, requests) = start_mock(mock(content, whole_system())).await;
        let (issues, outcome) = check(hfs(&ts_url, "remote", "open"), "USD").await;
        assert_eq!(issues.len(), 1, "{content:?}: {outcome:#}");
        assert_eq!(issues[0].0, "warning", "{content:?}: {outcome:#}");
        assert!(issues[0].1.contains("totalNet"), "{}", issues[0].1);
        assert!(
            issues[0].2.contains("could not be performed") && issues[0].2.contains(ISO_4217),
            "{}",
            issues[0].2
        );
        // The question was the bare code with `inferSystem`.
        let asked = requests.lock().unwrap().clone();
        assert!(
            asked.iter().any(|body| {
                param(body, "code").is_some_and(|p| p["valueCode"] == "USD")
                    && param(body, "inferSystem").is_some()
            }),
            "{asked:?}"
        );
    }

    // ISO 4217 with content on the server: "not in the value set" stands.
    let (ts_url, _) = start_mock(mock(Some("complete"), whole_system())).await;
    let (issues, outcome) = check(hfs(&ts_url, "remote", "open"), "XXZ").await;
    assert_eq!(issues.len(), 2, "{outcome:#}");
    assert!(issues.iter().all(|i| i.0 == "error"), "{outcome:#}");
    assert!(
        issues[0].2.contains("System URI could not be determined")
            && issues[1].2.contains("does not pass validation"),
        "{outcome:#}"
    );

    // An enumerated list is a real answer whatever the server holds.
    let (ts_url, _) = start_mock(mock(
        None,
        json!({ "include": [{ "system": ISO_4217, "concept": [{ "code": "EUR" }] }] }),
    ))
    .await;
    let (issues, outcome) = check(hfs(&ts_url, "remote", "open"), "USD").await;
    assert_eq!(issues.len(), 2, "{outcome:#}");
    assert!(issues.iter().all(|i| i.0 == "error"), "{outcome:#}");
}

/// A "no" is only remembered once it is confirmed: while the first
/// validation still asks whether ISO 4217 has content on the server, a
/// second validation of the same `EUR` must not read the unconfirmed "no"
/// from the cache (it drew "not in currencies" errors under concurrent
/// load, `ChargeItemDefinition-device` / `-ebm`).
#[tokio::test]
async fn an_unconfirmed_no_is_not_read_by_a_concurrent_validation() {
    let (ts_url, _) = start_mock(MockHts {
        known: Arc::new(HashMap::from([(CURRENCIES.to_string(), Vec::new())])),
        composes: Arc::new(HashMap::from([(
            CURRENCIES.to_string(),
            json!({ "include": [{ "system": ISO_4217 }] }),
        )])),
        code_system_search_delay_ms: 600,
        ..MockHts::default()
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    let invoice = json!({"resourceType": "Invoice", "status": "issued",
        "totalNet": { "value": 12.5, "currency": "EUR" }});
    let first = server.post("/Invoice/$validate").json(&invoice);
    let second = async {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        server.post("/Invoice/$validate").json(&invoice).await
    };
    let (first, second) = tokio::join!(first, second);
    for response in [first, second] {
        response.assert_status_ok();
        let outcome: Value = response.json();
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{outcome:#}");
        assert_eq!(issues[0].0, "warning", "{outcome:#}");
    }
}

/// A negative answer is "cannot check" only when the code system has no
/// content on the server. When that lookup itself fails, whether the "no" is
/// real is unknown: it is an outage under the failure policy (a warning when
/// open), never an error, and not remembered — the next write asks again.
#[tokio::test]
async fn a_failed_content_lookup_is_an_outage_not_a_no() {
    let (ts_url, requests) = start_mock(MockHts {
        known: Arc::new(HashMap::from([(CURRENCIES.to_string(), Vec::new())])),
        composes: Arc::new(HashMap::from([(
            CURRENCIES.to_string(),
            json!({ "include": [{ "system": ISO_4217 }] }),
        )])),
        code_system_search_fails: true,
        ..MockHts::default()
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    let invoice = json!({"resourceType": "Invoice", "status": "issued",
        "totalNet": { "value": 12.5, "currency": "USD" }});
    for round in 0..2 {
        let response = server.post("/Invoice/$validate").json(&invoice).await;
        response.assert_status_ok();
        let outcome: Value = response.json();
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "round {round}: {outcome:#}");
        assert_eq!(issues[0].0, "warning", "round {round}: {outcome:#}");
        assert!(
            issues[0].2.contains("could not be performed"),
            "{}",
            issues[0].2
        );
        assert_eq!(requests.lock().unwrap().len(), round + 1, "asked again");
    }
}

/// Media types come in the FHIR packages as a `content: not-present` stub,
/// but the server judges them by their grammar: its "no" for `xml` is a real
/// answer (an error), not "cannot check" (official validator 7.0.10: "The
/// value provided ('xml') is not in the value set 'MimeType'").
#[tokio::test]
async fn grammar_code_systems_are_judged_even_as_stubs() {
    const MIMETYPES: &str = "http://hl7.org/fhir/ValueSet/mimetypes";
    let (ts_url, _) = start_mock(MockHts {
        known: Arc::new(HashMap::from([(
            MIMETYPES.to_string(),
            vec!["application/json".to_string()],
        )])),
        code_systems: Arc::new(HashMap::from([(
            "urn:ietf:bcp:13".to_string(),
            "not-present".to_string(),
        )])),
        composes: Arc::new(HashMap::from([(
            MIMETYPES.to_string(),
            json!({ "include": [{ "system": "urn:ietf:bcp:13" }] }),
        )])),
        ..MockHts::default()
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    let document = |content_type: &str| {
        json!({"resourceType": "DocumentReference", "status": "current",
            "content": [{ "attachment": { "contentType": content_type, "url": "http://x" } }]})
    };
    let response = server
        .post("/DocumentReference/$validate")
        .json(&document("application/json"))
        .await;
    let outcome: Value = response.json();
    assert!(binding_issues(&outcome).is_empty(), "{outcome:#}");
    let response = server
        .post("/DocumentReference/$validate")
        .json(&document("xml"))
        .await;
    let outcome: Value = response.json();
    let issues = binding_issues(&outcome);
    assert!(!issues.is_empty(), "{outcome:#}");
    assert!(issues.iter().all(|i| i.0 == "error"), "{outcome:#}");
    assert!(
        issues.iter().all(|i| i.1.contains("contentType")),
        "{outcome:#}"
    );
}

/// A language tag bound (required) to a value set taking all of BCP-47
/// (`all-languages`, R5 `Resource.language`). A server that does not know
/// `urn:ietf:bcp:47` at all infers no system for any tag and answers `false`
/// for `en-AU` too: that is "cannot be checked" (a warning), not two errors.
/// A server that knows BCP-47 is trusted on its grammar: its "no" stands.
#[tokio::test]
async fn language_tags_on_a_server_without_bcp47_cannot_be_checked() {
    const LANGS: &str = "http://example.org/ValueSet/all-langs";
    const BCP47: &str = "urn:ietf:bcp:47";
    let profile = json!({
        "resourceType": "StructureDefinition", "id": "lang-patient",
        "url": "http://example.org/StructureDefinition/lang-patient",
        "name": "LangPatient", "status": "active", "kind": "resource", "abstract": false,
        "type": "Patient", "baseDefinition": "http://hl7.org/fhir/StructureDefinition/Patient",
        "derivation": "constraint",
        "differential": { "element": [
            { "id": "Patient", "path": "Patient" },
            { "id": "Patient.language", "path": "Patient.language",
              "binding": { "strength": "required", "valueSet": LANGS } }
        ] }
    });
    let run = |unknown: bool| {
        let profile = profile.clone();
        async move {
            let (ts_url, _) = start_mock(MockHts {
                known: Arc::new(HashMap::from([(LANGS.to_string(), Vec::new())])),
                composes: Arc::new(HashMap::from([(
                    LANGS.to_string(),
                    json!({ "include": [{ "system": BCP47 }] }),
                )])),
                unknown_code_systems: Arc::new(if unknown {
                    vec![BCP47.to_string()]
                } else {
                    Vec::new()
                }),
                ..MockHts::default()
            })
            .await;
            let server = hfs(&ts_url, "remote", "open");
            let response = server
                .put("/StructureDefinition/lang-patient")
                .json(&profile)
                .await;
            assert!(response.status_code().is_success(), "{}", response.text());
            let response = server
                .post("/Patient/$validate?profile=http://example.org/StructureDefinition/lang-patient")
                .json(&json!({ "resourceType": "Patient", "language": "en-AU" }))
                .await;
            response.assert_status_ok();
            let outcome: Value = response.json();
            (binding_issues(&outcome), outcome)
        }
    };
    let (issues, outcome) = run(true).await;
    assert_eq!(issues.len(), 1, "{outcome:#}");
    assert_eq!(issues[0].0, "warning", "{outcome:#}");
    assert!(issues[0].2.contains(BCP47), "{outcome:#}");

    let (issues, outcome) = run(false).await;
    assert!(!issues.is_empty(), "{outcome:#}");
    assert!(issues.iter().all(|i| i.0 == "error"), "{outcome:#}");
}

/// The mock HTS plus `POST /` (FHIR batch of `ValueSet/$validate-code`
/// entries), recording each batch it receives.
async fn start_batching_mock_hts(
    known: &[(&str, &[&str])],
) -> (String, Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<Value>>>) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let batches = Arc::new(Mutex::new(Vec::new()));
    let state = MockHts {
        requests: Arc::clone(&requests),
        known: Arc::new(
            known
                .iter()
                .map(|(url, codes)| {
                    (
                        url.to_string(),
                        codes.iter().map(|c| c.to_string()).collect(),
                    )
                })
                .collect(),
        ),
        code_systems: Arc::new(HashMap::new()),
        composes: Arc::new(HashMap::new()),
        blame_unknown_system: None,
        name_unknown_system: None,
        code_system_search_fails: false,
        unknown_code_systems: Arc::new(Vec::new()),
        code_system_search_delay_ms: 0,
    };
    let batch_log = Arc::clone(&batches);
    let batch = move |State(state): State<MockHts>, Json(bundle): Json<Value>| {
        let batch_log = Arc::clone(&batch_log);
        async move {
            batch_log.lock().unwrap().push(bundle.clone());
            let mut entries = Vec::new();
            for entry in bundle["entry"].as_array().cloned().unwrap_or_default() {
                // Answered like a single request, but not logged as one.
                let inner = MockHts {
                    requests: Arc::new(Mutex::new(Vec::new())),
                    known: Arc::clone(&state.known),
                    code_systems: Arc::clone(&state.code_systems),
                    composes: Arc::clone(&state.composes),
                    blame_unknown_system: state.blame_unknown_system.clone(),
                    name_unknown_system: state.name_unknown_system.clone(),
                    code_system_search_fails: state.code_system_search_fails,
                    unknown_code_systems: Arc::clone(&state.unknown_code_systems),
                    code_system_search_delay_ms: state.code_system_search_delay_ms,
                };
                let (status, Json(resource)) =
                    validate_code(State(inner), Json(entry["resource"].clone())).await;
                entries.push(json!({
                    "resource": resource,
                    "response": { "status": status.as_u16().to_string() }
                }));
            }
            Json(json!({ "resourceType": "Bundle", "type": "batch-response", "entry": entries }))
        }
    };
    let router = Router::new()
        .route(
            "/ValueSet/$validate-code",
            axum::routing::post(validate_code),
        )
        .route("/", axum::routing::post(batch))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (base_url, requests, batches)
}

/// All bindings of one resource cost one round trip: duplicates are asked
/// once, the rest share a batch Bundle, and answers come back in order.
#[tokio::test]
async fn remote_checks_of_one_resource_share_one_batch() {
    use helios_fhir_validator::{CodedValue, TerminologyProvider};
    let other = "http://example.org/ValueSet/other";
    let (url, singles, batches) =
        start_batching_mock_hts(&[(IG_VS, &["M", "S"]), (other, &["x"])]).await;
    let provider = helios_rest::validation::RemoteTerminologyProvider::new(
        url,
        std::time::Duration::from_secs(5),
    );
    let m = CodedValue::Code("M".into());
    let bad = CodedValue::Code("nope".into());
    let x = CodedValue::Code("x".into());
    let missing = "http://example.org/ValueSet/missing";
    let verdicts = provider
        .validate_codes(&[
            (IG_VS, &m),
            (other, &x),
            (IG_VS, &m),
            (IG_VS, &bad),
            (missing, &x),
        ])
        .await;
    assert!(singles.lock().unwrap().is_empty(), "no single requests");
    let sent = batches.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "one round trip");
    assert_eq!(
        sent[0]["entry"].as_array().unwrap().len(),
        4,
        "the duplicate is asked once"
    );
    assert!(matches!(verdicts[0], Ok(true)));
    assert!(matches!(verdicts[1], Ok(true)));
    assert!(matches!(verdicts[2], Ok(true)));
    assert!(matches!(verdicts[3], Ok(false)));
    let unknown = verdicts[4].as_ref().expect_err("unknown value set");
    assert_eq!(
        unknown.kind(),
        helios_fhir_validator::TerminologyErrorKind::UnknownValueSet
    );

    // Everything is cached now: no further traffic.
    let again = provider.validate_codes(&[(IG_VS, &m), (other, &x)]).await;
    assert!(again.iter().all(|v| matches!(v, Ok(true))));
    assert_eq!(batches.lock().unwrap().len(), 1);
    assert!(singles.lock().unwrap().is_empty());
}

/// A server without the batch endpoint is asked one check at a time.
#[tokio::test]
async fn remote_checks_fall_back_to_single_requests() {
    use helios_fhir_validator::{CodedValue, TerminologyProvider};
    let other = "http://example.org/ValueSet/other";
    let (url, requests) = start_mock_hts(&[(IG_VS, &["M"]), (other, &["x"])]).await;
    let provider = helios_rest::validation::RemoteTerminologyProvider::new(
        url,
        std::time::Duration::from_secs(5),
    );
    let m = CodedValue::Code("M".into());
    let x = CodedValue::Code("y".into());
    let verdicts = provider.validate_codes(&[(IG_VS, &m), (other, &x)]).await;
    assert!(matches!(verdicts[0], Ok(true)));
    assert!(matches!(verdicts[1], Ok(false)));
    assert_eq!(requests.lock().unwrap().len(), 2);
}

/// An unknown code is an error only when the server holds the code system
/// completely: a fragment (or stub) proves nothing about a code it lacks.
#[tokio::test]
async fn unknown_codes_count_only_in_complete_code_systems() {
    let complete = "http://example.org/CodeSystem/complete";
    let fragment = "http://example.org/CodeSystem/fragment";
    let (ts_url, _requests) = start_mock(MockHts {
        known: Arc::new(HashMap::from([
            (complete.to_string(), vec!["a".to_string()]),
            (fragment.to_string(), vec!["a".to_string()]),
        ])),
        code_systems: Arc::new(HashMap::from([
            (complete.to_string(), "complete".to_string()),
            (fragment.to_string(), "fragment".to_string()),
        ])),
        ..MockHts::default()
    })
    .await;
    let server = hfs(&ts_url, "remote", "open");
    let unknown = |outcome: &Value| {
        outcome["issue"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| {
                i["details"]["text"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("Unknown code"))
            })
            .count()
    };
    let obs = |system: &str, code: &str| {
        json!({"resourceType": "Observation", "status": "final",
               "code": {"coding": [{"system": system, "code": code}]}})
    };
    for (system, code, expected) in [(complete, "zz", 1), (complete, "a", 0), (fragment, "zz", 0)] {
        let outcome: Value = server
            .post("/Observation/$validate")
            .json(&obs(system, code))
            .await
            .json();
        assert_eq!(unknown(&outcome), expected, "{system}#{code}: {outcome:#}");
    }
}

/// `mimic`: a code from an unknown code system the value set does not draw
/// on is simply not in the value set (an error, as the HL7 validator says);
/// only when the value set includes that system is membership unknowable.
#[tokio::test]
async fn unknown_systems_outside_the_value_set_are_not_members() {
    const OTHER: &str = "http://example.org/other-cs";
    let mock = |compose: Value| MockHts {
        known: Arc::new(HashMap::from([(
            IG_VS.to_string(),
            vec!["HGNC:1".to_string()],
        )])),
        composes: Arc::new(HashMap::from([(IG_VS.to_string(), compose)])),
        name_unknown_system: Some(OTHER.to_string()),
        ..MockHts::default()
    };
    let patient = json!({
        "resourceType": "Patient",
        "maritalStatus": { "coding": [{ "system": OTHER, "code": "X" }] }
    });
    for (compose, severity) in [
        (json!({ "include": [{ "system": GENES }] }), "error"),
        (json!({ "include": [{ "system": OTHER }] }), "warning"),
    ] {
        let (ts_url, _) = start_mock(mock(compose)).await;
        let server = hfs(&ts_url, "remote", "open");
        upload_profile(&server).await;
        let outcome = validate(&server, &patient, true).await;
        let issues = binding_issues(&outcome);
        assert_eq!(issues.len(), 1, "{outcome:#}");
        assert_eq!(issues[0].0, severity, "{outcome:#}");
    }
}

/// `Bundle-example-PMR`: a large resource's checks go out in chunked
/// batches whose timeout scales with their size, so a server that needs
/// longer than one check's timeout for a whole batch still answers every
/// check — instead of the batch timing out and every check then being
/// fired at the busy server at once.
#[tokio::test]
async fn large_resources_batch_in_chunks_with_scaled_timeouts() {
    use helios_fhir_validator::{CodedValue, TerminologyProvider};
    let codes: Vec<String> = (0..60).map(|i| format!("c{i}")).collect();
    let state = MockHts {
        known: Arc::new(HashMap::from([(IG_VS.to_string(), codes.clone())])),
        ..MockHts::default()
    };
    let singles = Arc::new(Mutex::new(0usize));
    let batch_sizes = Arc::new(Mutex::new(Vec::new()));
    let sizes = Arc::clone(&batch_sizes);
    let batch = move |State(state): State<MockHts>, Json(bundle): Json<Value>| {
        let sizes = Arc::clone(&sizes);
        async move {
            let entries_in = bundle["entry"].as_array().cloned().unwrap_or_default();
            sizes.lock().unwrap().push(entries_in.len());
            // 15 ms per check: a 60-check batch would take 900 ms.
            tokio::time::sleep(std::time::Duration::from_millis(
                15 * entries_in.len() as u64,
            ))
            .await;
            let mut entries = Vec::new();
            for entry in entries_in {
                let (status, Json(resource)) =
                    validate_code(State(state.clone()), Json(entry["resource"].clone())).await;
                entries.push(json!({"resource": resource, "response": {"status": status.as_u16().to_string()}}));
            }
            Json(json!({"resourceType": "Bundle", "type": "batch-response", "entry": entries}))
        }
    };
    let counter = Arc::clone(&singles);
    let single = move |State(state): State<MockHts>, Json(body): Json<Value>| {
        let counter = Arc::clone(&counter);
        async move {
            *counter.lock().unwrap() += 1;
            validate_code(State(state), Json(body)).await
        }
    };
    let router = Router::new()
        .route("/", axum::routing::post(batch))
        .route("/ValueSet/$validate-code", axum::routing::post(single))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    // Per-check timeout 200 ms: below one 60-check batch, above one check.
    let provider = helios_rest::validation::RemoteTerminologyProvider::new(
        url,
        std::time::Duration::from_millis(200),
    );
    let coded: Vec<CodedValue> = codes.iter().map(|c| CodedValue::Code(c.clone())).collect();
    let checks: Vec<(&str, &CodedValue)> = coded.iter().map(|c| (IG_VS, c)).collect();
    let verdicts = provider.validate_codes(&checks).await;
    assert!(
        verdicts.iter().all(|v| matches!(v, Ok(true))),
        "{verdicts:?}"
    );
    assert_eq!(*singles.lock().unwrap(), 0, "no single requests");
    let mut sizes = batch_sizes.lock().unwrap().clone();
    sizes.sort();
    assert_eq!(sizes, vec![10, 25, 25]);
}

/// A batch the server does not answer in time is reported per check as
/// not performed (the validator turns it into a "could not be performed"
/// issue) and is not re-sent check by check to the busy server.
#[tokio::test]
async fn a_timed_out_batch_is_reported_not_refired() {
    use helios_fhir_validator::{CodedValue, TerminologyProvider};
    let singles = Arc::new(Mutex::new(0usize));
    let counter = Arc::clone(&singles);
    let router = Router::new()
        .route(
            "/",
            axum::routing::post(|| async {
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                Json(json!({"resourceType": "Bundle", "type": "batch-response", "entry": []}))
            }),
        )
        .route(
            "/ValueSet/$validate-code",
            axum::routing::post(move || {
                let counter = Arc::clone(&counter);
                async move {
                    *counter.lock().unwrap() += 1;
                    Json(json!({"resourceType": "Parameters", "parameter": [{"name": "result", "valueBoolean": true}]}))
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let provider = helios_rest::validation::RemoteTerminologyProvider::new(
        url,
        std::time::Duration::from_millis(100),
    );
    let (a, b) = (CodedValue::Code("a".into()), CodedValue::Code("b".into()));
    let verdicts = provider.validate_codes(&[(IG_VS, &a), (IG_VS, &b)]).await;
    for v in &verdicts {
        let e = v.as_ref().expect_err("timed out");
        assert!(e.to_string().contains("timed out"), "{e}");
    }
    assert_eq!(*singles.lock().unwrap(), 0);
}

/// `auto` (the default) with a terminology server: remote checking — a
/// binding the core value sets cannot judge goes to the server and its
/// verdict is reported; core bindings stay local.
#[tokio::test]
async fn auto_mode_uses_the_terminology_server_when_one_is_configured() {
    assert_eq!(ValidationConfig::default().terminology, "auto");
    let (ts_url, requests) = start_mock_hts(&[(IG_VS, &["M", "S"])]).await;
    let server = hfs(&ts_url, "auto", "open");
    upload_profile(&server).await;

    let outcome = validate(&server, &patient("man", "X"), true).await;
    let issues = binding_issues(&outcome);
    assert!(
        issues
            .iter()
            .any(|i| i.0 == "error" && i.1 == "Patient.gender"),
        "{outcome:#}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.0 == "error" && i.1 == "Patient.maritalStatus"),
        "the server's verdict on the IG binding is reported: {outcome:#}"
    );
    let reqs = requests.lock().unwrap();
    assert_eq!(reqs.len(), 1, "only the IG binding is asked: {reqs:#?}");
    assert_eq!(param(&reqs[0], "url").unwrap()["valueUri"], IG_VS);
}

/// `auto` without any terminology service: the embedded core value sets
/// still judge core bindings, an IG binding is left alone, and startup does
/// not require a server (unlike an explicit `remote`).
#[tokio::test]
async fn auto_mode_without_a_terminology_server_checks_core_value_sets() {
    let (_unused_ts, requests) = start_mock_hts(&[(IG_VS, &["M", "S"])]).await;
    let backend = SqliteBackend::in_memory().expect("sqlite");
    backend.init_schema().expect("schema");
    let config = ServerConfig {
        terminology_server: None,
        validation: ValidationConfig {
            extensible_bindings: "off".to_string(),
            ..Default::default()
        },
        request_timeout: 60,
        ..ServerConfig::for_testing()
    };
    assert_eq!(config.validation.terminology, "auto");
    if let Err(errors) = config.validate() {
        assert!(
            errors
                .iter()
                .all(|e| !e.contains("HFS_VALIDATION_TERMINOLOGY")),
            "{errors:?}"
        );
    }
    let server = TestServer::new(create_app_with_config(backend, config)).expect("server");
    upload_profile(&server).await;

    let outcome = validate(&server, &patient("man", "X"), true).await;
    let issues = binding_issues(&outcome);
    assert!(
        issues
            .iter()
            .any(|i| i.0 == "error" && i.1 == "Patient.gender"),
        "{outcome:#}"
    );
    assert!(
        !issues
            .iter()
            .any(|i| i.0 == "error" && i.1 == "Patient.maritalStatus"),
        "no service judges the IG binding: {outcome:#}"
    );
    assert!(requests.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------
// HFS_VALIDATION_TERMINOLOGY_FAIL=closed: outages refuse writes
// ---------------------------------------------------------------------

const LOINC: &str = "http://loinc.org";

fn hfs_enforce(ts_url: &str, fail: &str) -> TestServer {
    let backend = SqliteBackend::in_memory().expect("sqlite");
    backend.init_schema().expect("schema");
    let config = ServerConfig {
        terminology_server: Some(ts_url.to_string()),
        validation: ValidationConfig {
            mode: "enforce".to_string(),
            terminology: "remote".to_string(),
            terminology_fail: fail.to_string(),
            extensible_bindings: "off".to_string(),
            ..Default::default()
        },
        request_timeout: 60,
        ..ServerConfig::for_testing()
    };
    TestServer::new(create_app_with_config(backend, config)).expect("server")
}

fn lab(code: &str) -> Value {
    json!({"resourceType": "Observation", "status": "final",
           "code": {"coding": [{"system": LOINC, "code": code}]}})
}

/// A port nothing listens on.
async fn dead_url() -> String {
    let dead = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://127.0.0.1:{}", dead.local_addr().unwrap().port());
    drop(dead);
    url
}

/// The `exception` issues of an outcome: `(severity, text)`.
fn outage_issues(outcome: &Value) -> Vec<(String, String)> {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i["code"] == "exception")
        .map(|i| {
            (
                i["severity"].as_str().unwrap_or_default().to_string(),
                i["details"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

/// `closed` with the terminology server down: every write path refuses a
/// resource with a code only the server can check — POST, PUT, conditional
/// create and update, a transaction (as a whole) and a batch entry — with
/// `503` and one `exception` error naming the server and the cause, and
/// `$validate` reports the same error. A resource whose codes the embedded
/// core value sets judge is still stored, and an open server stores the lab
/// result unchecked (the old posture).
#[tokio::test]
async fn closed_refuses_writes_while_the_terminology_server_is_down() {
    let dead = dead_url().await;
    let server = hfs_enforce(&dead, "closed");
    let host = dead.trim_start_matches("http://");

    let check = |what: &str, status: u16, outcome: &Value| {
        assert_eq!(status, 503, "{what}: {outcome:#}");
        let outages = outage_issues(outcome);
        assert_eq!(outages.len(), 1, "{what}: {outcome:#}");
        assert_eq!(outages[0].0, "error", "{what}");
        let text = &outages[0].1;
        assert!(text.contains("could not be performed"), "{what}: {text}");
        assert!(
            text.contains("terminology server is unavailable"),
            "{what}: {text}"
        );
        assert!(text.contains(host), "{what}: the server is named: {text}");
        assert!(
            text.contains("failed"),
            "{what}: the cause is named: {text}"
        );
    };

    let r = server.post("/Observation").json(&lab("2345-7")).await;
    check("POST", r.status_code().as_u16(), &r.json());
    assert!(
        r.headers().get("retry-after").is_some(),
        "POST: Retry-After"
    );

    let mut put = lab("2345-7");
    put["id"] = json!("obs-1");
    let r = server.put("/Observation/obs-1").json(&put).await;
    check("PUT", r.status_code().as_u16(), &r.json());

    let r = server
        .post("/Observation")
        .add_header("If-None-Exist", "identifier=urn:x|1")
        .json(&lab("2345-7"))
        .await;
    check("conditional create", r.status_code().as_u16(), &r.json());

    let r = server
        .put("/Observation?identifier=urn:x|1")
        .json(&lab("2345-7"))
        .await;
    check("conditional update", r.status_code().as_u16(), &r.json());

    let bundle = |kind: &str| {
        json!({"resourceType": "Bundle", "type": kind, "entry": [{
            "fullUrl": "urn:uuid:7a1c5a6e-0000-4000-8000-000000000001",
            "resource": lab("2345-7"),
            "request": {"method": "POST", "url": "Observation"}
        }]})
    };
    let r = server.post("/").json(&bundle("transaction")).await;
    check("transaction", r.status_code().as_u16(), &r.json());

    let r = server.post("/").json(&bundle("batch")).await;
    r.assert_status_ok();
    let body: Value = r.json();
    let entry = &body["entry"][0]["response"];
    assert!(
        entry["status"]
            .as_str()
            .unwrap_or_default()
            .starts_with("503"),
        "batch entry: {body:#}"
    );
    check("batch entry", 503, &entry["outcome"]);

    let r = server
        .post("/Observation/$validate")
        .json(&lab("2345-7"))
        .await;
    r.assert_status_ok();
    let outcome: Value = r.json();
    let outages = outage_issues(&outcome);
    assert_eq!(outages.len(), 1, "$validate: {outcome:#}");
    assert_eq!(outages[0].0, "error", "$validate: {outcome:#}");

    // Core codes only (Patient.gender): judged offline, stored.
    let r = server
        .post("/Patient")
        .json(&json!({"resourceType": "Patient", "gender": "female"}))
        .await;
    assert_eq!(r.status_code().as_u16(), 201, "{}", r.text());

    // `open`: the same lab result is stored unchecked.
    let open = hfs_enforce(&dead, "open");
    let r = open.post("/Observation").json(&lab("2345-7")).await;
    assert_eq!(r.status_code().as_u16(), 201, "{}", r.text());
}

/// A terminology server that answers every request with `status` (and
/// counts them): HTS behind a Host allow-list that lacks the name HFS calls
/// it by (`421`), a credentials or access refusal (`401`, `403`), or no
/// terminology endpoint at the address (a bare `404`).
async fn start_refusing(status: u16) -> (String, Arc<Mutex<usize>>) {
    let hits = Arc::new(Mutex::new(0usize));
    let counter = Arc::clone(&hits);
    let router = Router::new().fallback(move || {
        let counter = Arc::clone(&counter);
        async move {
            *counter.lock().unwrap() += 1;
            let status = StatusCode::from_u16(status).unwrap();
            if status == StatusCode::NOT_FOUND {
                return (status, String::new());
            }
            (
                status,
                json!({"resourceType": "OperationOutcome", "issue": [{
                    "severity": "error", "code": "forbidden",
                    "diagnostics": "the request names a host this server does not answer to; list the host in HTS_ALLOWED_HOSTS to allow it"
                }]})
                .to_string(),
            )
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (base_url, hits)
}

/// A refusal of the call itself is an outage, not an answer about the code:
/// under `closed` the write is refused with `503` and an `exception` that
/// names the status and what to check — the `421` used to be remembered as
/// "nothing to report" for every Coding, so an unknown LOINC code was stored.
/// It is not cached: the next write asks again.
#[tokio::test]
async fn misrouted_terminology_calls_are_outages_not_verdicts() {
    for (status, said, hint) in [
        (421u16, "421 Misdirected Request", "HTS_ALLOWED_HOSTS"),
        (401, "401 Unauthorized", "HFS_TERMINOLOGY_SERVER_TOKEN"),
        (403, "403 Forbidden", "HFS_TERMINOLOGY_SERVER_TOKEN"),
        (
            404,
            "404 Not Found",
            "no terminology endpoint at this address",
        ),
    ] {
        let (url, hits) = start_refusing(status).await;
        let server = hfs_enforce(&url, "closed");
        for round in 0..2 {
            let before = *hits.lock().unwrap();
            let r = server.post("/Observation").json(&lab("zz-unknown")).await;
            let outcome: Value = r.json();
            assert_eq!(r.status_code().as_u16(), 503, "{status}: {outcome:#}");
            let outages = outage_issues(&outcome);
            assert_eq!(outages.len(), 1, "{status}: {outcome:#}");
            assert_eq!(outages[0].0, "error");
            let text = &outages[0].1;
            assert!(text.contains(said), "{status}: {text}");
            assert!(text.contains(hint), "{status}: {text}");
            assert!(text.contains(&url), "{status}: the server is named: {text}");
            assert!(
                *hits.lock().unwrap() > before,
                "{status} round {round}: asked again, not answered from a cache"
            );
        }
    }

    // A required binding on a bare code (an IG value set) refused with 421:
    // an outage (`exception`), not "value set not found".
    let (url, _) = start_refusing(421).await;
    let server = hfs(&url, "remote", "closed");
    upload_profile(&server).await;
    let outcome = validate(&server, &patient("male", "M"), true).await;
    let outages = outage_issues(&outcome);
    assert_eq!(outages.len(), 1, "{outcome:#}");
    assert_eq!(outages[0].0, "error");
    assert!(outages[0].1.contains("421"), "{}", outages[0].1);
}

/// With the server up, `closed` changes no clinical answer: an unknown code
/// of a complete code system and a code outside a required value set are
/// invalid data (`422`, `code-invalid`), a code system the server does not
/// know is a warning (stored), and a known code is stored.
#[tokio::test]
async fn closed_keeps_clinical_answers_when_the_server_answers() {
    let unknown_system = "http://example.org/CodeSystem/nobody-knows";
    let (ts_url, _) = start_mock(MockHts {
        known: Arc::new(HashMap::from([
            (LOINC.to_string(), vec!["2345-7".to_string()]),
            (IG_VS.to_string(), vec!["M".to_string()]),
        ])),
        code_systems: Arc::new(HashMap::from([(LOINC.to_string(), "complete".to_string())])),
        unknown_code_systems: Arc::new(vec![unknown_system.to_string()]),
        ..MockHts::default()
    })
    .await;
    let server = hfs_enforce(&ts_url, "closed");

    let r = server.post("/Observation").json(&lab("2345-7")).await;
    assert_eq!(r.status_code().as_u16(), 201, "known code: {}", r.text());

    let r = server.post("/Observation").json(&lab("99999-9")).await;
    let outcome: Value = r.json();
    assert_eq!(r.status_code().as_u16(), 422, "unknown code: {outcome:#}");
    assert!(outage_issues(&outcome).is_empty(), "{outcome:#}");
    assert!(
        outcome["issue"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "code-invalid"
                && i["severity"] == "error"
                && i["details"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Unknown code")),
        "{outcome:#}"
    );

    let r = server
        .post("/Observation")
        .json(&json!({"resourceType": "Observation", "status": "final",
                      "code": {"coding": [{"system": unknown_system, "code": "x"}]}}))
        .await;
    let text = r.text();
    assert_eq!(r.status_code().as_u16(), 201, "unknown system: {text}");

    // A code outside a required IG value set: invalid data.
    let validating = hfs(&ts_url, "remote", "closed");
    upload_profile(&validating).await;
    let outcome = validate(&validating, &patient("male", "Q"), true).await;
    assert!(outage_issues(&outcome).is_empty(), "{outcome:#}");
    let issues = binding_issues(&outcome);
    assert!(
        issues
            .iter()
            .any(|i| i.0 == "error" && i.1 == "Patient.maritalStatus"),
        "{outcome:#}"
    );
}
