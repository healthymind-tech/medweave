//! The HL7 terminology test suite group `loinc`, replayed in-process against
//! a store that has the full LOINC 2.83 release imported, the way the HL7
//! runner (`validator_cli.jar txTests`) sends it: the suite's setup resources
//! as `tx-resource` parameters on every request, and the answer compared
//! under the runner's rules (`$optional$`, `$external:N$` from the
//! `messages-tx.fhir.org` externals file, other `$…$` markers match any
//! value, array lengths must match, extra properties fail).
//!
//! It needs data no fixture can carry (the LOINC release), so it only runs
//! when pointed at it:
//!
//! - `HTS_LOINC_SUITE_DB` — an SQLite HTS store with LOINC 2.83 imported
//!   (a copy: the backend may migrate it);
//! - `HTS_TX_TESTS_DIR` — the IG's `tests` folder (`test-cases.json`).
//!
//! `HTS_LOINC_SUITE_ONLY` (comma-separated test names) narrows the run;
//! `HTS_LOINC_SUITE_OUT` names a directory to write each failing answer to.
//! Without the variables the test passes without doing anything.

#![cfg(feature = "sqlite")]

use axum::{body::Body, http::Request};
use clap::Parser;
use helios_hts::{backends::SqliteTerminologyBackend, config::HtsConfig, state::AppState};
use serde_json::{Value, json};
use tower::ServiceExt;

const OPERATIONS: &[(&str, &str)] = &[
    ("expand", "/ValueSet/$expand"),
    ("validate-code", "/ValueSet/$validate-code"),
    ("cs-validate-code", "/CodeSystem/$validate-code"),
    ("lookup", "/CodeSystem/$lookup"),
    ("subsumes", "/CodeSystem/$subsumes"),
    ("translate", "/ConceptMap/$translate"),
];

fn read(path: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}")))
        .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The primitive value of a `value[x]` (a Coding by its code).
fn value_key(o: &Value) -> String {
    o.as_object()
        .and_then(|o| o.iter().find(|(k, _)| k.starts_with("value")))
        .map(|(_, v)| match v {
            Value::String(s) => s.clone(),
            Value::Object(c) => c
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            v => v.to_string(),
        })
        .unwrap_or_default()
}

fn part<'a>(p: &'a Value, name: &str) -> Option<&'a Value> {
    p["part"].as_array()?.iter().find(|x| x["name"] == name)
}

