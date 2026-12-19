//! `$compare` on `ValueSet`: how the codes of two value sets relate.
//!
//! The value sets are given inline (`thisValueSet`, `otherValueSet`) or by
//! canonical (`thisUrl`, `otherUrl`, with an optional `valueSetVersion`); on
//! the instance level (`ValueSet/{id}/$compare`) the addressed value set is
//! `this`. The answer is a `Parameters` resource whose `result` is one of
//! `same`, `subset` (this ⊂ other), `superset`, `overlapping`, `disjoint`,
//! `empty` (both are empty) or `indeterminate`, with a `message`; with
//! `diagnostics=true` it also says whether expansions were compared
//! (`performed-expansion`) and lists the `missing-codes` (in this, not
//! other), `extra-codes` (in other, not this) and `common-codes`.
//!
//! This is the tx.fhir.org candidate operation (FHIRsmith `tx/workers/compare.js`,
//! BSD-3, Health Intersections), ported. The definitions are compared first,
//! code system by code system: whole systems, code lists, and single `is-a`
//! filters, which are related through the code system's own subsumption. When
//! the definitions say nothing certain, the expansions are compared; when an
//! expansion fails or is not closed, the answer is `indeterminate`.
//!
//! Departures from FHIRsmith, all towards answering only what is known:
//! * two includes of a code system that resolve to different versions of it
//!   make the version matter (as filters do), so whole-system includes of
//!   different versions are not taken to be the same code set;
//! * value sets whose `compose.inactive` differ are compared by expansion;
//! * the outcome flags of the code systems compared accumulate (FHIRsmith's
//!   code-list comparison overwrote what earlier systems found);
//! * `is-a` filters on codes the code system finds `equivalent` share codes;
//! * a code system without its concepts at hand (one imported from its
//!   distribution files) is taken to have a multiple hierarchy, so two
//!   unrelated `is-a` filters over it are compared by expansion, not assumed
//!   to be disjoint.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, RawQuery, State},
    http::{HeaderMap, header},
    response::Response,
};
use helios_persistence::tenant::TenantContext;
use serde_json::{Value, json};

use crate::error::HtsError;
use crate::state::AppState;
use crate::traits::{CodeSystemOperations, TerminologyBackend, TerminologyMetadata};
use crate::types::{ResourceSearchQuery, SubsumesRequest, SubsumptionOutcome};

use super::format::{fhir_respond, negotiate_format};
use super::params::{
    collect_resource_params, extract_parameter_array, find_bool_param, find_resource_param,
    find_str_param, parse_query_string, query_params_to_fhir_params, split_canonical,
};

/// The most codes an expansion compared may have (as tx.fhir.org).
const EXPANSION_LIMIT: u64 = 10_000;

const UNCLOSED: &str = "http://hl7.org/fhir/StructureDefinition/valueset-unclosed";

/// Parameters of `$compare` itself, not passed on to the expansions.
const OWN_PARAMS: &[&str] = &[
    "thisValueSet",
    "otherValueSet",
    "thisUrl",
    "otherUrl",
    "valueSetVersion",
    "diagnostics",
    "url",
    "valueSet",
    "count",
    "offset",
    "limit",
    "excludeNested",
    "__max_expansion_size__",
];

// ── Handlers ───────────────────────────────────────────────────────────────────

/// `POST /ValueSet/$compare`
pub async fn compare_handler<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let params = prepare(extract_parameter_array(&body)?);
    Ok(fhir_respond(
        dispatch_tx!(state, params, process_compare)?,
        format,
    ))
}

/// `GET /ValueSet/$compare?thisUrl=…&otherUrl=…`
pub async fn get_compare_handler<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let pairs = parse_query_string(raw.as_deref().unwrap_or(""));
    let params = prepare(query_params_to_fhir_params(pairs));
    Ok(fhir_respond(process_compare(&state, params).await?, format))
}

/// `POST /ValueSet/{id}/$compare`: the addressed value set is `this`.
pub async fn compare_by_id_post<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
    body: Option<Json<Value>>,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let params = match body {
        Some(Json(v)) => extract_parameter_array(&v)?,
        None => Vec::new(),
    };
    let params = prepare(with_instance(&state, &id, params)?);
    Ok(fhir_respond(
        dispatch_tx!(state, params, process_compare)?,
        format,
    ))
}

