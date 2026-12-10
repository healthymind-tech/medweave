//! The endpoint switcher (`GET /ui/e/{ep}/switch?from=…`) end to end
//! through the mounted router, against a stub FHIR server standing in for
//! the UI's loopback self-call: the landing address, the toast cookie and
//! the sidebar endpoint cookie for every Resources page state, an old
//! unscoped data address, and pages that carry other endpoint-specific ids.
//!
//! The stub answers per `X-Tenant-ID` (the manager runs with tenant-header
//! routing here): `default` holds Patient/p1 and Observation/o1, `sandbox`
//! holds only Patient/sp1.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, Uri, header};
use axum::response::IntoResponse;
use helios_endpoints::{
    Actor, EndpointName, EndpointRegistry, EndpointSpec, EndpointStore, FhirRelease,
    MemoryEndpointStore,
};
use helios_ui::manager::{EndpointRouting, ManagerRuntime, StoreBackend, set_manager};
use tower::ServiceExt;

/// The stub FHIR API: reads and `_summary=count` searches per tenant.
async fn stub_fhir(uri: Uri, headers: HeaderMap) -> axum::response::Response {
    let tenant = headers
        .get("x-tenant-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("default")
        .to_string();
    let held: &[(&str, &str)] = match tenant.as_str() {
        "sandbox" => &[("Patient", "sp1")],
        _ => &[("Patient", "p1"), ("Observation", "o1")],
    };
    let path = uri.path().trim_start_matches('/');
    let json = |status: StatusCode, body: serde_json::Value| {
        (
            status,
            [(header::CONTENT_TYPE, "application/fhir+json")],
            body.to_string(),
        )
            .into_response()
    };
    match path.split_once('/') {
        Some((ty, id)) => {
            if held.iter().any(|(t, i)| *t == ty && *i == id) {
                json(
                    StatusCode::OK,
                    serde_json::json!({"resourceType": ty, "id": id}),
                )
            } else {
                json(
                    StatusCode::NOT_FOUND,
                    serde_json::json!({"resourceType": "OperationOutcome"}),
                )
            }
        }
        None => {
            let total = held.iter().filter(|(t, _)| *t == path).count();
            json(
                StatusCode::OK,
                serde_json::json!({"resourceType": "Bundle", "type": "searchset", "total": total}),
            )
        }
    }
}

async fn app() -> Router {
    let store: Arc<dyn EndpointStore> = Arc::new(MemoryEndpointStore::new());
    store
        .create(
            EndpointSpec::default_endpoint("default", FhirRelease::R4),
            &Actor::bootstrap(),
        )
        .await
        .unwrap();
    store
        .create(
            EndpointSpec::named(EndpointName::parse("sandbox").unwrap(), "Sandbox"),
            &Actor::bootstrap(),
        )
        .await
        .unwrap();
    let registry = Arc::new(EndpointRegistry::load(store.as_ref()).await.unwrap());
    let backend = Arc::new(StoreBackend::new(store.clone()).with_registry(registry.clone()));
    set_manager(ManagerRuntime::new(backend, registry).with_routing(EndpointRouting::TenantHeader));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(stub_fhir))
            .await
            .unwrap();
    });

    helios_ui::mount_with_conformance_source_and_runtime(
        Router::new(),
        "9.9.9",
        Some(std::path::PathBuf::from("../../data")),
        helios_ui::NlSearch::default(),
        None,
        None,
        "default".to_string(),
        Arc::new(helios_ui::StaticConformanceSource::from_data_dir(
            std::path::Path::new("../../data"),
        )),
        helios_fhir::FhirVersion::R4,
        None,
        None,
        base.clone(),
        10 * 1024 * 1024,
        false,
        None,
        base,
        helios_ui::PatientNameSearchSupport::Enabled,
        None,
    )
}

struct Switched {
    status: StatusCode,
    location: String,
    toast: Option<String>,
    nav_endpoint: Option<String>,
}

async fn switch(app: &Router, target: &str, from: &str, lang: &str) -> Switched {
    let from: String = form_urlencoded::byte_serialize(from.as_bytes()).collect();
    let req = Request::get(format!("/ui/e/{target}/switch?from={from}"))
        .header(header::COOKIE, format!("hfs_lang={lang}"))
        .header("hx-request", "true")
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let cookies: Vec<String> = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_string())
        .collect();
    let cookie = |name: &str| {
        cookies.iter().find_map(|c| {
            let value = c.strip_prefix(&format!("{name}="))?;
            Some(value.split(';').next().unwrap_or("").to_string())
        })
    };
    Switched {
        status: res.status(),
        location: res
            .headers()
            .get(header::LOCATION)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default(),
        toast: cookie("hm_toast").map(|v| {
            form_urlencoded::parse(format!("t={v}").as_bytes())
                .next()
                .map(|(_, t)| t.into_owned())
                .unwrap_or_default()
        }),
        nav_endpoint: cookie("hm_ep"),
    }
}

