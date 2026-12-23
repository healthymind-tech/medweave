//! The built-in code systems (`helios_hts::builtin_systems`): ISO 4217,
//! ISO 3166 and the IANA time zones are written to the store by the bootstrap
//! sync, once (the ledger keeps a restart from rewriting them), and then
//! answer `$validate-code`, `$lookup`, `$expand` and `CodeSystem` search like
//! any imported code system. FHIR core binds `Money.currency` (required) to
//! all of ISO 4217, which no FHIR package carries.

#![cfg(feature = "sqlite")]

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use helios_hts::backends::SqliteTerminologyBackend;
use helios_hts::config::HtsConfig;
use helios_hts::import::BundleImportBackend;
use helios_hts::state::AppState;
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};
use tower::ServiceExt;

const ISO_4217: &str = "urn:iso:std:iso:4217";
const ISO_3166: &str = "urn:iso:std:iso:3166";
const TIME_ZONES: &str = "https://www.iana.org/time-zones";

async fn seeded_backend() -> SqliteTerminologyBackend {
    let backend = SqliteTerminologyBackend::in_memory().unwrap();
    // No bootstrap directory: the built-in systems are written regardless.
    helios_hts::bootstrap::bootstrap_sync_sqlite(&backend, &HtsConfig::default())
        .await
        .unwrap();
    backend
}