/// `GET /ValueSet/{id}/$compare?otherUrl=…`: the addressed value set is `this`.
pub async fn get_compare_by_id<B: TerminologyBackend>(
    State(state): State<AppState<B>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, HtsError> {
    let accept = headers.get(header::ACCEPT).and_then(|v| v.to_str().ok());
    let format = negotiate_format(raw.as_deref(), accept);
    let pairs = parse_query_string(raw.as_deref().unwrap_or(""));
    let params = prepare(with_instance(
        &state,
        &id,
        query_params_to_fhir_params(pairs),
    )?);
    Ok(fhir_respond(process_compare(&state, params).await?, format))
}

/// `params` with the stored ValueSet `id` as `thisValueSet`.
fn with_instance<B: TerminologyBackend>(
    state: &AppState<B>,
    id: &str,
    mut params: Vec<Value>,
) -> Result<Vec<Value>, HtsError> {
    let vs = TerminologyMetadata::resource_json_by_id(state.backend(), "ValueSet", id)
        .ok_or_else(|| HtsError::NotFound(format!("ValueSet/{id} not found")))?;
    params.retain(|p| {
        !matches!(
            p.get("name").and_then(Value::as_str),
            Some("thisValueSet" | "thisUrl")
        )
    });
    params.insert(0, json!({"name": "thisValueSet", "resource": vs}));
    Ok(params)
}

/// The canonicals of `thisUrl` / `otherUrl` as `valueUri`, whatever type the
/// client sent them as, so that the request-supplied resources they name are
/// found (see [`crate::tx_resources::request_canonicals`]).
fn prepare(mut params: Vec<Value>) -> Vec<Value> {
    for p in &mut params {
        let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
        if !matches!(name, "thisUrl" | "otherUrl") {
            continue;
        }
        let Some(value) = super::params::find_str_param(std::slice::from_ref(p), name) else {
            continue;
        };
        *p = json!({"name": name, "valueUri": value});
    }
    params
}

// ── The operation ──────────────────────────────────────────────────────────────

/// `$compare`: read the two value sets and compare them.
pub(crate) async fn process_compare<B: TerminologyBackend>(
    state: &AppState<B>,
    params: Vec<Value>,
) -> Result<Value, HtsError> {
    let this_vs = read_value_set(state, &params, "this").await?;
    let other_vs = read_value_set(state, &params, "other").await?;
    Comparer::new(state, &params)
        .compare(&this_vs, &other_vs)
        .await
}

/// The value set to compare: the `{prefix}ValueSet` parameter, or the one
/// `{prefix}Url` names.
async fn read_value_set<B: TerminologyBackend>(
    state: &AppState<B>,
    params: &[Value],
    prefix: &str,
) -> Result<Value, HtsError> {
    if let Some(vs) = find_resource_param(params, &format!("{prefix}ValueSet")) {
        return Ok(vs);
    }
    let Some(raw) = find_str_param(params, &format!("{prefix}Url")) else {
        return Err(HtsError::coded(
            "required",
            "invalid-data",
            format!("Must provide either a {prefix}ValueSet resource or a {prefix}Url parameter"),
            None,
        ));
    };
    let (url, piped) = split_canonical(&raw);
    let version = find_str_param(params, "valueSetVersion").or(piped.map(str::to_owned));
    let mut lookup = vec![json!({"name": "url", "valueUri": url})];
    if let Some(v) = &version {
        lookup.push(json!({"name": "valueSetVersion", "valueString": v}));
    }
    for r in collect_resource_params(params, "tx-resource") {
        lookup.push(json!({"name": "tx-resource", "resource": r}));
    }
    super::validate_code::requested_value_set(state, &lookup)
        .await
        .ok_or_else(|| {
            HtsError::NotFound(match &version {
                Some(v) => format!("ValueSet not found: {url} version {v}"),
                None => format!("ValueSet not found: {url}"),
            })
        })
}

/// `url|version` of a resource.
fn vurl(r: &Value) -> String {
    let url = r.get("url").and_then(Value::as_str).unwrap_or("(no url)");
    match r.get("version").and_then(Value::as_str) {
        Some(v) => format!("{url}|{v}"),
        None => url.to_owned(),
    }
}

fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn outcome(code: &str, message: String) -> Value {
    json!({
        "resourceType": "Parameters",
        "parameter": [
            {"name": "result", "valueCode": code},
            {"name": "message", "valueString": message},
        ]
    })
}

/// What a code system is, as far as the comparison needs to know.
#[derive(Clone)]
struct CsInfo {
    url: String,
    version: Option<String>,
    /// `CodeSystem.versionNeeded`: its codes mean different things in
    /// different versions.
    version_needed: bool,
    /// Whether a concept may have more than one parent (unknown: yes).
    multi_hierarchy: bool,
}

/// Per code system: whether the comparison of the definitions depends on its
/// version (`criteria`), and whether codes are only the same in the same
/// version (`codes`).
#[derive(Clone, Copy)]
struct SystemUse {
    criteria: bool,
    codes: bool,
}

/// The includes and excludes of one code system (and version, when it
/// matters) on each side.
#[derive(Default)]
struct Group {
    url: String,
    version: Option<String>,
    this: Vec<Value>,
    other: Vec<Value>,
    this_ex: Vec<Value>,
    other_ex: Vec<Value>,
}

#[derive(Default)]
struct Status {
    empty: bool,
    left: bool,
    right: bool,
    fail: bool,
    common: bool,
    reason: Option<String>,
}

#[derive(Default)]
struct Diagnostics {
    /// From the expansions.
    missing: Vec<String>,
    extra: Vec<String>,
    common: Vec<String>,
    /// From comparing code lists.
    missing_codes: Vec<String>,
    extra_codes: Vec<String>,
    common_codes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    This,
    Other,
    ThisEx,
    OtherEx,
}

struct Comparer<'a, B: TerminologyBackend> {
    state: &'a AppState<B>,
    params: &'a [Value],
    ctx: TenantContext,
    code_systems: HashMap<(String, Option<String>), Option<CsInfo>>,
}

