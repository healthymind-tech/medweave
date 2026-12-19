//! `$lookup`, `ValueSet/$validate-code` and `$expand` answered from the NDC
//! tables (see the [module docs](super)).
//!
//! Each entry point returns `None` when the request is not one it answers —
//! not NDC, an NDC version with no NDC tables, a code the tables do not know,
//! a value set that is not over NDC alone or uses a filter NDC does not
//! define — and the generic CodeSystem machinery (which holds the same codes
//! as ordinary concepts) answers instead.

use serde_json::{Value, json};

use super::{
    FilterSpec, NDC_LOOKUP_NAME, NDC_URL, NdcAnswer, NdcConcept, NdcDetails, NdcQuery, NdcSystem,
};
use crate::error::HtsError;
use crate::operations::params::{
    collect_str_params, extract_coding_full, find_bool_param, find_str_param,
};
use crate::state::AppState;
use crate::traits::{CodeSystemOperations, TerminologyBackend};
use crate::types::{ValidateCodeResponse, ValidationIssue};
use helios_persistence::tenant::TenantContext;

/// The implicit value set of all of NDC.
const NDC_ALL_VS: &str = "http://hl7.org/fhir/sid/ndc?fhir_vs";

async fn query<B: TerminologyBackend>(backend: &B, q: NdcQuery) -> Option<NdcAnswer> {
    match CodeSystemOperations::ndc_query(backend, &TenantContext::system(), q).await {
        Ok(a) => Some(a),
        Err(e) => {
            tracing::warn!("NDC tables could not be read: {e}");
            None
        }
    }
}

/// The stored NDC distribution of `version` (the newest when `None`).
pub(crate) async fn system<B: TerminologyBackend>(
    backend: &B,
    version: Option<&str>,
) -> Option<NdcSystem> {
    match query(
        backend,
        NdcQuery::System {
            version: version.map(str::to_string),
        },
    )
    .await?
    {
        NdcAnswer::System(s) => s,
        _ => None,
    }
}

/// The product or package `code` names.
pub(crate) async fn locate<B: TerminologyBackend>(
    backend: &B,
    sys: &NdcSystem,
    code: &str,
) -> Option<NdcConcept> {
    match query(
        backend,
        NdcQuery::Locate {
            system_id: sys.system_id.clone(),
            code: code.to_string(),
        },
    )
    .await?
    {
        NdcAnswer::Concept(c) => c,
        _ => None,
    }
}

async fn details<B: TerminologyBackend>(
    backend: &B,
    sys: &NdcSystem,
    c: &NdcConcept,
) -> NdcDetails {
    match query(
        backend,
        NdcQuery::Details {
            system_id: sys.system_id.clone(),
            concept: c.clone(),
        },
    )
    .await
    {
        Some(NdcAnswer::Details(Some(d))) => d,
        _ => NdcDetails::default(),
    }
}

/// The properties of a concept, as tx.fhir.org reports them: `(code, value
/// part)`, in its order. `inactive` is a boolean, the others strings.
fn concept_properties(c: &NdcConcept, d: &NdcDetails) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut add = |name: &str, value: &str| {
        if !value.is_empty() {
            out.push((
                name.to_string(),
                json!({"name": "value", "valueString": value}),
            ));
        }
    };
    let display = c.display();
    if !c.is_package {
        add("code-type", "product");
        add("description", &display);
    } else {
        if c.is_code11_form() {
            add("code-type", "11-digit");
            add("synonym", &c.code10);
        } else {
            add("code-type", "10-digit");
            // The 11-digit code means the package it resolves to; the other
            // package that shares it does not have it as a synonym.
            if c.owns_code11 {
                add("synonym", &c.code11);
            }
        }
        add("description", &display);
        add("product", &c.product_code);
    }
    add("type", &d.type_name);
    add("active", if c.active { "true" } else { "false" });
    add("trade-name", &c.trade_name);
    add("dose-form", &d.dose_form);
    add("route", &d.route);
    add("company", &d.company);
    add("category", &c.category);
    add("generic", &d.generics);
    // A package has its own properties and its product's; where both have
    // one, the package's is the one.
    let mut package_names = std::collections::HashSet::new();
    for (is_package, name, value) in &d.properties {
        if *is_package {
            package_names.insert(name.as_str());
        } else if package_names.contains(name.as_str()) {
            continue;
        }
        add(name, value);
    }
    out.insert(
        0,
        (
            "inactive".to_string(),
            json!({"name": "value", "valueBoolean": !c.active}),
        ),
    );
    out
}

