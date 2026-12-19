//! The HL7 terminology test suite group `langcodes` (BCP 47 language tags,
//! `urn:ietf:bcp:47`), replayed in-process the way the HL7 runner
//! (`validator_cli.jar txTests`) sends it: the suite's setup ValueSets as
//! `tx-resource` parameters on every request, and the answer compared with
//! the expected response under the runner's rules — `$optional$` entries
//! may be absent, `$external:N…$` is the text the `messages-tx.fhir.org`
//! externals file gives, `$fragments:a|b$` needs every fragment, other
//! `$…$` markers match any value, array lengths must match and extra
//! properties fail. Parameters, expansion parameters and expansion
//! contents are compared sorted, as the runner sorts them.
//!
//! The fixtures under `tests/fixtures/langcodes/` are copied from
//! HL7/fhir-tx-ecosystem-ig `tests/langcodes` (HL7 FHIR license), with the
//! THO `Languages` value set (`hl7.terminology` 7.1.0) a deployment has
//! imported, which a whole-code-system expansion is based on.
//!
//! Runs on SQLite by default and on PostgreSQL with `HTS_TEST_BACKEND=postgres`.

mod common;

use axum::{body::Body, http::Request};
use common::TestApp;
use serde_json::{Value, json};
use tower::ServiceExt;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/langcodes/");

fn read(name: &str) -> Value {
    let path = format!("{DIR}{name}");
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// `langcodes/x.json` → `x.json`.
fn local(name: &str) -> &str {
    name.strip_prefix("langcodes/").unwrap_or(name)
}

const OPERATIONS: &[(&str, &str)] = &[
    ("expand", "/ValueSet/$expand"),
    ("validate-code", "/ValueSet/$validate-code"),
    ("cs-validate-code", "/CodeSystem/$validate-code"),
    ("lookup", "/CodeSystem/$lookup"),
    ("subsumes", "/CodeSystem/$subsumes"),
];

/// Sort what the runner sorts before comparing.
fn normalize(v: &mut Value) {
    let key = |p: &Value| {
        let name = p["name"].as_str().unwrap_or_default().to_string();
        let value = p
            .as_object()
            .and_then(|o| o.iter().find(|(k, _)| k.starts_with("value")))
            .map(|(_, v)| v.to_string())
            .unwrap_or_default();
        (name, value)
    };
    match v["resourceType"].as_str() {
        Some("Parameters") => {
            if let Some(ps) = v["parameter"].as_array_mut() {
                ps.sort_by_key(|p| p["name"].as_str().unwrap_or_default().to_string());
            }
        }
        Some("ValueSet") => {
            if let Some(ps) = v["expansion"]["parameter"].as_array_mut() {
                ps.sort_by_key(key);
            }
            if let Some(cs) = v["expansion"]["contains"].as_array_mut() {
                cs.sort_by_key(|c| {
                    (
                        c["system"].as_str().unwrap_or_default().to_string(),
                        c["code"].as_str().unwrap_or_default().to_string(),
                    )
                });
            }
        }
        _ => {}
    }
}

fn is_optional(v: &Value) -> bool {
    v.get("$optional$").is_some()
}

struct Cmp<'a> {
    externals: &'a Value,
}