impl<'a, B: TerminologyBackend> Comparer<'a, B> {
    fn new(state: &'a AppState<B>, params: &'a [Value]) -> Self {
        Self {
            state,
            params,
            ctx: TenantContext::system(),
            code_systems: HashMap::new(),
        }
    }

    async fn compare(&mut self, this_vs: &Value, other_vs: &Value) -> Result<Value, HtsError> {
        let (this_url, other_url) = (vurl(this_vs), vurl(other_vs));
        let Some(this_c) = this_vs.get("compose").filter(|c| c.is_object()) else {
            return Ok(outcome(
                "indeterminate",
                format!("The ValueSet {this_url} has no compose"),
            ));
        };
        check_processable(this_vs, &this_url, this_c)?;
        let Some(other_c) = other_vs.get("compose").filter(|c| c.is_object()) else {
            return Ok(outcome(
                "indeterminate",
                format!("The ValueSet {other_url} has no compose"),
            ));
        };
        check_processable(other_vs, &other_url, other_c)?;

        let all: Vec<&Value> = ["include", "exclude"]
            .iter()
            .flat_map(|k| arr(this_c, k).iter().chain(arr(other_c, k)))
            .collect();
        let conflicting = self.conflicting_versions(&all).await?;

        let mut systems: HashMap<String, SystemUse> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        for (list, side) in [
            (arr(this_c, "include"), Side::This),
            (arr(other_c, "include"), Side::Other),
            (arr(this_c, "exclude"), Side::ThisEx),
            (arr(other_c, "exclude"), Side::OtherEx),
        ] {
            for inc in list {
                self.add_include(&mut systems, &mut groups, inc, side, &all, &conflicting)
                    .await?;
            }
        }

        let mut status = Status::default();
        let mut diagnostics = Diagnostics::default();
        let inactive = |c: &Value| c.get("inactive").and_then(Value::as_bool).unwrap_or(true);
        if inactive(this_c) != inactive(other_c) || multiple_versions(&systems, &groups) {
            status.fail = true;
        } else {
            for group in &mut groups {
                if group.url.is_empty() {
                    // Value set imports alone: not compared by definition.
                    status.fail = true;
                } else {
                    let cs = self
                        .code_system(&group.url, group.version.as_deref())
                        .await?;
                    self.compare_systems(&mut status, cs.as_ref(), group, &mut diagnostics)
                        .await?;
                }
            }
        }

        let mut expanded = false;
        if status.fail {
            status = Status::default();
            diagnostics = Diagnostics::default();
            expanded = true;
            self.compare_expansions(&systems, &mut status, this_vs, other_vs, &mut diagnostics)
                .await?;
        }

        let mut out = if status.fail {
            outcome(
                "indeterminate",
                format!(
                    "Unable to compare {this_url} and {other_url}: {}",
                    status.reason.unwrap_or_default()
                ),
            )
        } else if status.empty {
            outcome(
                "empty",
                format!("Both the value sets {this_url} and {other_url} are empty"),
            )
        } else if !status.common {
            outcome(
                "disjoint",
                format!("No shared codes between the value sets {this_url} and {other_url}"),
            )
        } else if !status.left && !status.right {
            outcome(
                "same",
                format!("The value sets {this_url} and {other_url} contain the same codes"),
            )
        } else if status.left && status.right {
            outcome(
                "overlapping",
                format!(
                    "Both value sets {this_url} and {other_url} contain the codes the other \
                     doesn't, but there is some overlap"
                ),
            )
        } else if status.left {
            outcome(
                "superset",
                format!("The valueSet {this_url} is a super-set of the valueSet {other_url}"),
            )
        } else {
            outcome(
                "subset",
                format!("The valueSet {this_url} is a sub-set of the valueSet {other_url}"),
            )
        };

        if find_bool_param(self.params, "diagnostics") == Some(true) {
            let list = out["parameter"].as_array_mut().expect("built above");
            list.push(json!({"name": "performed-expansion", "valueBoolean": expanded}));
            let mut push = |name: &str, codes: &[String]| {
                if !codes.is_empty() {
                    list.push(json!({"name": name, "valueString": codes.join(",")}));
                }
            };
            push("missing-codes", &diagnostics.missing);
            push("extra-codes", &diagnostics.extra);
            push("common-codes", &diagnostics.common);
            if !expanded {
                push("missing-codes", &diagnostics.missing_codes);
                push("extra-codes", &diagnostics.extra_codes);
                push("common-codes", &diagnostics.common_codes);
            }
        }
        Ok(out)
    }