/// Whether property `name` was asked for (`property` parameters; none or
/// `*` means all).
fn wanted(requested: &[String], name: &str) -> bool {
    requested.is_empty()
        || requested
            .iter()
            .any(|p| p == "*" || p.eq_ignore_ascii_case(name))
}

/// `$lookup` of an NDC code; `None` when the NDC tables do not answer it.
pub(crate) async fn lookup<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Option<Result<Value, HtsError>> {
    if find_str_param(params, "system").as_deref() != Some(NDC_URL) {
        return None;
    }
    let code = find_str_param(params, "code")?;
    let backend = state.backend();
    let version = find_str_param(params, "version");
    let sys = system(backend, version.as_deref()).await?;
    let c = locate(backend, &sys, &code).await?;
    let d = details(backend, &sys, &c).await;
    let requested = collect_str_params(params, "property");
    let display = c.display();
    let mut parameter = vec![
        json!({"name": "name", "valueString": NDC_LOOKUP_NAME}),
        json!({"name": "version", "valueString": sys.version}),
        json!({"name": "display", "valueString": display}),
        json!({"name": "system", "valueUri": NDC_URL}),
        json!({"name": "code", "valueCode": code}),
    ];
    for (name, value) in concept_properties(&c, &d) {
        if wanted(&requested, &name) {
            parameter.push(json!({"name": "property", "part": [
                {"name": "code", "valueCode": name}, value
            ]}));
        }
    }
    if wanted(&requested, "designation") {
        parameter.push(json!({"name": "designation", "part": [
            {"name": "language", "valueCode": "en"},
            {"name": "use", "valueCoding": {
                "system": "http://terminology.hl7.org/CodeSystem/hl7TermMaintInfra",
                "code": "preferredForLanguage",
                "display": "Preferred For Language"
            }},
            {"name": "value", "valueString": display}
        ]}));
    }
    Some(Ok(
        json!({"resourceType": "Parameters", "parameter": parameter}),
    ))
}

/// One include (or exclude) of an NDC-only value set.
#[derive(Debug, Clone)]
struct Part {
    /// The codes it lists; `None` for a filtered (or whole-system) include.
    codes: Option<Vec<String>>,
    spec: FilterSpec,
}

impl Part {
    fn contains(&self, c: &NdcConcept) -> bool {
        match &self.codes {
            Some(codes) => codes.contains(&c.code),
            None => self.spec.check(c),
        }
    }
}

/// An NDC-only value set's includes and excludes, and the NDC version its
/// includes name; `None` when it is not one the NDC tables answer.
#[allow(clippy::type_complexity)]
fn analyse(vs: &Value) -> Option<(Vec<Part>, Vec<Part>, Option<String>)> {
    let compose = vs.get("compose")?;
    let mut version = None;
    let mut parts = |key: &str| -> Option<Vec<Part>> {
        let mut out = Vec::new();
        for inc in compose
            .get(key)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if inc.get("system").and_then(Value::as_str) != Some(NDC_URL)
                || inc.get("valueSet").is_some()
            {
                return None;
            }
            if let Some(v) = inc.get("version").and_then(Value::as_str) {
                version = Some(v.to_string());
            }
            let concepts = inc.get("concept").and_then(Value::as_array);
            let filters = inc.get("filter").and_then(Value::as_array);
            if concepts.is_some() && filters.is_some() {
                return None;
            }
            let mut spec = FilterSpec::all();
            for f in filters.map(Vec::as_slice).unwrap_or_default() {
                let get = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default();
                if !spec.add(get("property"), get("op"), get("value")) {
                    return None;
                }
            }
            let codes = concepts.map(|list| {
                list.iter()
                    .filter_map(|c| c.get("code").and_then(Value::as_str).map(str::to_string))
                    .collect()
            });
            out.push(Part { codes, spec });
        }
        Some(out)
    };
    let includes = parts("include")?;
    let excludes = parts("exclude")?;
    if includes.is_empty() {
        return None;
    }
    Some((includes, excludes, version))
}

