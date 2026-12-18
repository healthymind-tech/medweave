//! Wrong answers found by running the HL7 tx-ecosystem suite against HTS and
//! the reference server (FHIRsmith), checked here on *stored* resources on
//! both backends (the suite itself sends its resources with each request).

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

const CS: &str = "http://find.test/cs";
const VER: &str = "http://find.test/versioned";
const NEEDS: &str = "http://find.test/needs-version";

fn resources() -> Vec<Value> {
    let vs = |id: &str, compose: Value| {
        json!({"resourceType": "ValueSet", "id": id, "url": format!("http://find.test/vs/{id}"),
               "version": "1", "status": "active", "compose": compose})
    };
    let versioned = |v: &str, codes: &[&str]| {
        let concept: Vec<Value> = codes
            .iter()
            .map(|c| json!({"code": c, "display": format!("{c} ({v})")}))
            .collect();
        json!({"resourceType": "CodeSystem", "id": format!("ver-{}", v.replace('.', "-")),
               "url": VER, "version": v, "status": "active", "content": "complete",
               "concept": concept})
    };
    vec![
        json!({"resourceType": "CodeSystem", "id": "cs", "url": CS, "version": "1",
            "status": "active", "content": "complete", "hierarchyMeaning": "is-a",
            "concept": [
                {"code": "parent", "display": "Parent",
                 "concept": [{"code": "child", "display": "Child"}]},
                {"code": "other", "display": "Other"}]}),
        versioned("1.0.0", &["code1", "code2"]),
        versioned("1.2.0", &["code1", "code2", "code3"]),
        json!({"resourceType": "CodeSystem", "id": "needs", "url": NEEDS, "version": "1",
            "status": "active", "content": "complete", "versionNeeded": true,
            "concept": [{"code": "a", "display": "A"}]}),
        // Lists a code the code system does not have.
        vs(
            "enum-bad",
            json!({"include": [{"system": CS, "concept": [{"code": "other"}, {"code": "nope"}]}]}),
        ),
        // A filter on a code the code system does not have, next to a good include.
        vs(
            "isa-bad",
            json!({"include": [
                {"system": CS, "concept": [{"code": "other"}]},
                {"system": CS, "filter": [{"property": "concept", "op": "is-not-a", "value": "nope"}]}]}),
        ),
        // Both versions, less code1 of 1.0.0 only.
        vs(
            "exclude-version",
            json!({"include": [{"system": VER, "version": "1.0.0"}, {"system": VER, "version": "1.2.0"}],
                   "exclude": [{"system": VER, "version": "1.0.0", "concept": [{"code": "code1"}]}]}),
        ),
        vs("needs", json!({"include": [{"system": NEEDS}]})),
        // As exclude-version, but the compose says versionsMatch: the
        // exclusion applies to every version.
        vs(
            "exclude-matched",
            json!({"extension": [{"url": "http://hl7.org/fhir/StructureDefinition/valueset-expansion-parameter",
                                  "extension": [{"url": "name", "valueCode": "versionsMatch"},
                                                {"url": "value", "valueString": "true"}]}],
                   "include": [{"system": VER, "version": "1.0.0"}, {"system": VER, "version": "1.2.0"}],
                   "exclude": [{"system": VER, "version": "1.0.0", "concept": [{"code": "code1"}]}]}),
        ),
        // A system-version default declared by the compose.
        vs(
            "sysver",
            json!({"extension": [{"url": "http://hl7.org/fhir/StructureDefinition/valueset-expansion-parameter",
                                  "extension": [{"url": "name", "valueCode": "system-version"},
                                                {"url": "value", "valueCanonical": format!("{VER}|1.0.0")}]}],
                   "include": [{"system": VER}]}),
        ),
        json!({"resourceType": "CodeSystem", "id": "ci", "url": CI, "version": "1",
            "status": "active", "content": "complete", "caseSensitive": false,
            "concept": [{"code": "Alpha", "display": "Alpha"}, {"code": "Gamma", "display": "Gamma"}]}),
        vs(
            "ci-list",
            json!({"include": [{"system": CI, "concept": [{"code": "Alpha"}]}]}),
        ),
        vs(
            "unknown-version",
            json!({"include": [{"system": VER, "version": "9.9.9"}, {"system": VER}]}),
        ),
        vs(
            "infer-unknown",
            json!({"include": [{"system": CS}, {"system": "http://find.test/missing"}]}),
        ),
        json!({"resourceType": "CodeSystem", "id": "nov", "url": NOV, "status": "active",
            "content": "complete", "concept": [{"code": "a", "display": "A"}]}),
        // `notSelectable` here is the CodeSystem's own property, bound to
        // another uri: not the FHIR notSelectable (abstract) property.
        json!({"resourceType": "CodeSystem", "id": "rebound", "url": REBOUND, "version": "1",
            "status": "active", "content": "complete",
            "property": [{"code": "notSelectable",
                          "uri": "http://hl7.org/fhir/concept-properties#notSelectableX",
                          "type": "boolean"}],
            "concept": [
                {"code": "s", "display": "S", "property": [{"code": "notSelectable", "valueBoolean": false}]},
                {"code": "ns", "display": "NS", "property": [{"code": "notSelectable", "valueBoolean": true}]}]}),
        vs("rebound", json!({"include": [{"system": REBOUND}]})),
        vs(
            "languages",
            json!({"include": [{"system": "urn:ietf:bcp:47"}]}),
        ),
        json!({"resourceType": "ConceptMap", "id": "cm", "url": CM, "version": "1",
            "status": "active",
            "group": [{"source": CS, "target": VER, "element": [
                {"code": "parent", "target": [{"code": "code1", "equivalence": "equivalent"}]},
                {"code": "other", "target": [{"code": "nope", "equivalence": "equivalent"}]}]}]}),
    ]
}

