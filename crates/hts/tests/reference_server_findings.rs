//! Answers found wrong by comparing HTS with HL7's reference terminology
//! server (FHIRsmith), asked over HTTP of *stored* resources on both backends.
//! The HL7 tx-ecosystem suite sends its resources with each request, which HTS
//! answers from an in-memory SQLite store, so it never reaches the PostgreSQL
//! queries.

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

const CS: &str = "http://ref.test/cs";
const CI: &str = "http://ref.test/ci";

fn resources() -> Vec<Value> {
    let vs = |id: &str, compose: Value| {
        json!({"resourceType": "ValueSet", "id": id, "url": format!("http://ref.test/vs/{id}"),
               "version": "1", "status": "active", "compose": compose})
    };
    let by = |p: &str, op: &str, v: &str| json!({"include": [{"system": CS, "filter": [{"property": p, "op": op, "value": v}]}]});
    let property = |code: &str, kind: &str, uri: &str| {
        json!({"code": code, "type": kind,
               "uri": format!("http://hl7.org/fhir/concept-properties#{uri}")})
    };
    vec![
        json!({"resourceType": "CodeSystem", "id": "cs", "url": CS, "version": "1",
            "status": "active", "content": "complete", "language": "en", "caseSensitive": true,
            "hierarchyMeaning": "is-a",
            "property": [property("status", "code", "status"),
                         property("inactive", "boolean", "inactive"),
                         property("notSelectable", "boolean", "notSelectable")],
            "concept": [
                {"code": "group", "display": "Group",
                 "designation": [{"language": "de", "value": "Gruppe"}],
                 "property": [{"code": "notSelectable", "valueBoolean": true}],
                 "concept": [
                    {"code": "apple", "display": "Apple",
                     "designation": [{"language": "de", "value": "Apfel"}]},
                    {"code": "pear", "display": "Pear",
                     "property": [{"code": "inactive", "valueBoolean": true}]}]},
                {"code": "plum", "display": "Plum",
                 "property": [{"code": "status", "valueCode": "retired"}]},
                {"code": "syn", "designation": [{"language": "de", "value": "Synonym"}]}]}),
        json!({"resourceType": "CodeSystem", "id": "ci", "url": CI, "version": "1",
            "status": "active", "content": "complete", "caseSensitive": false,
            "concept": [{"code": "Alpha", "display": "Alpha", "concept": [{"code": "Beta", "display": "Beta"}]}]}),
        // A supplement published under the code system's own url, with a higher version.
        json!({"resourceType": "CodeSystem", "id": "cs-supp", "url": CS, "version": "2",
            "status": "active", "content": "supplement", "supplements": CS,
            "concept": [{"code": "apple", "designation": [{"language": "fr", "value": "Pomme"}]}]}),
        vs("all", json!({"include": [{"system": CS}]})),
        vs(
            "abstract",
            json!({"include": [{"system": CS, "concept": [{"code": "group"}]}]}),
        ),
        vs(
            "twice",
            json!({"include": [
            {"system": CS, "concept": [{"code": "apple"}, {"code": "plum"}]},
            {"system": CS, "filter": [{"property": "concept", "op": "is-a", "value": "group"}]}]}),
        ),
        vs("current", by("inactive", "=", "false")),
        vs("selectable", by("notSelectable", "not-in", "true")),
        vs(
            "no-inactive",
            json!({"inactive": false, "include": [{"system": CS}]}),
        ),
        vs(
            "other-case",
            json!({"include": [{"system": CI, "concept": [{"code": "ALPHA"}]}]}),
        ),
        vs(
            "unknown-version",
            json!({"include": [
            {"system": CS, "version": "9.9"}, {"system": CS}]}),
        ),
        vs("unknown-property", by("colour", "=", "red")),
        vs("without-unknown-property", by("colour", "!=", "red")),
        vs("unknown-operator", by("concept", "resembles", "apple")),
        vs("by-code", by("code", "=", "apple")),
        json!({"resourceType": "ValueSet", "id": "page", "url": "http://ref.test/vs/page",
            "version": "1", "status": "active", "expansion": {"timestamp": "2026-01-01", "total": 3,
            "contains": [{"system": CS, "code": "apple"}]}}),
        json!({"resourceType": "ValueSet", "id": "listed", "url": "http://ref.test/vs/listed",
            "version": "1", "status": "active", "expansion": {"timestamp": "2026-01-01", "total": 1,
            "contains": [{"system": CS, "code": "apple"}]}}),
        vs(
            "imports-page",
            json!({"include": [{"valueSet": ["http://ref.test/vs/page"]}]}),
        ),
        json!({"resourceType": "ConceptMap", "id": "map", "url": "http://ref.test/map", "version": "1",
            "status": "active", "group": [{"source": CS, "target": CI, "element": [
                {"code": "plum", "target": [{"code": "Beta", "equivalence": "equivalent"}]}]}]}),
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

fn string(name: &str, value: &str) -> Value {
    json!({"name": name, "valueString": value})
}

fn yes(name: &str) -> Value {
    json!({"name": name, "valueBoolean": true})
}

/// The codes of an expansion (sorted) and its total.
async fn expand(app: &Router, vs: &str, more: &[Value]) -> (Vec<String>, u64) {
    let mut p = vec![string("url", &format!("http://ref.test/vs/{vs}"))];
    p.extend_from_slice(more);
    let (status, body) = post(app, "ValueSet/$expand", json!(p)).await;
    assert_eq!(status, 200, "{vs}: {body}");
    fn walk(contains: &Value, out: &mut Vec<String>) {
        for c in contains.as_array().into_iter().flatten() {
            out.push(c["code"].as_str().unwrap().to_string());
            walk(&c["contains"], out);
        }
    }
    let mut codes = Vec::new();
    walk(&body["expansion"]["contains"], &mut codes);
    codes.sort();
    let total = body["expansion"]["total"].as_u64().unwrap_or(u64::MAX);
    (codes, total)
}

/// The value of the output parameter `name`.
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

#[tokio::test(flavor = "multi_thread")]
async fn expansions_hold_the_right_members_once() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let codes = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (vs, more, want) in [
            // Listing an abstract code does not list its children.
            ("abstract", vec![], codes(&["group"])),
            ("twice", vec![], codes(&["apple", "group", "pear", "plum"])),
            // A concept without the property is not inactive; status=retired is.
            ("current", vec![], codes(&["apple", "group", "syn"])),
            (
                "selectable",
                vec![],
                codes(&["apple", "pear", "plum", "syn"]),
            ),
            ("no-inactive", vec![], codes(&["apple", "group", "syn"])),
            (
                "all",
                vec![yes("activeOnly")],
                codes(&["apple", "group", "syn"]),
            ),
            (
                "all",
                vec![yes("excludeNotForUI")],
                codes(&["apple", "pear", "plum", "syn"]),
            ),
            ("other-case", vec![], codes(&["Alpha"])),
            // A German user finds the code by the name the expansion shows.
            (
                "all",
                vec![string("filter", "apf"), string("displayLanguage", "de")],
                codes(&["apple"]),
            ),
        ] {
            let (got, total) = expand(app, vs, &more).await;
            assert_eq!(got, want, "{name}: {vs} {more:?}");
            assert_eq!(total, want.len() as u64, "{name}: total of {vs} {more:?}");
        }
        // The page is cut, and the total taken, after the filtering.
        let page = [
            yes("activeOnly"),
            json!({"name": "count", "valueInteger": 2}),
        ];
        let (got, total) = expand(app, "all", &page).await;
        assert_eq!((got.len(), total), (2, 3), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn validation_reports_inactive_codes_and_wrong_displays() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let vs = |id: &str, code: &str| {
            vec![
                string("url", &format!("http://ref.test/vs/{id}")),
                string("system", CS),
                string("code", code),
            ]
        };
        let cs = |code: &str| vec![string("url", CS), string("code", code)];
        let with = |mut p: Vec<Value>, more: Value| {
            p.push(more);
            p
        };
        for (op, p, result, inactive) in [
            ("CodeSystem", cs("apple"), true, false),
            ("CodeSystem", cs("pear"), true, true),
            ("CodeSystem", cs("plum"), true, true),
            ("ValueSet", vs("all", "pear"), true, true),
            (
                "ValueSet",
                with(vs("all", "pear"), yes("activeOnly")),
                false,
                true,
            ),
            // The code has no display, only a German synonym.
            (
                "ValueSet",
                with(vs("all", "syn"), string("display", "Wrong")),
                false,
                false,
            ),
            (
                "ValueSet",
                with(vs("all", "syn"), string("display", "Synonym")),
                true,
                false,
            ),
            // The include that resolves has it, whatever comes before.
            ("ValueSet", vs("unknown-version", "apple"), true, false),
        ] {
            let (status, body) = post(app, &format!("{op}/$validate-code"), json!(p)).await;
            assert_eq!(status, 200, "{name}: {p:?}: {body}");
            assert_eq!(
                out(&body, "result"),
                Some(&json!(result)),
                "{name}: {p:?}: {body}"
            );
            assert_eq!(
                out(&body, "inactive") == Some(&json!(true)),
                inactive,
                "{name}: {p:?}: {body}"
            );
        }
        // Every path that takes a CodeableConcept, or the ValueSet itself.
        let concept = json!({"name": "codeableConcept", "valueCodeableConcept":
            {"coding": [{"system": CS, "code": "pear"}]}});
        let inline = json!({"name": "valueSet", "resource": {"resourceType": "ValueSet",
            "status": "active", "compose": {"include": [{"system": CS}]}}});
        for p in [
            json!([
                string("url", "http://ref.test/vs/all"),
                concept,
                yes("activeOnly")
            ]),
            json!([inline, concept, yes("activeOnly")]),
        ] {
            let (_, body) = post(app, "ValueSet/$validate-code", p.clone()).await;
            assert_eq!(
                out(&body, "result"),
                Some(&json!(false)),
                "{name}: {p}: {body}"
            );
        }
        let wrong = json!([string("url", CS), {"name": "codeableConcept", "valueCodeableConcept":
            {"coding": [{"system": CS, "code": "apple", "display": "Pear"}]}}]);
        let (_, body) = post(app, "CodeSystem/$validate-code", wrong).await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conflicting_version_pins_are_refused_and_checks_are_checks() {
    let (apps, _dir) = apps().await;
    let pin = |name: &str, v: &str| json!({"name": name, "valueCanonical": format!("{CS}|{v}")});
    for (name, app) in &apps {
        let base = [
            string("url", "http://ref.test/vs/all"),
            string("system", CS),
            string("code", "apple"),
        ];
        for op in ["ValueSet/$expand", "ValueSet/$validate-code"] {
            let ask = |more: Vec<Value>| {
                let mut p = base.to_vec();
                p.extend(more);
                json!(p)
            };
            for kind in ["system-version", "force-system-version"] {
                let (status, _) = post(app, op, ask(vec![pin(kind, "1"), pin(kind, "3")])).await;
                assert_eq!(status, 400, "{name}: {op} {kind}");
                let (status, _) = post(app, op, ask(vec![pin(kind, "1"), pin(kind, "1")])).await;
                assert_eq!(status, 200, "{name}: {op} {kind} repeated");
            }
        }
        // `check-system-version` does not choose the version: the one in use fails it.
        let mut p = base.to_vec();
        p.push(pin("check-system-version", "7"));
        let (status, _) = post(app, "ValueSet/$expand", json!(p)).await;
        assert_eq!(status, 400, "{name}");
        let (_, body) = post(app, "ValueSet/$validate-code", json!(p)).await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lookup_subsumes_and_translate() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let lookup = |system: &str, code: &str, lang: &str| {
            json!([
                string("system", system),
                string("code", code),
                string("displayLanguage", lang)
            ])
        };
        let (_, body) = post(app, "CodeSystem/$lookup", lookup(CS, "apple", "de")).await;
        assert_eq!(out(&body, "display"), Some(&json!("Apfel")), "{name}");
        let parts: Vec<&Value> = body["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p.get("part"))
            .collect();
        // The German name is not also the English one, and the parent is German.
        let part = |p: &Value, n: &str| {
            p.as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == n)
                .map(Value::to_string)
        };
        assert!(
            !parts.iter().any(|p| {
                part(p, "language").is_some_and(|l| l.contains("\"en\""))
                    && part(p, "value").is_some_and(|v| v.contains("Apfel"))
            }),
            "{name}: {body}"
        );
        assert!(
            parts
                .iter()
                .any(|p| part(p, "description").is_some_and(|d| d.contains("Gruppe"))),
            "{name}: {body}"
        );
        // Any spelling of a code of a case-insensitive system.
        let (status, body) = post(app, "CodeSystem/$lookup", lookup(CI, "BETA", "en")).await;
        assert_eq!(
            (status, out(&body, "code")),
            (200, Some(&json!("Beta"))),
            "{name}"
        );
        let subsumes = json!([
            string("system", CI),
            string("codeA", "ALPHA"),
            string("codeB", "beta")
        ]);
        let (_, body) = post(app, "CodeSystem/$subsumes", subsumes).await;
        assert_eq!(
            out(&body, "outcome"),
            Some(&json!("subsumes")),
            "{name}: {body}"
        );
        // The first coding has no mapping, the second does.
        let translate = |scope: Option<&str>| {
            let mut p = vec![
                string("url", "http://ref.test/map"),
                json!({"name": "codeableConcept", "valueCodeableConcept": {"coding": [
                    {"system": "http://ref.test/local", "code": "x"}, {"system": CS, "code": "plum"}]}}),
            ];
            p.extend(scope.map(|s| string("targetScope", s)));
            json!(p)
        };
        let (_, body) = post(app, "ConceptMap/$translate", translate(None)).await;
        assert_eq!(out(&body, "result"), Some(&json!(true)), "{name}: {body}");
        // `other-case` has Alpha, not Beta.
        let scope = Some("http://ref.test/vs/other-case");
        let (_, body) = post(app, "ConceptMap/$translate", translate(scope)).await;
        assert_eq!(out(&body, "result"), Some(&json!(false)), "{name}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_modifiers_are_refused_and_code_systems_validate_in_batch() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let vs = |extra: Value| {
            let mut vs = json!({"resourceType": "ValueSet", "status": "active",
                "compose": {"include": [{"system": CS}]}});
            vs.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!([{"name": "valueSet", "resource": vs}])
        };
        for extra in [
            json!({"modifierExtension": [{"url": "http://ref.test/not", "valueBoolean": true}]}),
            json!({"implicitRules": "http://ref.test/rules"}),
        ] {
            let (status, _) = post(app, "ValueSet/$expand", vs(extra.clone())).await;
            assert!((400..500).contains(&status), "{name}: {extra}");
        }
        let one = |code: &str| {
            json!({"name": "validation", "resource": {"resourceType": "Parameters",
                "parameter": [string("code", code)]}})
        };
        let p = json!([string("url", CS), one("apple"), one("nope")]);
        let (status, body) = post(app, "CodeSystem/$batch-validate-code", p).await;
        assert_eq!(status, 200, "{name}: {body}");
        let results: Vec<bool> = body["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"] == "validation")
            .map(|p| out(&p["resource"], "result") == Some(&json!(true)))
            .collect();
        assert_eq!(results, [true, false], "{name}: {body}");
    }
}

/// A question HTS cannot answer is an error, not "nothing" or "no": an unknown
/// property or operator, and a stored expansion that is only a page of one.
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_answered_is_refused() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        for vs in [
            "unknown-property",
            "without-unknown-property",
            "unknown-operator",
            "page",
            "imports-page",
        ] {
            let url = string("url", &format!("http://ref.test/vs/{vs}"));
            for (op, more) in [
                ("ValueSet/$expand", vec![]),
                (
                    "ValueSet/$expand",
                    vec![json!({"name": "count", "valueInteger": 1})],
                ),
                ("ValueSet/$expand", vec![string("filter", "app")]),
                (
                    "ValueSet/$validate-code",
                    vec![string("system", CS), string("code", "plum")],
                ),
            ] {
                let mut p = vec![url.clone()];
                p.extend(more);
                let (status, body) = post(app, op, json!(p)).await;
                assert_eq!(status, 400, "{name}: {op} {p:?}: {body}");
                assert_eq!(body["issue"][0]["code"], "not-supported", "{name}: {body}");
            }
        }
        for vs in ["listed", "by-code"] {
            assert_eq!(expand(app, vs, &[]).await.0, ["apple"], "{name}: {vs}");
        }
    }
}