/// The NDC version a request names (`force-system-version`,
/// `system-version`, `systemVersion`, `check-system-version`).
fn version_param(params: &[Value]) -> Option<String> {
    for name in [
        "force-system-version",
        "system-version",
        "systemVersion",
        "check-system-version",
    ] {
        for v in collect_str_params(params, name) {
            match v.split_once('|') {
                Some((url, ver)) if url == NDC_URL => return Some(ver.to_string()),
                Some(_) => {}
                None if name == "systemVersion" => return Some(v),
                None => {}
            }
        }
    }
    None
}

/// The value set a request names, when it is over NDC: the stored or
/// supplied one, or the implicit value set of all of NDC.
async fn requested_vs<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Option<Value> {
    if find_str_param(params, "url").as_deref() == Some(NDC_ALL_VS) {
        return Some(json!({"url": NDC_ALL_VS, "compose": {"include": [{"system": NDC_URL}]}}));
    }
    crate::operations::validate_code::requested_value_set(state, params).await
}

/// The distribution a value set request is answered from: the version the
/// request or the value set names, if the NDC tables hold it (an include's
/// version is advisory for NDC: one the tables do not hold is passed over).
async fn request_system<B: TerminologyBackend>(
    backend: &B,
    params: &[Value],
    coding_version: Option<&str>,
    pinned: Option<&str>,
) -> Option<NdcSystem> {
    let explicit = version_param(params).or_else(|| coding_version.map(str::to_string));
    if let Some(v) = explicit {
        return system(backend, Some(&v)).await;
    }
    if let Some(v) = pinned
        && let Some(sys) = system(backend, Some(v)).await
    {
        return Some(sys);
    }
    system(backend, None).await
}

/// What [`vs_validate`] found, for the operations layer to render.
pub(crate) struct VsOutcome {
    pub resp: ValidateCodeResponse,
    pub code: String,
    pub version: String,
    /// `coding` (rather than `code`) was validated.
    pub coding: bool,
}

