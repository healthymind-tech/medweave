//! More answers that differed from the reference server (FHIRsmith) on the
//! HL7 tx-ecosystem suite, checked on *stored* resources on both backends:
//! value sets made of imports, the code system version a value set implies,
//! displays of codes not in the value set, `systemVersion` with a Coding,
//! pinned supplement versions, and what an expansion echoes.

#![cfg(feature = "sqlite")]

mod common;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use helios_hts::admin::TerminologyAdmin;
use helios_hts::backends::SqliteTerminologyBackend;
use helios_hts::config::HtsConfig;
use helios_hts::import::BundleImportBackend;
use helios_hts::state::AppState;
use helios_hts::traits::TerminologyBackend;
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};
use tower::ServiceExt;

const VER: &str = "http://find2.test/versioned";
const SIMPLE: &str = "http://find2.test/simple";
const MISSING: &str = "http://find2.test/missing";
const SUP: &str = "http://find2.test/supplement";
const LANG: &str = "http://find2.test/lang";
const UCUM: &str = "http://unitsofmeasure.org";

fn resources() -> Vec<Value> {
    let vs = |id: &str, compose: Value| {
        json!({"resourceType": "ValueSet", "id": id, "url": format!("http://find2.test/vs/{id}"),
               "version": "5.0.0", "status": "active", "publisher": "Find Test",
               "compose": compose})
    };
    let import = |id: &str| json!({"valueSet": [format!("http://find2.test/vs/{id}")]});
    let versioned = |v: &str, codes: &[&str]| {
        let concept: Vec<Value> = codes
            .iter()
            .map(|c| json!({"code": c, "display": format!("{c} ({v})")}))
            .collect();
        json!({"resourceType": "CodeSystem", "id": format!("ver-{}", v.replace('.', "-")),
               "url": VER, "version": v, "status": "active", "content": "complete",
               "concept": concept})
    };
    let supplement = |v: &str, value: &str| {
        json!({"resourceType": "CodeSystem", "id": format!("sup-{}", v.replace('.', "-")),
               "url": SUP, "version": v, "status": "active", "content": "supplement",
               "supplements": SIMPLE,
               "concept": [{"code": "code1",
                            "designation": [{"language": "nl", "value": value}]}]})
    };
    vec![
        versioned("1.0.0", &["code1", "code2"]),
        versioned("1.2.0", &["code1", "code2", "code3"]),
        json!({"resourceType": "CodeSystem", "id": "simple", "url": SIMPLE, "version": "0.1.0",
            "status": "active", "content": "complete",
            "concept": [{"code": "code1", "display": "Display 1"},
                        {"code": "code2", "display": "Display 2"}]}),
        vs(
            "unknown-child",
            json!({"include": [{"system": SIMPLE, "version": "9.9.9"}]}),
        ),
        vs("other-child", json!({"include": [{"system": VER}]})),
        vs(
            "group",
            json!({"include": [import("unknown-child"), import("other-child")]}),
        ),
        vs(
            "import-child",
            json!({"include": [{"system": VER, "version": "1.0.0", "concept": [{"code": "code1"}]}]}),
        ),
        vs("import-group", json!({"include": [import("import-child")]})),
        vs(
            "import-group-any",
            json!({"include": [import("import-child"),
                               {"system": VER, "concept": [{"code": "code2"}]}]}),
        ),
        vs("unknown-system", json!({"include": [{"system": MISSING}]})),
        vs(
            "w-bad",
            json!({"include": [{"system": VER, "version": "1"}]}),
        ),
        vs(
            "simple-enum",
            json!({"include": [{"system": SIMPLE, "concept": [{"code": "code1"}]}]}),
        ),
        vs("simple-all", json!({"include": [{"system": SIMPLE}]})),
        supplement("1.0.0", "versie een"),
        supplement("0.9.0", "versie twee"),
        json!({"resourceType": "CodeSystem", "id": "lang", "url": LANG, "version": "1.0.0",
            "language": "en", "status": "active", "content": "complete",
            "concept": [{"code": "hr", "display": "Heart rate"},
                        {"code": "bp", "display": "Blood pressure"}]}),
        json!({"resourceType": "CodeSystem", "id": "lang-es", "url": format!("{LANG}-es"),
            "version": "1.0.0", "language": "es", "status": "active", "content": "supplement",
            "supplements": format!("{LANG}|1.0.0"),
            "extension": [
                {"url": "http://hl7.org/fhir/StructureDefinition/codesystem-supplement-type",
                 "valueCode": "lang-pack"},
                {"url": "http://hl7.org/fhir/StructureDefinition/codesystem-supplement-global",
                 "valueBoolean": true}],
            "concept": [{"code": "hr", "display": "Frecuencia cardiaca"}]}),
        vs("lang-all", json!({"include": [{"system": LANG}]})),
        vs(
            "ucum-canonical",
            json!({"include": [{"system": UCUM,
                                "filter": [{"property": "canonical", "op": "=", "value": "g"}]}]}),
        ),
    ]
}