impl Cmp<'_> {
    fn string(&self, path: &str, e: &str, a: &Value) -> Result<(), String> {
        let Some(a) = a.as_str() else {
            return Err(format!("{path}: expected a string, got {a}"));
        };
        if e.len() > 1 && e.starts_with('$') && e.ends_with('$') {
            let inner = &e[1..e.len() - 1];
            if let Some(rest) = inner.strip_prefix("external:") {
                let n = rest.split(':').next().unwrap_or_default();
                let want = self.externals[n]
                    .as_str()
                    .unwrap_or_else(|| panic!("no external {n}"));
                return if a == want {
                    Ok(())
                } else {
                    Err(format!("{path}:\n  want {want:?}\n  got  {a:?}"))
                };
            }
            if let Some(frags) = inner.strip_prefix("fragments:") {
                return match frags.split('|').find(|f| !a.contains(f)) {
                    None => Ok(()),
                    Some(f) => Err(format!("{path}: {a:?} lacks fragment {f:?}")),
                };
            }
            // `$id$`, `$uuid$`, `$instant$`, …: any value
            return Ok(());
        }
        if e == a {
            Ok(())
        } else {
            Err(format!("{path}:\n  want {e:?}\n  got  {a:?}"))
        }
    }

    fn node(&self, path: &str, e: &Value, a: &Value) -> Result<(), String> {
        match (e, a) {
            (Value::String(es), _) => self.string(path, es, a),
            (Value::Object(eo), Value::Object(ao)) => {
                let optional: Vec<&str> = eo
                    .get("$optional-properties$")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                for (k, ev) in eo {
                    if k == "fhir_comments" || k == "$optional-properties$" || k == "$optional$" {
                        continue;
                    }
                    match ao.get(k) {
                        Some(av) => self.node(&format!("{path}.{k}"), ev, av)?,
                        // A property whose items are all optional may be absent.
                        None if optional.contains(&k.as_str())
                            || is_optional(ev)
                            || ev.as_array().is_some_and(|a| a.iter().all(is_optional)) => {}
                        None => return Err(format!("{path}: missing property {k}")),
                    }
                }
                for k in ao.keys() {
                    if !eo.contains_key(k) && !optional.contains(&k.as_str()) {
                        return Err(format!("{path}: unexpected property {k}: {}", ao[k]));
                    }
                }
                Ok(())
            }
            (Value::Array(ea), Value::Array(aa)) => {
                let required = ea.iter().filter(|x| !is_optional(x)).count();
                if aa.len() > ea.len() || aa.len() < required {
                    return Err(format!(
                        "{path}: array item count differs: want {}, got {}: {}",
                        ea.len(),
                        aa.len(),
                        Value::Array(aa.clone())
                    ));
                }
                let mut c = 0;
                for (i, ev) in ea.iter().enumerate() {
                    let at = format!("{path}[{i}]");
                    match aa.get(c).map(|av| self.node(&at, ev, av)) {
                        Some(Ok(())) => c += 1,
                        Some(Err(_)) | None if is_optional(ev) => {}
                        Some(Err(err)) => return Err(err),
                        None => return Err(format!("{at}: missing")),
                    }
                }
                if c < aa.len() {
                    return Err(format!("{path}: unexpected items from {c}"));
                }
                Ok(())
            }
            _ if e == a => Ok(()),
            _ => Err(format!("{path}: want {e}, got {a}")),
        }
    }
}