/// Reading a whole hierarchical CodeSystem page by page ends, and gives every
/// code once.
#[tokio::test(flavor = "multi_thread")]
async fn paging_through_a_code_system_gives_every_code_once() {
    let (apps, _dir) = apps().await;
    for (name, app) in &apps {
        let mut seen = Vec::new();
        for offset in 0.. {
            assert!(offset < 20, "{name}: the pages do not end: {seen:?}");
            let p = json!([
                {"name": "valueSet", "resource": {"resourceType": "ValueSet", "status": "active",
                    "compose": {"include": [{"system": CS}]}}},
                {"name": "count", "valueInteger": 2},
                {"name": "offset", "valueInteger": 2 * offset}]);
            let (status, body) = post(app, "ValueSet/$expand", p).await;
            assert_eq!(status, 200, "{name}: {body}");
            let page = body["expansion"]["contains"].as_array().cloned();
            let page = page.unwrap_or_default();
            if page.is_empty() {
                break;
            }
            assert!(page.len() <= 2, "{name}: {body}");
            seen.extend(page.iter().map(|c| c["code"].as_str().unwrap().to_owned()));
        }
        seen.sort();
        assert_eq!(seen, ["apple", "group", "pear", "plum", "syn"], "{name}");
    }
}

/// Answers are kept in several caches; none may outlive a change of what it was
/// made from.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_shows_in_the_next_answer() {
    async fn send(app: &Router, method: &str, path: &str, body: Value) -> u16 {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/fhir+json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(
            status < 300,
            "{method} {path}: {status} {}",
            String::from_utf8_lossy(&body)
        );
        status
    }
    async fn valid(app: &Router, code: &str) -> Option<bool> {
        let (status, body) = post(
            app,
            "ValueSet/$validate-code",
            json!([
                string("url", "http://ref.test/vs/live"),
                string("system", "http://ref.test/live"),
                string("code", code)
            ]),
        )
        .await;
        (status == 200).then(|| out(&body, "result") == Some(&json!(true)))
    }
    let cs = |codes: &[&str]| {
        json!({"resourceType": "CodeSystem", "id": "live", "url": "http://ref.test/live",
            "version": "1", "status": "active", "content": "complete", "caseSensitive": true,
            "concept": codes.iter().map(|c| json!({"code": c, "display": c})).collect::<Vec<_>>()})
    };
    let vs = |compose: Value| {
        json!({"resourceType": "ValueSet", "id": "live", "url": "http://ref.test/vs/live",
            "version": "1", "status": "active", "compose": compose})
    };
    let whole = json!({"include": [{"system": "http://ref.test/live"}]});
    let one = json!({"include": [{"system": "http://ref.test/live", "concept": [{"code": "b"}]}]});

    #[allow(unused_mut)]
    let mut apps = vec![("default", common::TestApp::with_resource_store().await)];
    #[cfg(feature = "postgres")]
    apps.push(("postgres", common::TestApp::new_pg(true).await));
    for (name, app) in &apps {
        let app = app.router();
        let put_cs = async |codes: &[&str]| {
            let status = send(app, "PUT", "/CodeSystem/live", cs(codes)).await;
            assert!(status < 300, "{name}: {status}");
        };
        let put_vs = async |compose: &Value| {
            let status = send(app, "PUT", "/ValueSet/live", vs(compose.clone())).await;
            assert!(status < 300, "{name}: {status}");
        };
        put_cs(&["a", "b"]).await;
        put_vs(&whole).await;
        // Asked twice: the second answer comes from the caches.
        for _ in 0..2 {
            assert_eq!(valid(app, "a").await, Some(true), "{name}");
            assert_eq!(valid(app, "c").await, Some(false), "{name}");
            assert_eq!(expand(app, "live", &[]).await.0, ["a", "b"], "{name}");
        }
        put_cs(&["a", "b", "c"]).await;
        for _ in 0..2 {
            assert_eq!(valid(app, "c").await, Some(true), "{name}: code added");
            assert_eq!(expand(app, "live", &[]).await.0, ["a", "b", "c"], "{name}");
        }
        put_vs(&one).await;
        for _ in 0..2 {
            assert_eq!(
                valid(app, "a").await,
                Some(false),
                "{name}: value set narrowed"
            );
            assert_eq!(expand(app, "live", &[]).await.0, ["b"], "{name}");
        }
        let status = send(app, "DELETE", "/ValueSet/live", json!({})).await;
        assert!(status < 300, "{name}: {status}");
        let (status, body) = post(
            app,
            "ValueSet/$expand",
            json!([string("url", "http://ref.test/vs/live")]),
        )
        .await;
        assert_eq!(status, 404, "{name}: {body}");
        assert_ne!(valid(app, "b").await, Some(true), "{name}: deleted");
    }
}