    /// The code system `url` at `version` (the default version when
    /// unpinned), if this server has it.
    async fn code_system(
        &mut self,
        url: &str,
        version: Option<&str>,
    ) -> Result<Option<CsInfo>, HtsError> {
        if url.is_empty() {
            return Ok(None);
        }
        let key = (url.to_owned(), version.map(str::to_owned));
        if let Some(hit) = self.code_systems.get(&key) {
            return Ok(hit.clone());
        }
        let backend = self.state.backend();
        let version = match version {
            Some(v) => Some(v.to_owned()),
            None => {
                CodeSystemOperations::code_system_version_for_url(backend, &self.ctx, url).await?
            }
        };
        let found = CodeSystemOperations::find_stored(
            backend,
            &self.ctx,
            ResourceSearchQuery {
                url: Some(url.to_owned()),
                version: version.clone(),
                count: Some(1),
                ..Default::default()
            },
        )
        .await?
        .into_iter()
        .next();
        let info = found.map(|cs| CsInfo {
            url: url.to_owned(),
            version: str_of(&cs, "version").map(str::to_owned).or(version),
            version_needed: cs.get("versionNeeded").and_then(Value::as_bool) == Some(true),
            multi_hierarchy: url == crate::snomed::SNOMED_URL || multi_hierarchy(&cs),
        });
        self.code_systems.insert(key, info.clone());
        Ok(info)
    }

    /// The code systems whose includes and excludes name (or default to)
    /// more than one version.
    async fn conflicting_versions(&mut self, all: &[&Value]) -> Result<HashSet<String>, HtsError> {
        let mut versions: HashMap<String, HashSet<String>> = HashMap::new();
        for inc in all {
            let Some(system) = str_of(inc, "system") else {
                continue;
            };
            let version = match str_of(inc, "version") {
                Some(v) => Some(v.to_owned()),
                None => self
                    .code_system(system, None)
                    .await?
                    .and_then(|cs| cs.version),
            };
            if let Some(v) = version {
                versions.entry(system.to_owned()).or_default().insert(v);
            }
        }
        Ok(versions
            .into_iter()
            .filter(|(_, v)| v.len() > 1)
            .map(|(s, _)| s)
            .collect())
    }