const REBOUND: &str = "http://find.test/rebound";
const CI: &str = "http://find.test/case-insensitive";
const NOV: &str = "http://find.test/no-version";
const CM: &str = "http://find.test/cm";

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

fn string(name: &str, value: &str) -> Value {
    json!({"name": name, "valueString": value})
}

fn vs(id: &str) -> Value {
    string("url", &format!("http://find.test/vs/{id}"))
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
    out(body, "issue")
        .or_else(|| {
            body["parameter"]
                .as_array()?
                .iter()
                .find(|p| p["name"] == "issues")
                .map(|p| &p["resource"])
        })
        .and_then(|oo| oo["issue"].as_array())
        .into_iter()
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

fn codes(body: &Value) -> Vec<String> {
    fn walk(contains: &Value, out: &mut Vec<String>) {
        for c in contains.as_array().into_iter().flatten() {
            out.push(c["code"].as_str().unwrap().to_string());
            walk(&c["contains"], out);
        }
    }
    let mut v = Vec::new();
    walk(&body["expansion"]["contains"], &mut v);
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_specific_exclude_takes_out_only_that_version() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let coding = |v: &str| json!({"name": "coding", "valueCoding": {"system": VER, "version": v, "code": "code1"}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("exclude-version"), coding("1.0.0")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("exclude-version"), coding("1.2.0")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_set_naming_unknown_codes_says_so() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        // $expand: the listed code that is missing is left out, and the
        // expansion says so.
        let (status, body) = post(app, "ValueSet/$expand", json!([vs("enum-bad")])).await;
        assert_eq!(status, 200, "{name}: {body}");
        assert_eq!(codes(&body), ["other"], "{name}");
        let reference = body["expansion"]["extension"][0]["valueReference"]["reference"]
            .as_str()
            .unwrap_or_default();
        assert_eq!(reference, "#oo1", "{name}: {body}");
        let text = body["contained"][0]["issue"][0]["details"]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(
            text.contains("'nope'") && text.contains("not in the expansion"),
            "{name}: {text}"
        );

        // $validate-code of the missing code: not valid, and the value set is
        // reported as invalid.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("enum-bad"), string("system", CS), string("code", "nope")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let ids: Vec<String> = issues(&body).into_iter().map(|(id, _)| id).collect();
        assert!(
            ids.iter().any(|i| i == "VALUESET_INVALID_FOR_VALIDATION"),
            "{name}: {ids:?}"
        );
        // A code the value set has is still valid.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([
                vs("enum-bad"),
                string("system", CS),
                string("code", "other")
            ]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_filter_on_an_unknown_code_matches_nothing() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        // `is-not-a nope` would otherwise take in every code.
        let (status, body) = post(app, "ValueSet/$expand", json!([vs("isa-bad")])).await;
        assert_eq!(status, 200, "{name}: {body}");
        assert_eq!(codes(&body), ["other"], "{name}: {body}");
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("isa-bad"), string("system", CS), string("code", "child")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_versionless_coding_of_a_version_needed_system_is_warned_about() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("needs"), string("system", NEEDS), string("code", "a")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
        let ids: Vec<String> = issues(&body).into_iter().map(|(id, _)| id).collect();
        assert!(
            ids.iter().any(|i| i == "CODESYSTEM_VERSION_NEEDED"),
            "{name}: {ids:?}"
        );
        // With the version: no warning.
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("needs"), json!({"name": "coding", "valueCoding": {"system": NEEDS, "version": "1", "code": "a"}})]),
        )
        .await;
        let ids: Vec<String> = issues(&body).into_iter().map(|(id, _)| id).collect();
        assert!(
            !ids.iter().any(|i| i == "CODESYSTEM_VERSION_NEEDED"),
            "{name}: {ids:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conflicting_version_pins_name_every_version() {
    let (apps, _dir) = apps().await;
    let pin = |name: &str, v: &str| json!({"name": name, "valueCanonical": format!("{VER}|{v}")});
    for (name, app) in &apps {
        let (status, body) = post(
            app,
            "ValueSet/$expand",
            json!([
                vs("exclude-version"),
                pin("system-version", "1.0.0"),
                pin("system-version", "1.2.0")
            ]),
        )
        .await;
        assert_eq!(status, 400, "{name}: {body}");
        let text = body["issue"][0]["details"]["text"]
            .as_str()
            .unwrap_or_default();
        assert_eq!(
            text,
            format!("Multiple default versions found for system {VER}: '1.0.0', '1.2.0'"),
            "{name}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_property_code_bound_to_another_uri_is_not_not_selectable() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (status, body) = post(app, "ValueSet/$expand", json!([vs("rebound")])).await;
        assert_eq!(status, 200, "{name}: {body}");
        let flagged: Vec<&Value> = body["expansion"]["contains"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c.get("abstract").is_some())
            .collect();
        assert!(flagged.is_empty(), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bare_language_tag_is_inferred_for_a_value_set_of_languages() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([
                vs("languages"),
                json!({"name": "inferSystem", "valueBoolean": true}),
                json!({"name": "code", "valueCode": "en-AU"})
            ]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
        assert_eq!(
            out(&body, "system"),
            Some(&json!("urn:ietf:bcp:47")),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_translation_to_a_code_its_system_lacks_is_flagged() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(
            app,
            "ConceptMap/$translate",
            json!([
                string("url", CM),
                json!({"name": "system", "valueUri": CS}),
                json!({"name": "code", "valueCode": "other"})
            ]),
        )
        .await;
        let errors: Vec<&str> = body["parameter"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["name"] == "error")
            .filter_map(|p| p["valueString"].as_str())
            .collect();
        assert_eq!(
            errors,
            [format!(
                "The target code 'nope' is not valid in the code system {VER}"
            )],
            "{name}: {body}"
        );
        // An unknown map is no translation, with an issue saying why.
        let (status, body) = post(
            app,
            "ConceptMap/$translate",
            json!([
                string("url", "http://find.test/no-such-map"),
                json!({"name": "system", "valueUri": CS}),
                json!({"name": "code", "valueCode": "other"})
            ]),
        )
        .await;
        assert_eq!(status, 200, "{name}: {body}");
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert!(
            issues(&body)
                .iter()
                .any(|(id, _)| id == "TRANSLATE_CONCEPTMAP_UNKNOWN"),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_value_set_declaring_versions_match_excludes_from_every_version() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(app, "ValueSet/$expand", json!([vs("exclude-matched")])).await;
        assert!(
            !codes(&body).contains(&"code1".to_string()),
            "{name}: {body}"
        );
        assert!(
            codes(&body).contains(&"code3".to_string()),
            "{name}: {body}"
        );
        let coding = json!({"name": "coding", "valueCoding": {"system": VER, "version": "1.2.0", "code": "code1"}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("exclude-matched"), coding]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_system_version_the_compose_declares_is_the_default() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (_, body) = post(app, "ValueSet/$expand", json!([vs("sysver")])).await;
        assert_eq!(codes(&body), vec!["code1", "code2"], "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_in_another_case_of_a_case_insensitive_system_is_not_unknown() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let coding = json!({"name": "coding", "valueCoding": {"system": CI, "code": "gamma"}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("ci-list"), coding]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert!(
            !issues(&body)
                .iter()
                .any(|(id, _)| id.starts_with("Unknown_Code_in")),
            "{name}: {body}"
        );
        assert_eq!(
            out(&body, "display"),
            Some(&json!("Gamma")),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_code_of_a_versionless_system_is_unknown_code_in() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let coding = json!({"name": "coding", "valueCoding": {"system": NOV, "code": "nope"}});
        let (_, body) = post(app, "CodeSystem/$validate-code", json!([coding])).await;
        let ids: Vec<String> = issues(&body).into_iter().map(|(id, _)| id).collect();
        assert!(
            ids.contains(&"Unknown_Code_in".to_string()),
            "{name}: {body}"
        );
        assert!(
            !ids.contains(&"Unknown_Code_in_Version".to_string()),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_media_type_not_in_its_normal_form_is_noted_and_a_bad_one_explained() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let code = |c: &str| {
            json!([
                string("url", "urn:ietf:bcp:13"),
                json!({"name": "code", "valueCode": c})
            ])
        };
        let (_, body) = post(
            app,
            "CodeSystem/$validate-code",
            code("text/plain; z=1; a=2"),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
        assert_eq!(
            out(&body, "normalized-code"),
            Some(&json!("text/plain; a=2; z=1")),
            "{name}: {body}"
        );
        let (_, body) = post(app, "CodeSystem/$validate-code", code("text /plain")).await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        assert!(
            issues(&body)
                .iter()
                .any(|(_, t)| t.ends_with("the error is at character 5")),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_that_may_be_in_an_unknown_version_cannot_be_said_to_be_in_the_value_set() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let coding = |c: &str| json!({"name": "coding", "valueCoding": {"system": VER, "code": c}});
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("unknown-version"), coding("code1")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
        let (_, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([vs("unknown-version"), coding("zz")]),
        )
        .await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
        let ids: Vec<String> = issues(&body).into_iter().map(|(id, _)| id).collect();
        assert!(
            ids.contains(&"UNKNOWN_CODESYSTEM_VERSION".to_string()),
            "{name}: {body}"
        );
        assert!(
            !ids.contains(&"None_of_the_provided_codes_are_in_the_value_set_one".to_string()),
            "{name}: {body}"
        );
        assert_eq!(
            out(&body, "x-caused-by-unknown-system"),
            Some(&json!(format!("{VER}|9.9.9"))),
            "{name}: {body}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn no_system_is_inferred_when_the_value_set_includes_an_unknown_one() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let (status, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([
                vs("infer-unknown"),
                json!({"name": "code", "valueCode": "other"}),
                json!({"name": "inferSystem", "valueBoolean": true})
            ]),
        )
        .await;
        assert!((400..500).contains(&status), "{name}: {status} {body}");
        assert!(
            body.to_string().contains("http://find.test/missing"),
            "{name}: {body}"
        );
    }
}