async fn send(app: &TestApp, test: &Value, setup: &[Value]) -> (u16, Value) {
    let op = test["operation"].as_str().unwrap();
    let path = OPERATIONS
        .iter()
        .find(|(o, _)| *o == op)
        .unwrap_or_else(|| panic!("operation {op}"))
        .1;
    let mut body = read(local(test["request"].as_str().unwrap()));
    for r in setup {
        body["parameter"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "tx-resource", "resource": r}));
    }
    let mut req = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/fhir+json")
        .header("accept", "application/fhir+json");
    if let Some(h) = test.get("header") {
        req = req.header(h["name"].as_str().unwrap(), h["value"].as_str().unwrap());
    }
    let resp = app
        .router()
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn langcodes_suite_matches_the_expected_responses() {
    let app = TestApp::new().await;
    // A deployment has THO imported: the whole code system is based on it.
    let languages = read("tho-ValueSet-Languages.json");
    app.import_bundle_ok(
        &json!({"resourceType": "Bundle", "type": "collection",
                "entry": [{"resource": languages}]})
        .to_string(),
    )
    .await;

    let suite = read("suite.json");
    let externals = read("messages-tx.fhir.org.json");
    let setup: Vec<Value> = suite["setup"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| read(local(s.as_str().unwrap())))
        .collect();
    let mut failures = Vec::new();
    let tests = suite["tests"].as_array().unwrap();
    for test in tests {
        let name = test["name"].as_str().unwrap();
        let response_name = test["response"].as_str().unwrap();
        let (status, mut actual) = send(&app, test, &setup).await;
        let want_4xx = test["http-code"].as_str() == Some("4xx");
        let status_ok = if want_4xx {
            (400..500).contains(&status)
        } else {
            (200..300).contains(&status)
        };
        if !status_ok {
            failures.push(format!("{name}: HTTP {status}: {actual}"));
            continue;
        }
        let mut expected = read(local(response_name));
        normalize(&mut expected);
        normalize(&mut actual);
        let cmp = Cmp {
            externals: &externals[response_name],
        };
        if let Err(e) = cmp.node("", &expected, &actual) {
            failures.push(format!("{name}: {e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} langcodes tests failed:\n{}",
        failures.len(),
        tests.len(),
        failures.join("\n")
    );
}

/// Without the THO `Languages` value set, the whole code system cannot be
/// expanded — said, rather than answered with an empty expansion.
#[tokio::test]
async fn whole_code_system_needs_the_languages_value_set() {
    let app = TestApp::new().await;
    let (status, body) = app
        .post_fhir(
            "/ValueSet/$expand",
            json!({"resourceType": "Parameters", "parameter": [
                {"name": "valueSet", "resource": {"resourceType": "ValueSet", "status": "active",
                 "compose": {"include": [{"system": "urn:ietf:bcp:47"}]}}}]})
            .to_string(),
        )
        .await;
    assert!(status.is_client_error(), "{status}: {body}");
    assert_eq!(body["issue"][0]["code"], "not-supported");
}

/// `$lookup` of a tag, and a display variant accepted by `$validate-code`
/// (HL7 `bugs/validate-lang-case`).
#[tokio::test]
async fn lookup_and_display_variants() {
    let app = TestApp::new().await;
    let (status, body) = app
        .post_fhir(
            "/CodeSystem/$lookup",
            json!({"resourceType": "Parameters", "parameter": [
                {"name": "system", "valueUri": "urn:ietf:bcp:47"},
                {"name": "code", "valueCode": "zh-Hant-TW"}]})
            .to_string(),
        )
        .await;
    assert!(status.is_success(), "{status}: {body}");
    let display = body["parameter"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "display")
        .unwrap();
    assert_eq!(
        display["valueString"],
        "Chinese (Script=Han (Traditional variant), Region=Taiwan, Province of China)"
    );

    let (status, body) = app
        .post_fhir(
            "/CodeSystem/$validate-code",
            json!({"resourceType": "Parameters", "parameter": [
                {"name": "url", "valueUri": "urn:ietf:bcp:47"},
                {"name": "code", "valueCode": "en-us"},
                {"name": "display", "valueString": "English (Region=United States)"}]})
            .to_string(),
        )
        .await;
    assert!(status.is_success(), "{status}: {body}");
    let get = |n: &str| {
        body["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == n)
            .cloned()
    };
    assert_eq!(get("result").unwrap()["valueBoolean"], true);
    assert_eq!(get("normalized-code").unwrap()["valueCode"], "en-US");
    assert!(get("message").is_none());

    let (_, body) = app
        .post_fhir(
            "/CodeSystem/$validate-code",
            json!({"resourceType": "Parameters", "parameter": [
                {"name": "url", "valueUri": "urn:ietf:bcp:47"},
                {"name": "code", "valueCode": "en-US"},
                {"name": "display", "valueString": "French"}]})
            .to_string(),
        )
        .await;
    let result = body["parameter"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "result")
        .unwrap();
    assert_eq!(result["valueBoolean"], false, "{body}");
}

/// A value set's own display and designations of a listed tag are valid
/// displays too (the core `languages` value set lists translations).
#[tokio::test]
async fn value_set_designations_are_valid_displays() {
    let app = TestApp::new().await;
    let validate = |code: &str, display: &str| {
        json!({"resourceType": "Parameters", "parameter": [
            {"name": "valueSet", "resource": {"resourceType": "ValueSet", "url": "http://hts.test/vs/langs",
             "status": "active", "compose": {"include": [{"system": "urn:ietf:bcp:47", "concept": [
                {"code": "de", "display": "German",
                 "designation": [{"language": "de", "value": "Deutsch"}]}]}]}}},
            {"name": "coding", "valueCoding": {"system": "urn:ietf:bcp:47", "code": code, "display": display}}]})
        .to_string()
    };
    let result = |body: &Value| {
        body["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "result")
            .map(|p| p["valueBoolean"].clone())
    };
    let (status, body) = app
        .post_fhir("/ValueSet/$validate-code", validate("de", "Deutsch"))
        .await;
    assert!(status.is_success(), "{status}: {body}");
    assert_eq!(result(&body), Some(json!(true)), "{body}");
    let (_, body) = app
        .post_fhir("/ValueSet/$validate-code", validate("de", "Klingon"))
        .await;
    assert_eq!(result(&body), Some(json!(false)), "{body}");
    // not listed at all
    let (_, body) = app
        .post_fhir("/ValueSet/$validate-code", validate("fr", "French"))
        .await;
    assert_eq!(result(&body), Some(json!(false)), "{body}");
}