    async fn add_include(
        &mut self,
        systems: &mut HashMap<String, SystemUse>,
        groups: &mut Vec<Group>,
        inc: &Value,
        side: Side,
        all: &[&Value],
        conflicting: &HashSet<String>,
    ) -> Result<(), HtsError> {
        let system = str_of(inc, "system").unwrap_or_default();
        let version = str_of(inc, "version");
        let cs = self.code_system(system, version).await?;
        let already = systems.get(system).is_some_and(|s| s.criteria);
        let has_filters = all
            .iter()
            .any(|c| str_of(c, "system") == Some(system) && !arr(c, "filter").is_empty());
        let matters = conflicting.contains(system)
            || cs.as_ref().is_some_and(|cs| {
                already
                    || ((version.is_some() || cs.version.is_some())
                        && (cs.version_needed || has_filters))
            });
        let key_version = if matters {
            cs.as_ref()
                .and_then(|cs| cs.version.clone())
                .or(version.map(str::to_owned))
        } else {
            None
        };
        systems.entry(system.to_owned()).or_insert(SystemUse {
            criteria: matters,
            codes: cs.as_ref().is_some_and(|cs| cs.version_needed),
        });
        let index = match groups
            .iter()
            .position(|g| g.url == system && g.version == key_version)
        {
            Some(i) => i,
            None => {
                groups.push(Group {
                    url: system.to_owned(),
                    version: key_version,
                    ..Default::default()
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[index];
        match side {
            Side::This => group.this.push(inc.clone()),
            Side::Other => group.other.push(inc.clone()),
            Side::ThisEx => group.this_ex.push(inc.clone()),
            Side::OtherEx => group.other_ex.push(inc.clone()),
        }
        Ok(())
    }

    /// Compare the includes of one code system by their definitions; sets
    /// `status.fail` when that says nothing certain.
    async fn compare_systems(
        &self,
        status: &mut Status,
        cs: Option<&CsInfo>,
        group: &mut Group,
        diagnostics: &mut Diagnostics,
    ) -> Result<(), HtsError> {
        if !group.this_ex.is_empty() || !group.other_ex.is_empty() {
            status.fail = true;
            status.common = true;
            return Ok(());
        }
        if has_value_sets(&group.this) || has_value_sets(&group.other) {
            status.fail = true;
            return Ok(());
        }
        if has_concepts_and_filters(&group.this) || has_concepts_and_filters(&group.other) {
            status.fail = true;
            return Ok(());
        }
        tidy_includes(&mut group.this);
        tidy_includes(&mut group.other);
        let (this, other) = (&group.this, &group.other);
        if this.is_empty() {
            status.right = true;
        } else if other.is_empty() {
            status.left = true;
        } else if is_full_system(&this[0]) && is_full_system(&other[0]) {
            status.common = true;
        } else if is_full_system(&this[0]) {
            status.common = true;
            status.left = true;
        } else if is_full_system(&other[0]) {
            status.common = true;
            status.right = true;
        } else if this.len() > 1 || other.len() > 1 {
            // Several lists and filters may overlap in too many ways: they
            // must be identical.
            status.common = true;
            if this.len() != other.len()
                || this
                    .iter()
                    .zip(other)
                    .any(|(t, o)| !includes_identical(t, o))
            {
                status.fail = true;
            }
        } else if is_concepts(&this[0]) && is_concepts(&other[0]) {
            compare_code_lists(status, &this[0], &other[0], diagnostics);
        } else if is_filter(&this[0]) && is_filter(&other[0]) {
            if !self
                .filter_sets_match(status, cs, &this[0], &other[0])
                .await?
            {
                status.fail = true;
            }
        } else {
            status.fail = true;
        }
        Ok(())
    }

    /// Whether the filters of two includes can be related; sets the flags
    /// when they can.
    async fn filter_sets_match(
        &self,
        status: &mut Status,
        cs: Option<&CsInfo>,
        t: &Value,
        o: &Value,
    ) -> Result<bool, HtsError> {
        let (mut tf, mut of) = (arr(t, "filter").to_vec(), arr(o, "filter").to_vec());
        if tf.len() != of.len() {
            return Ok(false);
        }
        if tf.len() > 1 {
            // How several filters interact is not guessed at: identical or
            // nothing.
            tf.sort_by(filter_cmp);
            of.sort_by(filter_cmp);
            if tf.iter().zip(&of).any(|(a, b)| !filter_eq(a, b)) {
                return Ok(false);
            }
            status.common = true;
            return Ok(true);
        }
        let (tf, of) = (&tf[0], &of[0]);
        let field = |f: &Value, k: &str| f.get(k).and_then(Value::as_str).map(str::to_owned);
        if field(tf, "property") != field(of, "property") || field(tf, "op") != field(of, "op") {
            return Ok(false);
        }
        if field(tf, "value") == field(of, "value") {
            status.common = true;
            return Ok(true);
        }
        if field(tf, "op").as_deref() != Some("is-a") {
            return Ok(false);
        }
        let (Some(cs), Some(a), Some(b)) = (cs, field(tf, "value"), field(of, "value")) else {
            return Ok(false);
        };
        let req = SubsumesRequest {
            system: cs.url.clone(),
            version: cs.version.clone(),
            code_a: a,
            code_b: b,
        };
        // A filter on a code the code system does not have says nothing
        // about how the two relate: the expansions are compared instead.
        let outcome =
            match CodeSystemOperations::subsumes(self.state.backend(), &self.ctx, req).await {
                Ok(resp) => resp.outcome,
                Err(HtsError::NotFound(_) | HtsError::NotSupported(_)) => return Ok(false),
                Err(e) => return Err(e),
            };
        match outcome {
            SubsumptionOutcome::Equivalent => status.common = true,
            SubsumptionOutcome::Subsumes => {
                status.common = true;
                status.left = true;
            }
            SubsumptionOutcome::SubsumedBy => {
                status.common = true;
                status.right = true;
            }
            // Unrelated codes have no descendants in common only in a tree.
            SubsumptionOutcome::NotSubsumed if !cs.multi_hierarchy => {
                status.left = true;
                status.right = true;
            }
            SubsumptionOutcome::NotSubsumed => return Ok(false),
        }
        Ok(true)
    }

    async fn compare_expansions(
        &self,
        systems: &HashMap<String, SystemUse>,
        status: &mut Status,
        this_vs: &Value,
        other_vs: &Value,
        diagnostics: &mut Diagnostics,
    ) -> Result<(), HtsError> {
        let this = self.expand(this_vs).await;
        let other = self.expand(other_vs).await;
        let (this, other) = match (this, other) {
            (Ok(t), Ok(o)) => (t, o),
            (t, o) => {
                status.fail = true;
                status.reason = Some(match (t, o) {
                    (Err(a), Err(b)) if a == b => format!("Both expansions failed: {a}"),
                    (Err(a), Err(b)) => {
                        format!("Both expansions failed with different errors: {a}; {b}")
                    }
                    (Err(a), _) => format!("This expansion failed: {a}"),
                    (_, Err(b)) => format!("Other expansion failed: {b}"),
                    _ => unreachable!("one failed"),
                });
                return Ok(());
            }
        };
        let unclosed = |vs: &Value| {
            arr(&vs["expansion"], "extension")
                .iter()
                .any(|e| str_of(e, "url") == Some(UNCLOSED))
        };
        match (unclosed(&this), unclosed(&other)) {
            (false, false) => {}
            (t, o) => {
                status.fail = true;
                status.reason = Some(
                    match (t, o) {
                        (true, true) => "Both expansions are unclosed.",
                        (true, false) => "This expansion is unclosed.",
                        _ => "Other expansion is unclosed.",
                    }
                    .to_owned(),
                );
                return Ok(());
            }
        }
        let mut left = Vec::new();
        flatten(arr(&this["expansion"], "contains"), &mut left);
        let mut right = Vec::new();
        flatten(arr(&other["expansion"], "contains"), &mut right);
        if left.is_empty() && right.is_empty() {
            status.empty = true;
            return Ok(());
        }
        let same = |l: &Value, r: &Value| {
            let system = str_of(l, "system");
            if system != str_of(r, "system") || str_of(l, "code") != str_of(r, "code") {
                return false;
            }
            let version_matters = system.and_then(|s| systems.get(s)).is_some_and(|s| s.codes);
            !version_matters || str_of(l, "version") == str_of(r, "version")
        };
        let code = |c: &Value| str_of(c, "code").unwrap_or_default().to_owned();
        let mut unmatched_right: Vec<&Value> = right.clone();
        let (mut matched, mut unmatched_left) = (Vec::new(), Vec::new());
        for l in &left {
            match unmatched_right.iter().position(|r| same(l, r)) {
                Some(i) => {
                    unmatched_right.remove(i);
                    matched.push(code(l));
                }
                None => unmatched_left.push(code(l)),
            }
        }
        let extra: Vec<String> = unmatched_right.into_iter().map(code).collect();
        status.common = !matched.is_empty();
        status.left = !unmatched_left.is_empty();
        status.right = !extra.is_empty();
        if status.left || status.right {
            diagnostics.common = matched;
        }
        diagnostics.missing = unmatched_left;
        diagnostics.extra = extra;
        Ok(())
    }

    /// The expansion of `vs` (as `$expand` would give it, flat and within
    /// [`EXPANSION_LIMIT`]), or why there is none.
    async fn expand(&self, vs: &Value) -> Result<Value, String> {
        let mut params: Vec<Value> = self
            .params
            .iter()
            .filter(|p| {
                !p.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| OWN_PARAMS.contains(&n))
            })
            .cloned()
            .collect();
        params.push(json!({"name": "valueSet", "resource": vs}));
        params.push(json!({"name": "excludeNested", "valueBoolean": true}));
        params.push(json!({"name": "limit", "valueInteger": EXPANSION_LIMIT}));
        let bytes = super::expand::process_expand(self.state, params)
            .await
            .map_err(|e| error_text(&e))?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }
}

/// The message of an error, as its OperationOutcome gives it.
fn error_text(e: &HtsError) -> String {
    e.to_operation_outcome()["issue"][0]["details"]["text"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| e.to_string())
}

/// Refuse a value set whose meaning this server does not fully understand.
fn check_processable(vs: &Value, label: &str, compose: &Value) -> Result<(), HtsError> {
    crate::request_guard::check_resource(vs)?;
    if compose.get("lockedDate").is_some() {
        return Err(HtsError::coded(
            "business-rule",
            "vs-invalid",
            format!(
                "Cannot process ValueSet {label} due to the presence of a lockedDate on the compose"
            ),
            None,
        ));
    }
    Ok(())
}

/// Whether a code system whose definitions are version-dependent appears in
/// the comparison with more than one version.
fn multiple_versions(systems: &HashMap<String, SystemUse>, groups: &[Group]) -> bool {
    systems
        .iter()
        .filter(|(url, s)| s.criteria && !url.is_empty())
        .any(|(url, _)| groups.iter().filter(|g| &g.url == url).count() > 1)
}

/// Whether a concept of the CodeSystem resource `cs` has more than one
/// parent, by nesting or `parent` / `subsumedBy` properties. A resource
/// without its concepts (content imported from distribution files) might.
fn multi_hierarchy(cs: &Value) -> bool {
    let concepts = arr(cs, "concept");
    if concepts.is_empty() {
        return true;
    }
    let parent_props: HashSet<&str> = arr(cs, "property")
        .iter()
        .filter(|p| {
            matches!(str_of(p, "code"), Some("parent" | "subsumedBy"))
                || str_of(p, "uri") == Some("http://hl7.org/fhir/concept-properties#parent")
        })
        .filter_map(|p| str_of(p, "code"))
        .chain(["parent", "subsumedBy"])
        .collect();
    let mut parents: HashMap<String, HashSet<String>> = HashMap::new();
    fn walk(
        list: &[Value],
        parent: Option<&str>,
        props: &HashSet<&str>,
        out: &mut HashMap<String, HashSet<String>>,
    ) {
        for c in list {
            let Some(code) = str_of(c, "code") else {
                continue;
            };
            let entry = out.entry(code.to_owned()).or_default();
            if let Some(p) = parent {
                entry.insert(p.to_owned());
            }
            for prop in arr(c, "property") {
                if str_of(prop, "code").is_some_and(|k| props.contains(k))
                    && let Some(v) = str_of(prop, "valueCode").or(str_of(prop, "valueString"))
                {
                    entry.insert(v.to_owned());
                }
            }
            walk(arr(c, "concept"), Some(code), props, out);
        }
    }
    walk(concepts, None, &parent_props, &mut parents);
    parents.values().any(|p| p.len() > 1)
}

fn flatten<'v>(contains: &'v [Value], out: &mut Vec<&'v Value>) {
    for c in contains {
        if str_of(c, "code").is_some() {
            out.push(c);
        }
        flatten(arr(c, "contains"), out);
    }
}

fn has_value_sets(list: &[Value]) -> bool {
    list.iter().any(|inc| !arr(inc, "valueSet").is_empty())
}

fn has_concepts_and_filters(list: &[Value]) -> bool {
    list.iter()
        .any(|inc| !arr(inc, "concept").is_empty() && !arr(inc, "filter").is_empty())
}

fn is_full_system(inc: &Value) -> bool {
    arr(inc, "concept").is_empty() && arr(inc, "filter").is_empty()
}

fn is_filter(inc: &Value) -> bool {
    !arr(inc, "filter").is_empty()
}

fn is_concepts(inc: &Value) -> bool {
    !arr(inc, "concept").is_empty() && !is_filter(inc)
}

/// An approximation of JavaScript's `localeCompare` (case folded first),
/// so that code lists are listed as tx.fhir.org lists them.
fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn field<'v>(v: &'v Value, key: &str) -> &'v str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn filter_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    locale_cmp(field(a, "property"), field(b, "property"))
        .then_with(|| locale_cmp(field(a, "op"), field(b, "op")))
        .then_with(|| locale_cmp(field(a, "value"), field(b, "value")))
}