fn count(backend: &SqliteTerminologyBackend, sql: &str) -> i64 {
    let conn = backend.pool().get().unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn app(backend: SqliteTerminologyBackend) -> Router {
    use helios_persistence::backends::sqlite::SqliteBackend;
    let hts_pool = backend.pool().clone();
    let resource_store = SqliteBackend::in_memory().unwrap();
    resource_store.init_schema().unwrap();
    let state = AppState::new(backend)
        .with_resource_store(resource_store)
        .with_hts_pool(hts_pool);
    helios_hts::server::create_app(&HtsConfig::default(), state)
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/fhir+json")
        .header("accept", "application/fhir+json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn param<'a>(body: &'a Value, name: &str) -> Option<&'a Value> {
    body["parameter"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
}

fn result(body: &Value) -> Option<bool> {
    param(body, "result")?["valueBoolean"].as_bool()
}

/// `ValueSet/$validate-code` of a bare code, as the HFS validator asks for a
/// `code` element (`Money.currency`): the system is inferred from the value set.
async fn validate_bare_code(app: &Router, value_set: &str, version: &str, code: &str) -> Value {
    let (status, body) = call(
        app,
        "POST",
        "/ValueSet/$validate-code",
        Some(json!({"resourceType": "Parameters", "parameter": [
            {"name": "url", "valueUri": value_set},
            {"name": "valueSetVersion", "valueString": version},
            {"name": "inferSystem", "valueBoolean": true},
            {"name": "code", "valueCode": code}
        ]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn bootstrap_writes_them_once_and_again_when_the_tables_change() {
    let backend = seeded_backend().await;
    for url in [ISO_4217, ISO_3166, TIME_ZONES] {
        assert_eq!(
            count(
                &backend,
                &format!(
                    "SELECT COUNT(*) FROM code_systems WHERE url = '{url}' AND content = 'complete'"
                )
            ),
            1,
            "{url}"
        );
    }
    let hash = helios_hts::builtin_systems::signature(&helios_hts::builtin_systems::bundle());
    assert_eq!(
        count(
            &backend,
            &format!(
                "SELECT COUNT(*) FROM bootstrap_imports WHERE path = '{}' AND content_hash = '{hash}'",
                helios_hts::builtin_systems::LEDGER_KEY
            )
        ),
        1
    );

    // An operator deleted one: a restart with the same tables leaves it gone.
    backend
        .pool()
        .get()
        .unwrap()
        .execute("DELETE FROM code_systems WHERE url = ?1", [ISO_3166])
        .unwrap();
    helios_hts::bootstrap::bootstrap_sync_sqlite(&backend, &HtsConfig::default())
        .await
        .unwrap();
    let iso_3166_rows = format!("SELECT COUNT(*) FROM code_systems WHERE url = '{ISO_3166}'");
    assert_eq!(count(&backend, &iso_3166_rows), 0);

    // Tables changed (an upgrade): written again.
    backend
        .pool()
        .get()
        .unwrap()
        .execute(
            "UPDATE bootstrap_imports SET content_hash = 'older' WHERE path = ?1",
            [helios_hts::builtin_systems::LEDGER_KEY],
        )
        .unwrap();
    helios_hts::bootstrap::bootstrap_sync_sqlite(&backend, &HtsConfig::default())
        .await
        .unwrap();
    assert_eq!(count(&backend, &iso_3166_rows), 1);
}

#[tokio::test]
async fn currencies_answer_validate_code_lookup_expand_and_search() {
    let backend = seeded_backend().await;
    // The R4 core `currencies` ValueSet, as hl7.fhir.r4.core ships it.
    backend
        .import_bundle(
            &TenantContext::system(),
            json!({"resourceType": "Bundle", "type": "collection", "entry": [{"resource": {
                "resourceType": "ValueSet", "id": "currencies",
                "url": "http://hl7.org/fhir/ValueSet/currencies", "version": "4.0.1",
                "status": "active",
                "compose": {"include": [{"system": ISO_4217}]}
            }}]})
            .to_string()
            .as_bytes(),
        )
        .await
        .unwrap();
    let app = app(backend);
    let currencies = "http://hl7.org/fhir/ValueSet/currencies";

    for code in ["USD", "TWD", "EUR", "XXX"] {
        let body = validate_bare_code(&app, currencies, "4.0.1", code).await;
        assert_eq!(result(&body), Some(true), "{code}: {body}");
        assert_eq!(param(&body, "system").unwrap()["valueUri"], ISO_4217);
    }
    for code in ["XXX-bogus", "usd", "DEM"] {
        let body = validate_bare_code(&app, currencies, "4.0.1", code).await;
        assert_eq!(result(&body), Some(false), "{code}: {body}");
        // A real "no": the server knows the code system.
        assert!(
            param(&body, "x-caused-by-unknown-system").is_none(),
            "{body}"
        );
    }

    // A Coding with the display tx.fhir.org gives, or the official ISO name.
    for display in ["New Taiwan dollar", "New Taiwan Dollar"] {
        let (_, body) = call(
            &app,
            "GET",
            &format!(
                "/CodeSystem/$validate-code?url={ISO_4217}&code=TWD&display={}",
                display.replace(' ', "%20")
            ),
            None,
        )
        .await;
        assert_eq!(result(&body), Some(true), "{display}: {body}");
    }

    // The HFS validator tells "not in the value set" from "cannot check" by
    // whether the server holds a complete CodeSystem.
    let (status, bundle) = call(
        &app,
        "GET",
        &format!("/CodeSystem?url={ISO_4217}&_elements=url,version,content"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    assert_eq!(bundle["entry"][0]["resource"]["content"], "complete");

    // $lookup: display, decimals, and the retired status of a withdrawn code.
    let (status, body) = call(
        &app,
        "GET",
        &format!("/CodeSystem/$lookup?system={ISO_4217}&code=JPY&property=decimals"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        param(&body, "display").unwrap()["valueString"],
        "Japanese yen"
    );
    assert!(body.to_string().contains("\"valueInteger\":0"), "{body}");
    let body = validate_bare_code(&app, currencies, "4.0.1", "HRK").await;
    assert!(
        body.to_string().contains("retired") || param(&body, "inactive").is_some(),
        "{body}"
    );

    // $expand of the whole value set, and a filter on the decimals property.
    let (status, body) = call(
        &app,
        "GET",
        &format!("/ValueSet/$expand?url={currencies}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let total = body["expansion"]["total"].as_u64().unwrap();
    assert!(total > 170, "{total}");
    let (status, body) = call(
        &app,
        "POST",
        "/ValueSet/$expand",
        Some(
            json!({"resourceType": "Parameters", "parameter": [{"name": "valueSet", "resource": {
                "resourceType": "ValueSet", "status": "active",
                "compose": {"include": [{"system": ISO_4217,
                    "filter": [{"property": "decimals", "op": "=", "value": "0"}]}]}
            }}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let codes: Vec<&str> = body["expansion"]["contains"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["code"].as_str())
        .collect();
    assert!(
        codes.contains(&"JPY") && codes.contains(&"KRW"),
        "{codes:?}"
    );
    assert!(!codes.contains(&"USD"), "{codes:?}");
}

#[tokio::test]
async fn countries_and_time_zones_answer_like_the_reference_server() {
    let app = app(seeded_backend().await);

    // HL7 tx-ecosystem suite, bugs/validate-3166-a: a user-assigned code.
    let (_, body) = call(
        &app,
        "GET",
        &format!("/CodeSystem/$validate-code?url={ISO_3166}&code=XY"),
        None,
    )
    .await;
    assert_eq!(result(&body), Some(true), "{body}");
    assert_eq!(
        param(&body, "display").unwrap()["valueString"],
        "User-assigned"
    );
    assert_eq!(param(&body, "version").unwrap()["valueString"], "2018");

    for code in ["TW", "TWN", "158"] {
        let (_, body) = call(
            &app,
            "GET",
            &format!("/CodeSystem/$validate-code?url={ISO_3166}&code={code}"),
            None,
        )
        .await;
        assert_eq!(result(&body), Some(true), "{code}: {body}");
        assert_eq!(
            param(&body, "display").unwrap()["valueString"],
            "Taiwan, Province of China"
        );
    }
    let (_, body) = call(
        &app,
        "GET",
        &format!("/CodeSystem/$validate-code?url={ISO_3166}&code=Q1"),
        None,
    )
    .await;
    assert_eq!(result(&body), Some(false), "{body}");

    // HL7 tx-ecosystem suite, bugs/expand-country-codes: all 815 codes.
    let (status, body) = call(
        &app,
        "POST",
        "/ValueSet/$expand",
        Some(
            json!({"resourceType": "Parameters", "parameter": [{"name": "valueSet", "resource": {
            "resourceType": "ValueSet", "status": "active",
            "compose": {"include": [{"system": ISO_3166}]}
        }}, {"name": "count", "valueInteger": 1}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["expansion"]["total"], 815, "{body}");

    for (code, ok) in [
        ("Asia/Taipei", true),
        ("UTC", true),
        ("Mars/Olympus_Mons", false),
    ] {
        let (_, body) = call(
            &app,
            "GET",
            &format!("/CodeSystem/$validate-code?url={TIME_ZONES}&code={code}"),
            None,
        )
        .await;
        assert_eq!(result(&body), Some(ok), "{code}: {body}");
    }
}