async fn app<B: TerminologyBackend + BundleImportBackend + TerminologyAdmin + Clone + 'static>(
    backend: B,
) -> Router {
    let entry: Vec<Value> = resources()
        .into_iter()
        .map(|r| json!({"resource": r}))
        .collect();
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": entry});
    let stats = backend
        .import_bundle(
            &TenantContext::system(),
            &serde_json::to_vec(&bundle).unwrap(),
        )
        .await
        .unwrap();
    assert!(stats.errors.is_empty(), "{:?}", stats.errors);
    helios_hts::server::create_app(&HtsConfig::default(), AppState::new(backend))
}

async fn apps() -> (Vec<(&'static str, Router)>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hts.db");
    let sqlite = SqliteTerminologyBackend::new(path.to_str().unwrap()).unwrap();
    #[allow(unused_mut)]
    let mut out = vec![("sqlite", app(sqlite).await)];
    #[cfg(feature = "postgres")]
    {
        let url = common::fresh_pg_database().await;
        let pg = common::pg_hts_backend(&url).await.unwrap();
        out.push(("postgres", app(pg).await));
    }
    (out, dir)
}

async fn post(app: &Router, op: &str, parameter: Value) -> (u16, Value) {
    let body = json!({"resourceType": "Parameters", "parameter": parameter});
    let request = Request::post(format!("/{op}"))
        .header("content-type", "application/fhir+json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn vs(id: &str) -> Value {
    json!({"name": "url", "valueUri": format!("http://find2.test/vs/{id}")})
}

fn coding(system: &str, code: &str) -> Value {
    json!({"name": "coding", "valueCoding": {"system": system, "code": code}})
}

fn out<'a>(body: &'a Value, name: &str) -> Option<&'a Value> {
    let p = body["parameter"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)?;
    p.as_object()?
        .iter()
        .find(|(k, _)| *k != "name")
        .map(|(_, v)| v)
}