fn filter_eq(a: &Value, b: &Value) -> bool {
    ["property", "op", "value"]
        .iter()
        .all(|k| a.get(*k) == b.get(*k))
}

/// Merge the code lists of one code system into one, sort codes and filters,
/// and order the includes: whole systems, code lists, then filters.
fn tidy_includes(list: &mut Vec<Value>) {
    let mut collector: Option<usize> = None;
    let mut i = list.len();
    while i > 0 {
        i -= 1;
        let inc = &list[i];
        if str_of(inc, "system").is_some() && inc.get("concept").is_some() && !is_filter(inc) {
            match collector {
                Some(c) => {
                    let moved = arr(&list[i], "concept").to_vec();
                    let target = &mut list[c];
                    if let Some(a) = target.get_mut("concept").and_then(Value::as_array_mut) {
                        a.extend(moved);
                    }
                    list.remove(i);
                    collector = Some(c - 1);
                }
                None => collector = Some(i),
            }
        }
    }
    for inc in list.iter_mut() {
        if let Some(a) = inc.get_mut("concept").and_then(Value::as_array_mut) {
            a.sort_by(|x, y| locale_cmp(field(x, "code"), field(y, "code")));
        }
        if let Some(a) = inc.get_mut("filter").and_then(Value::as_array_mut) {
            a.sort_by(filter_cmp);
        }
    }
    let rank = |inc: &Value| {
        if str_of(inc, "system").is_none() {
            return 0;
        }
        match (
            arr(inc, "concept").is_empty(),
            arr(inc, "filter").is_empty(),
        ) {
            (true, true) => 1,
            (false, true) => 2,
            (true, false) => 3,
            (false, false) => 4,
        }
    };
    list.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then_with(|| {
            match (arr(a, "filter").first(), arr(b, "filter").first()) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Less,
                (Some(_), None) => std::cmp::Ordering::Greater,
                (Some(x), Some(y)) => filter_cmp(x, y),
            }
        })
    });
}