/// `ValueSet/$validate-code` of an NDC `code` or `coding` against an
/// NDC-only value set; `None` when the NDC tables do not answer it.
pub(crate) async fn vs_validate<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
) -> Option<VsOutcome> {
    let (code, display, coding_version, coding) = if let Some(code) = find_str_param(params, "code")
    {
        if find_str_param(params, "system").as_deref() != Some(NDC_URL) {
            return None;
        }
        (
            code,
            find_str_param(params, "display"),
            find_str_param(params, "version"),
            false,
        )
    } else if let Some((system, code, display, version)) = extract_coding_full(params, "coding") {
        if system != NDC_URL {
            return None;
        }
        (code, display, version, true)
    } else {
        return None;
    };
    let vs = requested_vs(state, params).await?;
    let (includes, excludes, pinned) = analyse(&vs)?;
    let backend = state.backend();
    let sys = request_system(
        backend,
        params,
        coding_version.as_deref(),
        pinned.as_deref(),
    )
    .await?;
    let c = locate(backend, &sys, &code).await?;
    let active_only = find_bool_param(params, "activeOnly").unwrap_or(false)
        || vs["compose"]["inactive"].as_bool() == Some(false);
    let member = includes.iter().any(|p| p.contains(&c))
        && !excludes.iter().any(|p| p.contains(&c))
        && !(active_only && !c.active);
    let concept_display = c.display();
    let mut issues = Vec::new();
    if !member {
        let url = vs.get("url").and_then(Value::as_str).unwrap_or_default();
        let label = match vs.get("version").and_then(Value::as_str) {
            Some(v) => format!("{url}|{v}"),
            None => url.to_string(),
        };
        let qualified = match display.as_deref() {
            Some(d) => format!("{NDC_URL}#{code} ('{d}')"),
            None => format!("{NDC_URL}#{code}"),
        };
        issues.push(ValidationIssue {
            severity: "error".into(),
            fhir_code: "code-invalid".into(),
            tx_code: "not-in-vs".into(),
            text: format!("The provided code '{qualified}' is not in the value set '{label}'"),
            expression: Some("Coding.code".into()),
            location: None,
            message_id: Some("None_of_the_provided_codes_are_in_the_value_set_one".into()),
        });
    }
    if let Some(expected) = display.as_deref() {
        let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if !norm(expected).eq_ignore_ascii_case(&norm(&concept_display)) {
            let lenient = find_bool_param(params, "lenient-display-validation").unwrap_or(false);
            issues.push(ValidationIssue {
                severity: if lenient { "warning" } else { "error" }.into(),
                fhir_code: "invalid".into(),
                tx_code: "invalid-display".into(),
                text: format!(
                    "Wrong Display Name '{expected}' for {NDC_URL}#{code}. Valid display is \
                     '{concept_display}' (en) (for the language(s) '--')"
                ),
                expression: Some("Coding.display".into()),
                location: None,
                message_id: Some("Display_Name_for__should_be_one_of__instead_of".into()),
            });
        }
    }
    if !c.active {
        issues.push(ValidationIssue {
            severity: "warning".into(),
            fhir_code: "business-rule".into(),
            tx_code: "code-comment".into(),
            text: format!(
                "The concept '{code}' has a status of inactive and its use should be reviewed"
            ),
            expression: Some("Coding".into()),
            location: None,
            message_id: Some("INACTIVE_CONCEPT_FOUND".into()),
        });
    }
    let result = !issues.iter().any(|i| i.severity == "error");
    Some(VsOutcome {
        resp: ValidateCodeResponse {
            result,
            message: None,
            display: Some(concept_display),
            system: None,
            cs_version: Some(sys.version.clone()),
            inactive: (!c.active).then_some(true),
            issues,
            caused_by_unknown_system: None,
            concept_status: None,
            normalized_code: None,
        },
        code,
        version: sys.version,
        coding,
    })
}

/// A non-negative integer parameter.
fn int_param(params: &[Value], name: &str) -> Option<u64> {
    params
        .iter()
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|p| {
            p.get("valueInteger")
                .and_then(Value::as_u64)
                .or_else(|| p.get("valueString").and_then(|v| v.as_str()?.parse().ok()))
        })
}

/// The request parameters an expansion echoes.
fn echoed_parameters(params: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for p in params {
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        if matches!(
            name,
            "url"
                | "valueSet"
                | "valueSetVersion"
                | "property"
                | "useSupplement"
                | "uuid"
                | "binding-style"
                | "allowMaximumSizeExpansion"
                | "tx-resource"
        ) || (name.starts_with("__") && name.ends_with("__"))
        {
            continue;
        }
        let Some(obj) = p.as_object() else { continue };
        let Some((key, value)) = obj.iter().find(|(k, _)| k.starts_with("value")) else {
            continue;
        };
        if matches!(
            name,
            "system-version" | "force-system-version" | "check-system-version" | "filter"
        ) {
            let key = if name == "filter" {
                "valueString"
            } else {
                "valueUri"
            };
            out.push(json!({"name": name, key: value}));
        } else {
            out.push(json!({"name": name, key.as_str(): value}));
        }
    }
    out
}

