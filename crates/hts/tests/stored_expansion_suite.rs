//! The HL7 terminology test suite group `stored-expansion` (value sets that
//! carry an `expansion` of their own), replayed in-process the way the HL7
//! runner (`validator_cli.jar txTests`) sends it, and compared under the
//! runner's rules (see `bcp47_langcodes.rs`, whose comparison this copies).
//!
//! The fixtures under `tests/fixtures/stored-expansion/` are copied from
//! HL7/fhir-tx-ecosystem-ig `tests/stored-expansion` (HL7 FHIR license), with
//! the suite's entry of `test-cases.json` and its `messages-tx.fhir.org.json`
//! texts.
//!
//! Runs on SQLite by default and on PostgreSQL with `HTS_TEST_BACKEND=postgres`.

mod common;

use axum::{body::Body, http::Request};
use common::TestApp;
use serde_json::{Value, json};
use tower::ServiceExt;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/stored-expansion/"
);

fn read(name: &str) -> Value {
    let path = format!("{DIR}{name}");
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// `stored-expansion/x.json` → `x.json`.
fn local(name: &str) -> &str {
    name.strip_prefix("stored-expansion/").unwrap_or(name)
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

/// Tests this replay cannot judge: the runner reads an R4 answer's
/// `expansion.property` extensions back as R5 elements, which the expected
/// response of an expansion of the compose has; this replay compares the R4
/// answer as it is.
const NOT_REPLAYED: &[&str] = &["stored-expansion-compose-available"];

#[tokio::test]
async fn stored_expansion_suite_matches_the_expected_responses() {
    // The runner reads the answers as R4, which has no `expansion.property`.
    helios_hts::wire::pin(Some(helios_hts::wire::WireRelease::R4));
    let app = TestApp::new().await;
    let suite = read("suite.json");
    let externals = read("messages-tx.fhir.org.json");
    let setup: Vec<Value> = suite["setup"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| read(local(s.as_str().unwrap())))
        .collect();
    let mut failures = Vec::new();
    let tests = suite["tests"].as_array().unwrap();
    for test in tests {
        let name = test["name"].as_str().unwrap();
        if NOT_REPLAYED.contains(&name) {
            continue;
        }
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
        "{} of {} stored-expansion tests failed:\n{}",
        failures.len(),
        tests.len(),
        failures.join("\n")
    );
}

/// A version pin for a code system the request does not use — here one stored
/// without concepts to copy, as SNOMED CT is — leaves the request on its
/// `tx-resource` overlay: the supplied code system is still found
/// (`stored-expansion-validate-version-other-system` against a server with
/// SNOMED CT loaded).
#[tokio::test]
async fn an_unrelated_version_pin_keeps_the_supplied_resources() {
    let app = TestApp::new().await;
    app.import_bundle_ok(
        &json!({"resourceType": "Bundle", "type": "collection", "entry": [{"resource": {
            "resourceType": "CodeSystem", "url": "http://hts.test/cs/release-files",
            "version": "1", "status": "active", "content": "complete"}}]})
        .to_string(),
    )
    .await;
    let mut body = read("validate-version-other-system-request.json");
    for p in body["parameter"].as_array_mut().unwrap() {
        if p["name"] == "system-version" {
            *p = json!({"name": "system-version",
                        "valueCanonical": "http://hts.test/cs/release-files|1"});
        }
    }
    let (status, body) = app
        .post_fhir("/ValueSet/$validate-code", body.to_string())
        .await;
    assert!(status.is_success(), "{status}: {body}");
    let result = body["parameter"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "result")
        .unwrap();
    assert_eq!(result["valueBoolean"], true, "{body}");
}