/// `(message-id, text)` of every issue of a `$validate-code` answer.
fn issues(body: &Value) -> Vec<(String, String)> {
    body["parameter"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["name"] == "issues")
        .filter_map(|p| p["resource"]["issue"].as_array())
        .flatten()
        .map(|i| {
            let id = i["extension"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["url"].as_str().is_some_and(|u| u.ends_with("message-id")))
                .and_then(|e| e["valueString"].as_str())
                .unwrap_or_default()
                .to_string();
            (
                id,
                i["details"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

fn ids(body: &Value) -> Vec<String> {
    issues(body).into_iter().map(|(id, _)| id).collect()
}

/// A value set of imports, one of them on a version of the code's system
/// that the server does not have: whether the code is in it cannot be said,
/// so the answer names the unknown version - whichever order the imports are
/// in - rather than saying the code is not in the value set.
#[tokio::test(flavor = "multi_thread")]
async fn an_import_on_an_unknown_version_may_hold_the_code() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("group"), coding(SIMPLE, "code1")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert_eq!(
            ids(&body),
            vec!["UNKNOWN_CODESYSTEM_VERSION"],
            "{name}: {body}"
        );
        assert_eq!(
            out(&body, "x-caused-by-unknown-system"),
            Some(&json!(format!("{SIMPLE}|9.9.9"))),
            "{name}: {body}"
        );
        // A code of the other import's system is answered as usual.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("group"), coding(VER, "code2")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
    }
}

/// The version a value set implies through its imports: a versionless code
/// that is not in the value set is looked up there, and reported unknown in
/// it; with another include of the system on no version, no version is
/// implied (and the code exists in the latest).
#[tokio::test(flavor = "multi_thread")]
async fn a_code_is_looked_up_in_the_version_the_imports_imply() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let cc = json!({"name": "codeableConcept",
                        "valueCodeableConcept": {"coding": [{"system": VER, "code": "code3"}]}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("import-group"), cc.clone()]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let unknown: Vec<String> = issues(&body)
            .into_iter()
            .filter(|(id, _)| id == "Unknown_Code_in_Version")
            .map(|(_, t)| t)
            .collect();
        assert_eq!(
            unknown,
            vec![format!(
                "Unknown code 'code3' in the CodeSystem '{VER}' version '1.0.0'"
            )],
            "{name}: {body}"
        );
        assert!(
            out(&body, "message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.contains("version '1.0.0'")),
            "{name}: {body}"
        );
        // Coding form too.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("import-group"), coding(VER, "code3")]),
        )
        .await;
        assert!(
            ids(&body).contains(&"Unknown_Code_in_Version".to_string()),
            "{name}: {body}"
        );
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("import-group-any"), cc]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert!(
            !ids(&body).contains(&"Unknown_Code_in_Version".to_string()),
            "{name}: {body}"
        );
    }
}

/// A coding with a version, of a code system the server does not know: the
/// code system is unknown (no "unknown code in version"), the version given
/// is echoed, and the message says that version is not known either.
#[tokio::test(flavor = "multi_thread")]
async fn a_versioned_coding_of_an_unknown_code_system() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("unknown-system"),
                   {"name": "coding", "valueCoding": {"system": MISSING, "version": "1.0", "code": "x"}}]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert_eq!(ids(&body), vec!["UNKNOWN_CODESYSTEM"], "{name}: {body}");
        assert_eq!(out(&body, "version"), Some(&json!("1.0")), "{name}: {body}");
        assert_eq!(
            out(&body, "message"),
            Some(&json!(format!(
                "A definition for CodeSystem '{MISSING}' could not be found, so the code cannot \
                 be validated; A definition for CodeSystem '{MISSING}' version '1.0' could not be \
                 found, so the code cannot be validated. No versions of this code system are known"
            ))),
            "{name}: {body}"
        );
    }
}

/// A code that is not in the value set but is in its code system: a wrong
/// display is still reported, and the display returned is the code system's.
#[tokio::test(flavor = "multi_thread")]
async fn the_display_of_a_code_not_in_the_value_set_is_checked() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let with_display = |d: &str| json!({"name": "coding", "valueCoding": {"system": SIMPLE, "code": "code2", "display": d}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("simple-enum"), with_display("Wrong")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert_eq!(
            ids(&body),
            vec![
                "None_of_the_provided_codes_are_in_the_value_set_one",
                "Display_Name_for__should_be_one_of__instead_of"
            ],
            "{name}: {body}"
        );
        assert_eq!(
            out(&body, "display"),
            Some(&json!("Display 2")),
            "{name}: {body}"
        );
        // A right display: only the value set says no.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("simple-enum"), with_display("Display 2")]),
        )
        .await;
        assert_eq!(
            ids(&body),
            vec!["None_of_the_provided_codes_are_in_the_value_set_one"],
            "{name}: {body}"
        );
    }
}