/// `$expand` of a value set with one NDC include (filtered, or all of NDC)
/// and no exclude: R5-shaped (the caller converts for R4). `None` when the
/// NDC tables do not answer it.
pub(crate) async fn expand<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    vs: Option<&Value>,
) -> Option<Result<Value, HtsError>> {
    let implicit;
    let vs = match vs {
        Some(vs) => vs,
        None if find_str_param(params, "url").as_deref() == Some(NDC_ALL_VS) => {
            implicit = requested_vs(state, params).await?;
            &implicit
        }
        None => return None,
    };
    let (includes, excludes, pinned) = analyse(vs)?;
    if includes.len() != 1 || !excludes.is_empty() || includes[0].codes.is_some() {
        return None;
    }
    let backend = state.backend();
    let sys = request_system(backend, params, None, pinned.as_deref()).await?;
    let mut spec = includes[0].spec.clone();
    let active_only = find_bool_param(params, "activeOnly").unwrap_or(false)
        || vs["compose"]["inactive"].as_bool() == Some(false);
    if active_only {
        if spec.active == Some(false) {
            spec.products = false;
            spec.packages = false;
        }
        spec.active = Some(true);
    }
    if let Some(f) = find_str_param(params, "filter") {
        spec.words = f.split_whitespace().map(str::to_lowercase).collect();
    }
    let count = int_param(params, "count");
    let offset = int_param(params, "offset");
    let total = match query(
        backend,
        NdcQuery::Count {
            system_id: sys.system_id.clone(),
            spec: spec.clone(),
        },
    )
    .await?
    {
        NdcAnswer::Count(n) => n,
        _ => return None,
    };
    let limit = int_param(params, "__max_expansion_size__")
        .map(|n| n as u32)
        .unwrap_or(state.max_expansion_size);
    if count.is_none() && total > u64::from(limit) {
        let url = vs.get("url").and_then(Value::as_str).unwrap_or_default();
        return Some(Err(HtsError::expansion_too_costly(
            &format!("ValueSet expansion of '{url}'"),
            total,
            limit,
        )));
    }
    let start = offset.unwrap_or(0);
    let page = match query(
        backend,
        NdcQuery::Page {
            system_id: sys.system_id.clone(),
            spec,
            offset: start,
            count: count.unwrap_or(total),
        },
    )
    .await?
    {
        NdcAnswer::Page(p) => p,
        _ => return None,
    };
    let designations = find_bool_param(params, "includeDesignations").unwrap_or(false);
    let requested = collect_str_params(params, "property");
    let mut any_inactive = false;
    let mut contains = Vec::with_capacity(page.len());
    for c in &page {
        let display = c.display();
        let mut item = json!({"system": NDC_URL, "code": c.code});
        if !c.active {
            item["inactive"] = json!(true);
            any_inactive = true;
        }
        if designations {
            item["designation"] = json!([{
                "language": "en",
                "use": {"system": "http://terminology.hl7.org/CodeSystem/hl7TermMaintInfra",
                        "code": "preferredForLanguage"},
                "value": display
            }]);
        }
        let mut props: Vec<Value> = Vec::new();
        if !c.active {
            props.push(json!({"code": "status", "valueCode": "inactive"}));
        }
        if !requested.is_empty() {
            let d = details(backend, &sys, c).await;
            for (name, value) in concept_properties(c, &d) {
                if requested
                    .iter()
                    .any(|p| p == "*" || p.eq_ignore_ascii_case(&name))
                {
                    let mut prop = json!({"code": name});
                    if let Some(obj) = value.as_object() {
                        for (k, v) in obj.iter().filter(|(k, _)| k.starts_with("value")) {
                            prop[k] = v.clone();
                        }
                    }
                    props.push(prop);
                }
            }
        }
        if !props.is_empty() {
            item["property"] = json!(props);
        }
        item["display"] = json!(display);
        contains.push(item);
    }
    let mut parameter = echoed_parameters(params);
    parameter
        .push(json!({"name": "used-codesystem", "valueUri": format!("{NDC_URL}|{}", sys.version)}));
    let mut expansion = json!({
        "identifier": format!("urn:uuid:{}", uuid::Uuid::new_v4()),
        "timestamp": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "total": total,
    });
    if offset.is_some() || count.is_some() {
        expansion["offset"] = json!(start);
    }
    expansion["parameter"] = json!(parameter);
    let mut declared: Vec<Value> = Vec::new();
    if any_inactive {
        declared.push(
            json!({"code": "status", "uri": "http://hl7.org/fhir/concept-properties#status"}),
        );
    }
    for name in requested.iter().filter(|p| *p != "*") {
        declared.push(json!({"code": name}));
    }
    if !declared.is_empty() {
        expansion["property"] = json!(declared);
    }
    expansion["contains"] = json!(contains);
    let mut out = serde_json::Map::new();
    out.insert("resourceType".into(), json!("ValueSet"));
    if let Some(obj) = vs.as_object() {
        for (k, v) in obj {
            if !matches!(
                k.as_str(),
                "resourceType" | "compose" | "expansion" | "text"
            ) {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out.insert("expansion".into(), expansion);
    Some(Ok(Value::Object(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyse_accepts_ndc_filters_only() {
        let vs = json!({"compose": {"include": [{"system": NDC_URL, "filter": [
            {"property": "kind", "op": "=", "value": "package"},
            {"property": "category", "op": "=", "value": "BLA"}
        ]}]}});
        let (inc, exc, ver) = analyse(&vs).unwrap();
        assert_eq!(inc.len(), 1);
        assert!(exc.is_empty() && ver.is_none());
        assert!(!inc[0].spec.products);
        let mixed = json!({"compose": {"include": [{"system": NDC_URL},
            {"system": "http://loinc.org"}]}});
        assert!(analyse(&mixed).is_none());
        let unknown = json!({"compose": {"include": [{"system": NDC_URL,
            "filter": [{"property": "concept", "op": "is-a", "value": "x"}]}]}});
        assert!(analyse(&unknown).is_none());
    }

    #[test]
    fn version_parameters() {
        let p = vec![json!({"name": "systemVersion", "valueString": "20261117"})];
        assert_eq!(version_param(&p).as_deref(), Some("20261117"));
        let p = vec![json!({"name": "system-version",
            "valueUri": "http://hl7.org/fhir/sid/ndc|20261117"})];
        assert_eq!(version_param(&p).as_deref(), Some("20261117"));
        let p = vec![json!({"name": "system-version",
            "valueUri": "http://loinc.org|2.80"})];
        assert_eq!(version_param(&p), None);
    }

    fn concept(code: &str, active: bool) -> NdcConcept {
        NdcConcept {
            code: code.into(),
            is_package: true,
            key: 7,
            active,
            category: "NDA".into(),
            trade_name: "LIPFENDRA".into(),
            suffix: String::new(),
            description: "30 TABLET in 1 BOTTLE (0006-5084-01)".into(),
            code10: "0006-5084-01".into(),
            code11: "00006508401".into(),
            owns_code11: true,
            product_code: "0006-5084".into(),
        }
    }

    #[test]
    fn properties_name_the_other_form_as_synonym() {
        let d = NdcDetails {
            properties: vec![
                (true, "ndc_exclude_flag".into(), "N".into()),
                (false, "ndc_exclude_flag".into(), "E".into()),
                (false, "rxcui".into(), "1".into()),
            ],
            ..Default::default()
        };
        let props = concept_properties(&concept("0006-5084-01", true), &d);
        let get = |n: &str| {
            props
                .iter()
                .filter(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("synonym")[0]["valueString"], "00006508401");
        assert_eq!(get("code-type")[0]["valueString"], "10-digit");
        assert_eq!(get("inactive")[0]["valueBoolean"], false);
        assert_eq!(get("ndc_exclude_flag").len(), 1);
        assert_eq!(get("ndc_exclude_flag")[0]["valueString"], "N");
        let props = concept_properties(&concept("00006508401", false), &d);
        assert!(
            props
                .iter()
                .any(|(k, v)| k == "synonym" && v["valueString"] == "0006-5084-01")
        );
        assert!(
            props
                .iter()
                .any(|(k, v)| k == "code-type" && v["valueString"] == "11-digit")
        );
        let mut loser = concept("49799-0001-1", false);
        loser.owns_code11 = false;
        assert!(
            !concept_properties(&loser, &d)
                .iter()
                .any(|(k, _)| k == "synonym")
        );
    }
}
