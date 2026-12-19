//! NDC semantics (`crate::ndc`): an FDA download imported, then `$lookup`,
//! `$validate-code` and `$expand` of NDC-only value sets, answered from the
//! NDC tables. Runs on SQLite by default and on PostgreSQL with
//! `HTS_TEST_BACKEND=postgres`.

mod common;

use std::io::Write;

use axum::{Router, body::Body, http::Request};
use helios_hts::{config::HtsConfig, import::ndc::import_ndc, state::AppState};
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};
use tower::ServiceExt;

const NDC: &str = "http://hl7.org/fhir/sid/ndc";

const PRODUCT_HEADER: &str = "PRODUCTID\tPRODUCTNDC\tPRODUCTTYPENAME\tPROPRIETARYNAME\t\
    PROPRIETARYNAMESUFFIX\tNONPROPRIETARYNAME\tDOSAGEFORMNAME\tROUTENAME\tSTARTMARKETINGDATE\t\
    ENDMARKETINGDATE\tMARKETINGCATEGORYNAME\tAPPLICATIONNUMBER\tLABELERNAME\tSUBSTANCENAME\t\
    ACTIVE_NUMERATOR_STRENGTH\tACTIVE_INGRED_UNIT\tPHARM_CLASSES\tDEASCHEDULE\tNDC_EXCLUDE_FLAG\t\
    LISTING_RECORD_CERTIFIED_THROUGH";
const PACKAGE_HEADER: &str = "PRODUCTID\tPRODUCTNDC\tNDCPACKAGECODE\tPACKAGEDESCRIPTION\t\
    STARTMARKETINGDATE\tENDMARKETINGDATE\tNDC_EXCLUDE_FLAG\tSAMPLE_PACKAGE";