/// Sort the answer the way the runner's `TxTesterSorters` does (parameters
/// by name, then properties by code and value, designations by language and
/// value; expansion parameters, contents and their features). The expected
/// files are written in that order.
fn normalize(v: &mut Value) {
    fn desig_key(d: &Value) -> (String, String) {
        (
            d["language"].as_str().unwrap_or_default().to_string(),
            d["value"].as_str().unwrap_or_default().to_string(),
        )
    }
    fn contains(cs: &mut Vec<Value>) {
        cs.sort_by_key(|c| {
            (
                c["system"].as_str().unwrap_or_default().to_string(),
                c["code"].as_str().unwrap_or_default().to_string(),
            )
        });
        for c in cs {
            if let Some(ds) = c.get_mut("designation").and_then(Value::as_array_mut) {
                ds.sort_by_key(desig_key);
            }
            if let Some(ps) = c.get_mut("property").and_then(Value::as_array_mut) {
                ps.sort_by_key(|p| {
                    (
                        p["code"].as_str().unwrap_or_default().to_string(),
                        value_key(p),
                    )
                });
            }
            if let Some(cs) = c.get_mut("contains").and_then(Value::as_array_mut) {
                contains(cs);
            }
        }
    }
    match v["resourceType"].as_str() {
        Some("Parameters") => {
            if let Some(ps) = v.get_mut("parameter").and_then(Value::as_array_mut) {
                ps.sort_by_key(|p| {
                    let name = p["name"].as_str().unwrap_or_default().to_string();
                    let second = match name.as_str() {
                        "property" | "subproperty" => (
                            part(p, "code").map(value_key).unwrap_or_default(),
                            part(p, "value").map(value_key).unwrap_or_default(),
                        ),
                        "designation" => (
                            part(p, "language").map(value_key).unwrap_or_default(),
                            part(p, "value").map(value_key).unwrap_or_default(),
                        ),
                        _ => Default::default(),
                    };
                    (name, second.0.to_lowercase(), second.1.to_lowercase())
                });
            }
        }
        Some("ValueSet") => {
            if let Some(ps) = v
                .pointer_mut("/expansion/parameter")
                .and_then(Value::as_array_mut)
            {
                ps.sort_by_key(|p| {
                    (
                        p["name"].as_str().unwrap_or_default().to_string(),
                        value_key(p),
                    )
                });
            }
            if let Some(ps) = v
                .pointer_mut("/expansion/property")
                .and_then(Value::as_array_mut)
            {
                ps.sort_by_key(|p| p["code"].as_str().unwrap_or_default().to_string());
            }
            if let Some(cs) = v
                .pointer_mut("/expansion/contains")
                .and_then(Value::as_array_mut)
            {
                contains(cs);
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
                // no entry in the externals file: any text
                let Some(want) = self.externals[n].as_str() else {
                    return Ok(());
                };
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
                        None if optional.contains(&k.as_str())
                            || k == "location"
                            || is_optional(ev)
                            || ev.as_array().is_some_and(|a| a.iter().all(is_optional)) => {}
                        None => return Err(format!("{path}: missing property {k}")),
                    }
                }
                for k in ao.keys() {
                    let empty = ao[k].as_array().is_some_and(|a| a.is_empty());
                    if !eo.contains_key(k) && !optional.contains(&k.as_str()) && !empty {
                        return Err(format!("{path}: unexpected property {k}: {}", ao[k]));
                    }
                }
                Ok(())
            }
            (Value::Array(ea), Value::Array(aa)) => {
                let required = ea.iter().filter(|x| !is_optional(x)).count();
                if aa.len() > ea.len() || aa.len() < required {
                    return Err(format!(
                        "{path}: array item count differs: want {}, got {}",
                        ea.len(),
                        aa.len()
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

#[tokio::test(flavor = "multi_thread")]
async fn loinc_suite_matches_the_expected_responses() {
    let (Ok(db), Ok(dir)) = (
        std::env::var("HTS_LOINC_SUITE_DB"),
        std::env::var("HTS_TX_TESTS_DIR"),
    ) else {
        eprintln!("HTS_LOINC_SUITE_DB / HTS_TX_TESTS_DIR not set: skipped");
        return;
    };
    let dir = format!("{}/", dir.trim_end_matches('/'));
    let only: Vec<String> = std::env::var("HTS_LOINC_SUITE_ONLY")
        .map(|s| {
            s.split(',')
                .filter(|n| !n.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let out = std::env::var("HTS_LOINC_SUITE_OUT").ok();

    let config = HtsConfig::parse_from(["hts"]);
    let backend = SqliteTerminologyBackend::new_without_fts_prebuild(&db).expect("open store");
    let state = AppState::new(backend)
        .with_max_expansion_size(config.max_expansion_size)
        .with_max_expansion_size_ceiling(config.max_expansion_size_ceiling)
        .with_auto_supplements(config.auto_supplements);
    let router = helios_hts::server::create_app(&config, state);

    let cases = read(&format!("{dir}test-cases.json"));
    let externals = read(&format!("{dir}messages-tx.fhir.org.json"));
    let suite = cases["suites"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "loinc")
        .unwrap()
        .clone();
    let setup: Vec<Value> = suite["setup"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| read(&format!("{dir}{}", s.as_str().unwrap())))
        .collect();

    let mut failures = Vec::new();
    let mut passed = Vec::new();
    for test in suite["tests"].as_array().unwrap() {
        let name = test["name"].as_str().unwrap();
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        let op = test["operation"].as_str().unwrap();
        let path = OPERATIONS.iter().find(|(o, _)| *o == op).unwrap().1;
        let mut body = read(&format!("{dir}{}", test["request"].as_str().unwrap()));
        for r in &setup {
            body["parameter"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "tx-resource", "resource": r}));
        }
        let req = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/fhir+json")
            .header("accept", "application/fhir+json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let started = std::time::Instant::now();
        let resp = router.clone().oneshot(req).await.unwrap();
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .unwrap();
        let elapsed = started.elapsed();
        let mut actual: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let codes = test["http-code"].as_str().unwrap_or("200");
        let class_ok = |c: &str| match c {
            "4xx" => (400..500).contains(&status),
            _ => (200..300).contains(&status),
        };
        let result = if !codes.split('|').any(class_ok) {
            Err(format!("HTTP {status}"))
        } else {
            let key = if (200..300).contains(&status) {
                "response:200"
            } else {
                "response:4xx"
            };
            let response_name = test
                .get(key)
                .or_else(|| test.get("response"))
                .and_then(Value::as_str)
                .unwrap();
            let expected = read(&format!("{dir}{response_name}"));
            normalize(&mut actual);
            let cmp = Cmp {
                externals: &externals[response_name],
            };
            cmp.node("", &expected, &actual)
        };
        match result {
            Ok(()) => passed.push(name.to_string()),
            Err(e) => {
                if let Some(out) = &out {
                    let _ = std::fs::write(
                        format!("{out}/{name}.json"),
                        serde_json::to_string_pretty(&actual).unwrap(),
                    );
                }
                failures.push(format!("{name} ({elapsed:?}): {e}"));
            }
        }
    }
    eprintln!("PASSED {}: {}", passed.len(), passed.join(" "));
    assert!(
        failures.is_empty(),
        "{} loinc tests failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