fn compare_code_lists(status: &mut Status, t: &Value, o: &Value, diagnostics: &mut Diagnostics) {
    fn codes(inc: &Value) -> Vec<String> {
        let mut seen = HashSet::new();
        arr(inc, "concept")
            .iter()
            .map(|c| field(c, "code").to_owned())
            .filter(|c| seen.insert(c.clone()))
            .collect()
    }
    let (t, o) = (codes(t), codes(o));
    let (ts, os): (HashSet<&String>, HashSet<&String>) = (t.iter().collect(), o.iter().collect());
    // Listed for the last code system compared, as tx.fhir.org does.
    diagnostics.common_codes = t.iter().filter(|c| os.contains(c)).cloned().collect();
    diagnostics.missing_codes = t.iter().filter(|c| !os.contains(c)).cloned().collect();
    diagnostics.extra_codes = o.iter().filter(|c| !ts.contains(c)).cloned().collect();
    status.common |= !diagnostics.common_codes.is_empty();
    status.left |= !diagnostics.missing_codes.is_empty();
    status.right |= !diagnostics.extra_codes.is_empty();
}

fn includes_identical(t: &Value, o: &Value) -> bool {
    let (tc, oc) = (arr(t, "concept"), arr(o, "concept"));
    let (tf, of) = (arr(t, "filter"), arr(o, "filter"));
    tc.len() == oc.len()
        && tc
            .iter()
            .zip(oc)
            .all(|(a, b)| a.get("code") == b.get("code"))
        && tf.len() == of.len()
        && tf.iter().zip(of).all(|(a, b)| filter_eq(a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidy_merges_code_lists_and_orders_includes() {
        let mut list = vec![
            json!({"system": "s", "filter": [{"property": "concept", "op": "is-a", "value": "A"}]}),
            json!({"system": "s", "concept": [{"code": "b"}]}),
            json!({"system": "s", "concept": [{"code": "a"}, {"code": "C"}]}),
        ];
        tidy_includes(&mut list);
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0]["concept"],
            json!([{"code": "a"}, {"code": "b"}, {"code": "C"}])
        );
        assert!(is_filter(&list[1]));
    }

    #[test]
    fn multi_hierarchy_from_nesting_and_parent_properties() {
        let tree = json!({"concept": [{"code": "r", "concept": [{"code": "a"}, {"code": "b"}]}]});
        assert!(!multi_hierarchy(&tree));
        let dag = json!({"concept": [
            {"code": "r", "concept": [{"code": "a"}]},
            {"code": "x", "concept": [{"code": "a2", "property": [{"code": "parent", "valueCode": "r"}]}]}
        ]});
        assert!(multi_hierarchy(&dag));
        // Concepts not at hand: assume the worst.
        assert!(multi_hierarchy(&json!({"content": "not-present"})));
    }

    #[test]
    fn code_lists_accumulate_status_across_systems() {
        let mut status = Status {
            common: true,
            ..Default::default()
        };
        let mut d = Diagnostics::default();
        compare_code_lists(
            &mut status,
            &json!({"concept": [{"code": "x"}]}),
            &json!({"concept": [{"code": "y"}]}),
            &mut d,
        );
        // An earlier system's shared codes are not forgotten.
        assert!(status.common && status.left && status.right);
    }
}
