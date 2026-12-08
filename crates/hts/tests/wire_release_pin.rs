//! The release terminology answers are shaped in follows `helios_hts::wire`
//! (HFS pins it to `HFS_DEFAULT_FHIR_VERSION`), not the set of releases the
//! binary is built with: pinned to R4, a build that also has R4B and R5 still
//! answers `/metadata` with 4.0.1, `$translate` with R4's `equivalence`, and
//! `$expand` properties as R4 extensions. One test, because the pin is
//! process-wide (this file is its own test binary).

mod common;

#[cfg(feature = "sqlite")]
#[tokio::test(flavor = "multi_thread")]
async fn answers_follow_the_pinned_release() {
    use axum::http::StatusCode;
    use common::{TestApp, bundles};
    use helios_hts::wire::{self, WireRelease};
    use serde_json::Value;

    let app = TestApp::new().await;
    app.import_bundle_ok(bundles::r4_bundle()).await;

    let translate = || async {
        let req = TestApp::params(&[
            ("url", "valueUri", bundles::CM_URL_R4),
            ("system", "valueUri", bundles::ANATOMY_CS_URL),
            ("code", "valueCode", "arm"),
        ]);
        let (status, body) = app.post_fhir("/ConceptMap/$translate", req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"] == "match")
            .flat_map(|m| m["part"].as_array().cloned().unwrap_or_default())
            .filter_map(|p| p["name"].as_str().map(str::to_string))
            .collect::<Vec<String>>()
    };
    let expand = || async {
        let (status, body) = app
            .get_fhir(&format!(
                "/ValueSet/$expand?url={}&property=parent&property=child&property=display",
                bundles::LIMBS_VS_URL
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    };
    let has_property_element = |v: &Value| {
        v["expansion"]["contains"]
            .as_array()
            .is_some_and(|cs| cs.iter().any(|c| c.get("property").is_some()))
    };

    // Pinned to R4 (HFS with HFS_DEFAULT_FHIR_VERSION=R4).
    wire::pin(Some(WireRelease::R4));
    let (status, meta) = app.get_fhir("/metadata").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(meta["fhirVersion"], "4.0.1", "{meta}");
    let parts = translate().await;
    assert!(parts.contains(&"equivalence".to_string()), "{parts:?}");
    assert!(!parts.contains(&"relationship".to_string()), "{parts:?}");
    assert!(
        !has_property_element(&expand().await),
        "R4: properties as extensions"
    );
    let (status, lookup) = app
        .get_fhir(&format!(
            "/CodeSystem/$lookup?system={}&code=arm",
            bundles::ANATOMY_CS_URL
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{lookup}");
    let (status, vc) = app
        .get_fhir(&format!(
            "/CodeSystem/$validate-code?url={}&code=arm",
            bundles::ANATOMY_CS_URL
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{vc}");

    // Pinned to R5: the R5 shapes.
    wire::pin(Some(WireRelease::R5));
    let (_, meta) = app.get_fhir("/metadata").await;
    assert_eq!(meta["fhirVersion"], "5.0.0");
    let parts = translate().await;
    assert!(parts.contains(&"relationship".to_string()), "{parts:?}");
    assert!(!parts.contains(&"equivalence".to_string()), "{parts:?}");
    let r5_expansion = expand().await;
    assert!(
        r5_expansion["expansion"]["property"].is_array(),
        "R5: expansion.property is an element: {r5_expansion}"
    );

    // Unpinned (standalone hts): the release the binary is built for.
    wire::pin(None);
    let (_, meta) = app.get_fhir("/metadata").await;
    assert_eq!(meta["fhirVersion"], WireRelease::compiled().fhir_version());
}