/// One process-wide manager: the cases run in one test, in order.
#[tokio::test]
async fn switching_lands_on_the_target_endpoint_for_every_page_state() {
    let app = app().await;
    // (from, landing, toast fragment or None)
    let cases: &[(&str, &str, Option<&str>)] = &[
        // A type the target has data for: the same list.
        (
            "/ui/e/default/data/resources?type=Patient",
            "/ui/e/sandbox/data/resources?type=Patient",
            None,
        ),
        // A type with no data there: its empty list, with a note.
        (
            "/ui/e/default/data/resources?type=Observation",
            "/ui/e/sandbox/data/resources?type=Observation",
            Some("No Observation resources on Sandbox yet."),
        ),
        // The address the Resources rail pushes (the reported bug).
        (
            "/ui/resources?type=Observation",
            "/ui/e/sandbox/data/resources?type=Observation",
            Some("No Observation resources on Sandbox yet."),
        ),
        (
            "/ui/resources?type=Patient",
            "/ui/e/sandbox/data/resources?type=Patient",
            None,
        ),
        // A search keeps its query.
        (
            "/ui/e/default/data/resources?type=Patient&url=%2FPatient%3Fgender%3Dmale",
            "/ui/e/sandbox/data/resources?type=Patient&url=%2FPatient%3Fgender%3Dmale",
            None,
        ),
        // A resource the target lacks: its type's list.
        (
            "/ui/e/default/data/editor?type=Observation&id=o1",
            "/ui/e/sandbox/data/resources?type=Observation",
            Some("Observation/o1 isn't on Sandbox"),
        ),
        (
            "/ui/e/default/data/history?type=Patient&id=p1&vid=2",
            "/ui/e/sandbox/data/resources?type=Patient",
            Some("Patient/p1 isn't on Sandbox"),
        ),
        (
            "/ui/e/default/data/resources?type=Patient&url=%2FPatient%2Fp1%2F%24everything",
            "/ui/e/sandbox/data/resources?type=Patient",
            Some("Patient/p1 isn't on Sandbox"),
        ),
        (
            "/ui/e/default/data/resources?type=Observation&url=%2FObservation%2Fo1%2F_history",
            "/ui/e/sandbox/data/resources?type=Observation",
            Some("Observation/o1 isn't on Sandbox"),
        ),
        // A resource the target has: it stays open.
        (
            "/ui/e/default/data/editor?type=Patient&id=sp1",
            "/ui/e/sandbox/data/editor?type=Patient&id=sp1",
            None,
        ),
        // A type the target's release does not serve: the overview.
        (
            "/ui/e/default/data/resources?type=NotAType",
            "/ui/e/sandbox/data/resources",
            Some("Sandbox doesn't serve NotAType"),
        ),
        // Other endpoint-specific ids: their list, no check.
        (
            "/ui/e/default/data/validation-scan?scan=abc",
            "/ui/e/sandbox/data/validation-scan",
            None,
        ),
        ("/ui/e/default/sync/jobs/42", "/ui/e/sandbox/sync", None),
        (
            "/ui/e/default/data/search-parameters?url=http%3A%2F%2Fx",
            "/ui/e/sandbox/data/search-parameters",
            None,
        ),
        // Pages outside any endpoint stay.
        (
            "/ui/terminology/code-systems?id=x",
            "/ui/terminology/code-systems?id=x",
            None,
        ),
        ("/ui/idp", "/ui/idp", None),
    ];
    for (from, landing, toast) in cases {
        let s = switch(&app, "sandbox", from, "en").await;
        assert_eq!(s.status, StatusCode::SEE_OTHER, "{from}");
        assert_eq!(s.location, *landing, "{from}");
        assert_eq!(s.nav_endpoint.as_deref(), Some("sandbox"), "{from}");
        match toast {
            Some(fragment) => assert!(
                s.toast.as_deref().is_some_and(|t| t.contains(fragment)),
                "{from}: toast {:?} lacks {fragment:?}",
                s.toast
            ),
            None => assert_eq!(s.toast, None, "{from}"),
        }
    }

    // Back the other way: the resource exists on default.
    let s = switch(
        &app,
        "default",
        "/ui/e/sandbox/data/editor?type=Observation&id=o1",
        "en",
    )
    .await;
    assert_eq!(
        s.location,
        "/ui/e/default/data/editor?type=Observation&id=o1"
    );
    assert_eq!(s.nav_endpoint.as_deref(), Some("default"));
    assert_eq!(s.toast, None);

    // The notices are translated (and never fall back to the key).
    for lang in ["en", "es", "de", "zh-Hant"] {
        for from in [
            "/ui/e/default/data/resources?type=Observation",
            "/ui/e/default/data/editor?type=Observation&id=o1",
            "/ui/e/default/data/resources?type=NotAType",
            "/ui/e/default/no-such-section",
        ] {
            let s = switch(&app, "sandbox", from, lang).await;
            let toast = s.toast.unwrap_or_else(|| panic!("{lang} {from}: no toast"));
            assert!(!toast.contains("switch-notice"), "{lang} {from}: {toast}");
            if lang == "zh-Hant" {
                assert!(
                    toast
                        .chars()
                        .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                    "{lang} {from}: {toast}"
                );
            }
        }
    }
}