/// A small FDA download: a listed NDA product and package, a delisted BLA
/// vaccine, and two packages that share the 11-digit code `49799000101`.
fn fda_zip() -> tempfile::NamedTempFile {
    let product = format!(
        "{PRODUCT_HEADER}\n\
         0006-5084_41aba002\t0006-5084\tHUMAN PRESCRIPTION DRUG\tLIPFENDRA\t\tLIPFENDRA\tTABLET, FILM COATED\tORAL\t20260715\t\tNDA\tNDA220848\tMerck Sharp & Dohme LLC\tENLICITIDE DECANOATE\t20\tmg/1\tPCSK9 Inhibitor [EPC], PCSK9 Inhibitors [MoA]\t\tN\t20271231\n\
         49799-001_aaa\t49799-001\tHUMAN PRESCRIPTION DRUG\tOxygen\t\tOxygen\tGAS\tRESPIRATORY (INHALATION)\t20090101\t\tUNAPPROVED MEDICAL GAS\t\tComfort Medical\tOXYGEN\t99\tL/100L\t\t\tN\t20271231\n"
    );
    let package = format!(
        "{PACKAGE_HEADER}\n\
         0006-5084_41aba002\t0006-5084\t0006-5084-01\t30 TABLET, FILM COATED in 1 BOTTLE (0006-5084-01)\t20260715\t\tN\tN\n\
         49799-001_aaa\t49799-001\t49799-001-01\t170 L in 1 CYLINDER (49799-001-01)\t20090101\t\tN\tN\n"
    );
    let products_excluded = format!(
        "{PRODUCT_HEADER}\n\
         49281-121_503b\t49281-121\tVACCINE\tFLUZONE High-Dose Quadrivalent Northern Hemisphere\t\tInfluenza vaccine\tINJECTION, SUSPENSION\tINTRAMUSCULAR\t20210702\t20231206\tBLA\tBLA103914\tSanofi Pasteur Inc.\t\t\t\t\t\tD\t20231206\n\
         49799-0001_bbb\t49799-0001\tHUMAN PRESCRIPTION DRUG\tOxygen\t\tOxygen\tGAS\tRESPIRATORY (INHALATION)\t20091001\t\tUNAPPROVED MEDICAL GAS\t\tComfort Medical\tOXYGEN\t99\tL/100L\t\t\tI\t20171231\n"
    );
    let packages_excluded = format!(
        "{PACKAGE_HEADER}\n\
         49281-121_503b\t49281-121\t49281-121-65\t10 SYRINGE, GLASS in 1 PACKAGE (49281-121-65)  / .7 mL in 1 SYRINGE, GLASS (49281-121-88)\t20210702\t20231206\tD\tN\n\
         49799-0001_bbb\t49799-0001\t49799-0001-1\t170 L in 1 CYLINDER (49799-0001-1)\t20091001\t\tI\tN\n"
    );
    let tmp = tempfile::Builder::new()
        .prefix("20261117-ndctext")
        .suffix(".zip")
        .tempfile()
        .unwrap();
    let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
    for (name, text) in [
        ("product.txt", product),
        ("package.txt", package),
        ("Products_excluded.txt", products_excluded),
        ("Packages_excluded.txt", packages_excluded),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    tmp
}

/// An app whose store holds [`fda_zip`].
async fn app() -> (Router, Option<Box<dyn std::any::Any + Send>>) {
    let zip = fda_zip();
    let ctx = TenantContext::system();
    #[cfg(feature = "postgres")]
    if common::pg_mode() {
        let slot = common::pg_test_slot().await;
        let url = common::fresh_pg_database().await;
        let backend = common::pg_hts_backend(&url).await.unwrap();
        import_ndc(&backend, &ctx, zip.path(), 2, false)
            .await
            .unwrap();
        let router = helios_hts::server::create_app(&HtsConfig::default(), AppState::new(backend));
        return (router, Some(Box::new(slot)));
    }
    #[cfg(feature = "sqlite")]
    {
        let backend = helios_hts::backends::SqliteTerminologyBackend::in_memory().unwrap();
        import_ndc(&backend, &ctx, zip.path(), 2, false)
            .await
            .unwrap();
        (
            helios_hts::server::create_app(&HtsConfig::default(), AppState::new(backend)),
            None,
        )
    }
    #[cfg(not(feature = "sqlite"))]
    panic!("no backend")
}

async fn post(app: &Router, path: &str, params: Vec<Value>) -> (u16, Value) {
    let body = json!({"resourceType": "Parameters", "parameter": params});
    let resp = app
        .clone()
        .oneshot(
            Request::post(path)
                .header("content-type", "application/fhir+json")
                .header("accept", "application/fhir+json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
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

fn param<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    v["parameter"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
}

/// The values of property `code` in a `$lookup` answer.
fn props(v: &Value, code: &str) -> Vec<Value> {
    v["parameter"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["name"] == "property" && p["part"][0]["valueCode"] == code)
        .map(|p| {
            let part = &p["part"][1];
            part.get("valueString")
                .or_else(|| part.get("valueBoolean"))
                .cloned()
                .unwrap()
        })
        .collect()
}

fn vs(id: &str, filters: Value) -> Value {
    json!({"name": "tx-resource", "resource": {
        "resourceType": "ValueSet", "id": id, "url": format!("http://test/ValueSet/{id}"),
        "version": "1", "status": "active",
        "compose": {"include": [{"system": NDC, "filter": filters}]}
    }})
}

fn lookup(code: &str) -> Vec<Value> {
    vec![
        json!({"name": "system", "valueUri": NDC}),
        json!({"name": "code", "valueCode": code}),
        json!({"name": "version", "valueString": "20261117"}),
    ]
}

#[tokio::test]
async fn lookup_reports_ndc_properties_in_both_forms() {
    let (app, _slot) = app().await;
    let (st, v) = post(&app, "/CodeSystem/$lookup", lookup("0006-5084-01")).await;
    assert_eq!(st, 200, "{v}");
    let display = "LIPFENDRA, 30 TABLET, FILM COATED in 1 BOTTLE (0006-5084-01) (package)";
    assert_eq!(param(&v, "display").unwrap()["valueString"], display);
    assert_eq!(param(&v, "version").unwrap()["valueString"], "20261117");
    assert_eq!(param(&v, "name").unwrap()["valueString"], "NDC Codes");
    assert_eq!(props(&v, "code-type"), vec![json!("10-digit")]);
    assert_eq!(props(&v, "synonym"), vec![json!("00006508401")]);
    assert_eq!(props(&v, "product"), vec![json!("0006-5084")]);
    assert_eq!(props(&v, "inactive"), vec![json!(false)]);
    assert_eq!(props(&v, "category"), vec![json!("NDA")]);
    assert_eq!(props(&v, "dose-form"), vec![json!("TABLET, FILM COATED")]);
    assert_eq!(props(&v, "spl_id"), vec![json!("41aba002")]);
    assert_eq!(
        props(&v, "pharm_class"),
        vec![
            json!("PCSK9 Inhibitor [EPC]"),
            json!("PCSK9 Inhibitors [MoA]")
        ]
    );
    // the package's exclude flag, not the product's
    assert_eq!(props(&v, "ndc_exclude_flag"), vec![json!("N")]);

    let (st, v) = post(&app, "/CodeSystem/$lookup", lookup("00006508401")).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(param(&v, "display").unwrap()["valueString"], display);
    assert_eq!(props(&v, "code-type"), vec![json!("11-digit")]);
    assert_eq!(props(&v, "synonym"), vec![json!("0006-5084-01")]);

    let (st, v) = post(&app, "/CodeSystem/$lookup", lookup("0006-5084")).await;
    assert_eq!(st, 200, "{v}");
    assert_eq!(
        param(&v, "display").unwrap()["valueString"],
        "LIPFENDRA (product)"
    );
    assert_eq!(props(&v, "code-type"), vec![json!("product")]);
}

/// Two packages share `49799000101`: it means the listed one; the other keeps
/// its 10-digit code but not the 11-digit synonym.
#[tokio::test]
async fn shared_eleven_digit_code_means_the_active_package() {
    let (app, _slot) = app().await;
    let (_, v) = post(&app, "/CodeSystem/$lookup", lookup("49799000101")).await;
    assert_eq!(props(&v, "synonym"), vec![json!("49799-001-01")]);
    assert_eq!(props(&v, "active"), vec![json!("true")]);
    let (_, v) = post(&app, "/CodeSystem/$lookup", lookup("49799-0001-1")).await;
    assert!(props(&v, "synonym").is_empty(), "{v}");
    assert_eq!(props(&v, "inactive"), vec![json!(true)]);
    let (_, v) = post(&app, "/CodeSystem/$lookup", lookup("49799-001-01")).await;
    assert_eq!(props(&v, "synonym"), vec![json!("49799000101")]);
}

#[tokio::test]
async fn retired_codes_validate_as_inactive() {
    let (app, _slot) = app().await;
    for code in ["49281-121-65", "49281012165"] {
        let (st, v) = post(
            &app,
            "/CodeSystem/$validate-code",
            vec![
                json!({"name": "url", "valueUri": NDC}),
                json!({"name": "code", "valueCode": code}),
                json!({"name": "version", "valueString": "20261117"}),
            ],
        )
        .await;
        assert_eq!(st, 200, "{v}");
        assert_eq!(param(&v, "result").unwrap()["valueBoolean"], true, "{v}");
        assert_eq!(param(&v, "inactive").unwrap()["valueBoolean"], true, "{v}");
        assert_eq!(param(&v, "version").unwrap()["valueString"], "20261117");
    }
    let (_, v) = post(
        &app,
        "/CodeSystem/$validate-code",
        vec![
            json!({"name": "url", "valueUri": NDC}),
            json!({"name": "code", "valueCode": "0006-5084-1"}),
        ],
    )
    .await;
    assert_eq!(param(&v, "result").unwrap()["valueBoolean"], false, "{v}");
}

async fn vs_validate(app: &Router, vs_param: Value, code: &str) -> Value {
    let url = vs_param["resource"]["url"].clone();
    let (st, v) = post(
        app,
        "/ValueSet/$validate-code",
        vec![
            json!({"name": "url", "valueUri": url}),
            json!({"name": "coding", "valueCoding": {"system": NDC, "code": code}}),
            json!({"name": "systemVersion", "valueString": "20261117"}),
            vs_param,
        ],
    )
    .await;
    assert_eq!(st, 200, "{v}");
    v
}

fn result(v: &Value) -> bool {
    param(v, "result").unwrap()["valueBoolean"]
        .as_bool()
        .unwrap()
}

#[tokio::test]
async fn value_set_filters_decide_membership() {
    let (app, _slot) = app().await;
    let kind_package = vs(
        "kind-package",
        json!([{"property": "kind", "op": "=", "value": "package"}]),
    );
    assert!(result(
        &vs_validate(&app, kind_package.clone(), "0006-5084-01").await
    ));
    assert!(result(
        &vs_validate(&app, kind_package.clone(), "00006508401").await
    ));
    let v = vs_validate(&app, kind_package, "0006-5084").await;
    assert!(!result(&v));
    let text = param(&v, "message").unwrap()["valueString"]
        .as_str()
        .unwrap();
    assert!(
        text.contains("http://test/ValueSet/kind-package|1"),
        "{text}"
    );
    assert_eq!(
        param(&v, "display").unwrap()["valueString"],
        "LIPFENDRA (product)"
    );

    let inactive = vs(
        "inactive",
        json!([{"property": "inactive", "op": "=", "value": "true"}]),
    );
    let v = vs_validate(&app, inactive.clone(), "49281012165").await;
    assert!(result(&v), "{v}");
    assert_eq!(param(&v, "inactive").unwrap()["valueBoolean"], true);
    assert!(!result(&vs_validate(&app, inactive, "0006-5084-01").await));

    let categories = vs(
        "categories",
        json!([{"property": "category", "op": "in", "value": "BLA,NDA"}]),
    );
    assert!(result(
        &vs_validate(&app, categories.clone(), "0006-5084-01").await
    ));
    assert!(result(
        &vs_validate(&app, categories.clone(), "49281-121-65").await
    ));
    assert!(!result(
        &vs_validate(&app, categories, "49799-001-01").await
    ));
}

#[tokio::test]
async fn expansion_lists_products_then_packages() {
    let (app, _slot) = app().await;
    let combined = vs(
        "combined",
        json!([
            {"property": "kind", "op": "=", "value": "package"},
            {"property": "inactive", "op": "=", "value": "false"}
        ]),
    );
    let (st, v) = post(
        &app,
        "/ValueSet/$expand",
        vec![
            json!({"name": "url", "valueUri": "http://test/ValueSet/combined"}),
            json!({"name": "count", "valueInteger": 10}),
            json!({"name": "system-version", "valueUri": format!("{NDC}|20261117")}),
            combined,
        ],
    )
    .await;
    assert_eq!(st, 200, "{v}");
    let codes: Vec<&str> = v["expansion"]["contains"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, vec!["0006-5084-01", "49799-001-01"]);
    assert_eq!(v["expansion"]["total"], 2);
    assert!(
        v["expansion"]["parameter"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "used-codesystem" && p["valueUri"] == format!("{NDC}|20261117"))
    );

    let products = vs(
        "products",
        json!([{"property": "kind", "op": "=", "value": "product"}]),
    );
    let (_, v) = post(
        &app,
        "/ValueSet/$expand",
        vec![
            json!({"name": "url", "valueUri": "http://test/ValueSet/products"}),
            json!({"name": "offset", "valueInteger": 1}),
            json!({"name": "count", "valueInteger": 2}),
            products,
        ],
    )
    .await;
    let contains = v["expansion"]["contains"].as_array().unwrap();
    let codes: Vec<&str> = contains
        .iter()
        .map(|c| c["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, vec!["49799-001", "49281-121"]);
    assert_eq!(v["expansion"]["total"], 4);
    assert_eq!(contains[1]["inactive"], true);
}