/// `systemVersion` is the version of `system`, for the `code` form: a Coding
/// carries its own, so the coding is not reported as being of that version.
#[tokio::test(flavor = "multi_thread")]
async fn system_version_does_not_apply_to_a_coding() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("simple-enum"), coding(SIMPLE, "code2"),
                   {"name": "systemVersion", "valueString": "0.1.0"}]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let text = out(&body, "message").and_then(Value::as_str).unwrap_or("");
        assert!(
            text.contains(&format!("'{SIMPLE}#code2'")),
            "{name}: {body}"
        );
    }
}

/// A value set pinned to a version nobody has, and a check-system-version:
/// no version of the code system was used, so none is reported (nor checked).
#[tokio::test(flavor = "multi_thread")]
async fn no_version_is_reported_when_the_pinned_one_is_unknown() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("w-bad"), coding(VER, "code1"),
                   {"name": "check-system-version", "valueCanonical": format!("{VER}|1.0.x")}]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert_eq!(
            ids(&body),
            vec!["UNKNOWN_CODESYSTEM_VERSION"],
            "{name}: {body}"
        );
        assert_eq!(out(&body, "version"), None, "{name}: {body}");
    }
}

/// `useSupplement` with `url|version` uses that version of the supplement,
/// not the one the store prefers for the url.
#[tokio::test(flavor = "multi_thread")]
async fn use_supplement_pins_the_supplement_version() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        for version in ["0.9.0", "1.0.0"] {
            let (status, body) = post(
                app,
                "ValueSet/$expand",
                json!([vs("simple-all"),
                       {"name": "useSupplement", "valueCanonical": format!("{SUP}|{version}")}]),
            )
            .await;
            assert_eq!(status, 200, "{name}: {body}");
            let used: Vec<&str> = body["expansion"]["parameter"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["name"] == "used-supplement")
                .filter_map(|p| p["valueUri"].as_str())
                .collect();
            assert_eq!(used, vec![format!("{SUP}|{version}")], "{name}: {body}");
        }
    }
}

/// An expansion carries the value set's publisher (part of its definition)
/// only when `includeDefinition=true`.
#[tokio::test(flavor = "multi_thread")]
async fn the_publisher_comes_with_the_definition() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(app, "ValueSet/$expand", json!([vs("simple-all")])).await;
        assert!(body["expansion"].is_object(), "{name}: {body}");
        assert_eq!(body.get("publisher"), None, "{name}: {body}");
        let (_, body) = post(
            app,
            "ValueSet/$expand",
            json!([vs("simple-all"), {"name": "includeDefinition", "valueBoolean": true}]),
        )
        .await;
        assert_eq!(body["publisher"], json!("Find Test"), "{name}: {body}");
    }
}

/// A text filter in another language matches the displays a language pack
/// gives (its `display`, in the pack's language), not only its designations.
#[tokio::test(flavor = "multi_thread")]
async fn a_language_pack_display_matches_a_text_filter() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$expand",
            json!([vs("lang-all"),
                   {"name": "filter", "valueString": "frecuencia"},
                   {"name": "displayLanguage", "valueCode": "es"}]),
        )
        .await;
        let codes: Vec<&str> = body["expansion"]["contains"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c["code"].as_str())
            .collect();
        assert_eq!(codes, vec!["hr"], "{name}: {body}");
    }
}

/// A UCUM unit of another canonical form than the value set requires: the
/// message says which (tx.fhir.org wording).
#[tokio::test(flavor = "multi_thread")]
async fn a_ucum_unit_of_the_wrong_canonical_form() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("ucum-canonical"), {"name": "code", "valueCode": "mL"},
                   {"name": "system", "valueUri": UCUM}]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let message = out(&body, "message").and_then(Value::as_str).unwrap_or("");
        assert!(
            message.starts_with("Code mL has canonical form m3, not g as required; "),
            "{name}: {body}"
        );
    }
}
