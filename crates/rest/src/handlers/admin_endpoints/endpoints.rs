//! HTTP handlers of `/admin/endpoints` and `/admin/secrets/$rewrap`: JSON
//! parsing, `If-Match`, status codes and headers around the
//! [service](super::service), which holds every rule (shared with the
//! manager console).

use axum::{
    Extension, Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use helios_endpoints::model::{EndpointAuth, EndpointStatus};
use helios_endpoints::secret::redact_sealed;
use helios_endpoints::sync::DuplicateRequest;
use helios_endpoints::{Actor, Endpoint};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::error::{ApiError, ApiResult, Issue};
use super::service::Written;
use super::spec_input;
use super::{AdminEndpointsState, etag, expected_revision};

/// The JSON of one endpoint: redacted, plus its public base URL.
pub(crate) fn view(state: &AdminEndpointsState, e: &Endpoint) -> Value {
    let mut v = e.redacted();
    if let Some(o) = v.as_object_mut() {
        o.insert("publicBaseUrl".into(), json!(state.public_base(e)));
    }
    v
}

fn with_etag(mut response: Response, revision: u64) -> Response {
    if let Ok(v) = HeaderValue::from_str(&etag(revision)) {
        response.headers_mut().insert(header::ETAG, v);
    }
    response
}

fn endpoint_response(
    state: &AdminEndpointsState,
    status: StatusCode,
    e: &Endpoint,
    warnings: Vec<String>,
) -> Response {
    let mut body = view(state, e);
    if !warnings.is_empty() {
        body["warnings"] = json!(warnings);
    }
    let mut r = with_etag((status, Json(body)).into_response(), e.revision);
    if status == StatusCode::CREATED
        && let Ok(v) = HeaderValue::from_str(&format!("admin/endpoints/{}", e.name()))
    {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r
}

fn written(state: &AdminEndpointsState, status: StatusCode, w: Written) -> Response {
    endpoint_response(state, status, &w.endpoint, w.warnings)
}

pub(crate) async fn load(state: &AdminEndpointsState, name: &str) -> ApiResult<Endpoint> {
    state.get_endpoint(name).await
}

fn json_body<T: serde::de::DeserializeOwned>(body: &[u8], what: &str) -> ApiResult<T> {
    let obj = spec_input::json_object(body)?;
    serde_json::from_value(Value::Object(obj)).map_err(|e| {
        ApiError::unprocessable(vec![Issue {
            code: "invalid",
            message: format!("invalid {what}: {e}"),
            field: None,
        }])
    })
}

// ------------------------------------------------------------------ list / get

/// Query of `GET /admin/endpoints`.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    /// Comma list: `deleted`, `stats`.
    #[serde(default)]
    include: Option<String>,
}

/// `GET /admin/endpoints`
pub async fn list_handler(
    State(state): State<AdminEndpointsState>,
    Query(q): Query<ListQuery>,
    request_extensions: axum::http::Extensions,
) -> ApiResult<Response> {
    // A console user without a server-wide role lists only the endpoints
    // they hold a role on (never deleted ones); the rest do not exist for
    // them.
    let visibility = super::authz::visibility(&request_extensions);
    let include: Vec<String> = q
        .include
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    for i in &include {
        if !matches!(i.as_str(), "deleted" | "stats") {
            return Err(ApiError::bad_request(format!(
                "unknown include {i:?} (allowed: deleted, stats)"
            )));
        }
    }
    let deleted = include.iter().any(|i| i == "deleted");
    let stats = include.iter().any(|i| i == "stats");
    let list = state.list_endpoints(deleted).await?;
    let epoch = state.epoch().await?;
    let mut out = Vec::with_capacity(list.len());
    for e in &list {
        if !visibility.sees_all()
            && (e.spec.status == EndpointStatus::Deleted || !visibility.sees(e.name()))
        {
            continue;
        }
        let mut v = view(&state, e);
        if stats && e.spec.status != EndpointStatus::Deleted {
            match state.tenant_stats(e).await {
                Some(Ok(s)) => v["stats"] = json!(s),
                Some(Err(err)) => v["stats"] = json!({"error": err.to_string()}),
                None => {}
            }
        }
        out.push(v);
    }
    Ok(Json(json!({"total": out.len(), "epoch": epoch, "endpoints": out})).into_response())
}

/// `GET /admin/endpoints/{name}`
pub async fn get_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let e = load(&state, &name).await?;
    let tag = etag(e.revision);
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(',')
                .map(|t| t.trim().trim_start_matches("W/"))
                .any(|t| t == tag || t == "*")
        });
    if not_modified {
        return Ok(with_etag(
            StatusCode::NOT_MODIFIED.into_response(),
            e.revision,
        ));
    }
    Ok(endpoint_response(&state, StatusCode::OK, &e, Vec::new()))
}

// ------------------------------------------------------------------ create / replace / patch

/// `POST /admin/endpoints`
pub async fn create_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    body: Bytes,
) -> ApiResult<Response> {
    let input = spec_input::parse_create(spec_input::json_object(&body)?)?;
    let w = state
        .create_endpoint(input.spec, input.secrets, &actor)
        .await?;
    Ok(written(&state, StatusCode::CREATED, w))
}

fn status_given(obj: &Map<String, Value>) -> bool {
    obj.get("status").is_some_and(|v| !v.is_null())
}

/// `403` when a caller who is not a system-admin would open the endpoint's
/// FHIR API to anonymous callers (auth `off` or `write-protect`).
fn guard_fhir_access(
    extensions: &axum::http::Extensions,
    current: &helios_endpoints::EndpointSpec,
    next: &helios_endpoints::EndpointSpec,
) -> ApiResult<()> {
    if super::authz::may_open_fhir_access(extensions)
        || super::service::opens_fhir_access(current, next, super::service::server_auth_mode())
            .is_none()
    {
        return Ok(());
    }
    Err(ApiError::new(
        StatusCode::FORBIDDEN,
        "forbidden",
        AdminEndpointsState::OPEN_FHIR_ACCESS_NEEDS_SYSTEM_ADMIN,
    ))
}

/// `PUT /admin/endpoints/{name}`
pub async fn put_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    headers: HeaderMap,
    request_extensions: axum::http::Extensions,
    body: Bytes,
) -> ApiResult<Response> {
    let current = load(&state, &name).await?;
    let expected = expected_revision(&headers, current.revision, true)?;
    let obj = spec_input::json_object(&body)?;
    let given = status_given(&obj);
    let mut input = spec_input::parse_replace(obj, &current.spec)?;
    if !given {
        input.spec.status = current.spec.status;
    }
    guard_fhir_access(&request_extensions, &current.spec, &input.spec)?;
    let w = state
        .update_endpoint(
            &name,
            expected,
            input.spec,
            input.secrets,
            &actor,
            "replaced",
        )
        .await?;
    Ok(written(&state, StatusCode::OK, w))
}

/// `PATCH /admin/endpoints/{name}` (`application/merge-patch+json`)
pub async fn patch_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    headers: HeaderMap,
    request_extensions: axum::http::Extensions,
    body: Bytes,
) -> ApiResult<Response> {
    if let Some(ct) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        let ct = ct.to_ascii_lowercase();
        if !(ct.starts_with("application/merge-patch+json") || ct.starts_with("application/json")) {
            return Err(ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "not-supported",
                "PATCH takes a JSON merge patch (application/merge-patch+json)",
            ));
        }
    }
    let current = load(&state, &name).await?;
    let expected = expected_revision(&headers, current.revision, true)?;
    let input = spec_input::parse_patch(spec_input::json_object(&body)?, &current.spec)?;
    guard_fhir_access(&request_extensions, &current.spec, &input.spec)?;
    let w = state
        .update_endpoint(
            &name,
            expected,
            input.spec,
            input.secrets,
            &actor,
            "patched",
        )
        .await?;
    Ok(written(&state, StatusCode::OK, w))
}

// ------------------------------------------------------------------ status

async fn status_route(
    state: &AdminEndpointsState,
    actor: &Actor,
    name: &str,
    headers: &HeaderMap,
    status: EndpointStatus,
) -> ApiResult<Response> {
    let current = load(state, name).await?;
    let expected = expected_revision(headers, current.revision, false)?;
    let e = state
        .set_endpoint_status(name, Some(expected), status, actor)
        .await?;
    Ok(endpoint_response(state, StatusCode::OK, &e, Vec::new()))
}

/// `POST /admin/endpoints/{name}/$enable`
pub async fn enable_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    status_route(&state, &actor, &name, &headers, EndpointStatus::Enabled).await
}

/// `POST /admin/endpoints/{name}/$disable`
pub async fn disable_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    status_route(&state, &actor, &name, &headers, EndpointStatus::Disabled).await
}

// ------------------------------------------------------------------ delete

/// Query of `DELETE /admin/endpoints/{name}`.
#[derive(Debug, Default, Deserialize)]
pub struct DeleteQuery {
    /// Must repeat the endpoint name.
    #[serde(default)]
    confirm: Option<String>,
    /// Also purge the endpoint's tenant data.
    #[serde(default)]
    purge: bool,
}

/// `DELETE /admin/endpoints/{name}?confirm={name}[&purge=true]` (see
/// [`AdminEndpointsState::delete_endpoint`]).
pub async fn delete_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    Query(q): Query<DeleteQuery>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    if q.confirm.as_deref() != Some(name.as_str()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "required",
            format!("deleting an endpoint needs ?confirm={name}"),
        ));
    }
    let current = load(&state, &name).await?;
    let expected = expected_revision(&headers, current.revision, false)?;
    let d = state
        .delete_endpoint(&name, Some(expected), q.purge, &actor)
        .await?;
    Ok(Json(json!({
        "endpoint": view(&state, &d.endpoint),
        "purged": d.resources_removed.is_some(),
        "resourcesRemoved": d.resources_removed,
        "syncJobsRemoved": d.sync_jobs_removed,
    }))
    .into_response())
}

// ------------------------------------------------------------------ history

/// Query of `GET /admin/endpoints/{name}/history`.
#[derive(Debug, Default, Deserialize)]
pub struct HistoryQuery {
    #[serde(default)]
    limit: Option<usize>,
}

/// `GET /admin/endpoints/{name}/history`
pub async fn history_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    Query(q): Query<HistoryQuery>,
) -> ApiResult<Response> {
    let (e, revisions) = state.endpoint_history(&name, q.limit.unwrap_or(50)).await?;
    let mut v =
        serde_json::to_value(&revisions).map_err(|err| ApiError::internal(err.to_string()))?;
    redact_sealed(&mut v);
    Ok(Json(json!({"name": name, "id": e.id, "revisions": v})).into_response())
}

// ------------------------------------------------------------------ duplicate / test-auth

/// `POST /admin/endpoints/{name}/$duplicate` → `202` + `Location` of the job.
pub async fn duplicate_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
    Query(q): Query<DuplicateQuery>,
    body: Bytes,
) -> ApiResult<Response> {
    load(&state, &name).await?;
    // `purgeLeftover` (query or body member) is not part of the request
    // the sync job keeps.
    let mut purge_leftover = q.purge_leftover;
    let body = match serde_json::from_slice::<Value>(&body) {
        Ok(Value::Object(mut obj)) => {
            if let Some(v) = obj.remove("purgeLeftover") {
                purge_leftover |= v
                    .as_bool()
                    .ok_or_else(|| ApiError::bad_request("purgeLeftover must be a boolean"))?;
            }
            Bytes::from(serde_json::to_vec(&obj).unwrap_or_default())
        }
        _ => body,
    };
    let request: DuplicateRequest = json_body(&body, "duplicate request")?;
    let started = state
        .duplicate_endpoint_with(&name, request, purge_leftover, &actor)
        .await?;
    let mut r = (StatusCode::ACCEPTED, Json(json!(started))).into_response();
    if let Ok(v) = HeaderValue::from_str(&started.status_url) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    Ok(r)
}

/// Query of `POST /admin/endpoints/{name}/$duplicate`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateQuery {
    /// Purge leftover data of a deleted endpoint in the target tenant first.
    #[serde(default)]
    purge_leftover: bool,
}

/// `GET /admin/endpoints/{name}/tenant`: what the endpoint's tenant holds and
/// which other live endpoints use it (whether a delete may purge it). For a
/// caller who cannot see every endpoint, hidden endpoints and sync jobs are
/// left out and `purgeAllowed` is omitted (it would reveal a hidden sharer).
pub async fn tenant_usage_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    request_extensions: axum::http::Extensions,
) -> ApiResult<Response> {
    let mut usage = state.tenant_usage(&name).await?;
    let allowed = usage.purge_allowed();
    // Endpoints the caller cannot see are not named (nor are sync jobs,
    // which name both ends); only deleting tells whether the data is shared.
    let visibility = super::authz::visibility(&request_extensions);
    if !visibility.sees_all() {
        usage.shared_with.retain(|n| visibility.sees(n));
        usage.sync_jobs.clear();
    }
    let mut body = json!(usage);
    // `purgeAllowed` says whether any other endpoint shares the tenant, so a
    // caller who cannot see every endpoint does not get it.
    if visibility.sees_all() {
        body["purgeAllowed"] = json!(allowed);
    }
    Ok(Json(body).into_response())
}

/// `POST /admin/endpoints/{name}/provisioning/$purge-and-retry`: the copy
/// failed because the new endpoint's tenant already held data; purge it and
/// retry the copy.
pub async fn purge_and_retry_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(name): Path<String>,
) -> ApiResult<Response> {
    let removed = state.purge_and_retry_provisioning(&name, &actor).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "endpoint": name, "resourcesRemoved": removed })),
    )
        .into_response())
}

/// `GET /admin/endpoints/$leftover-data`: tenants of deleted endpoints that
/// still hold data.
pub async fn leftover_handler(State(state): State<AdminEndpointsState>) -> ApiResult<Response> {
    let tenants = state.leftover_tenants().await?;
    Ok(Json(json!({ "tenants": tenants })).into_response())
}

/// Query of `DELETE /admin/endpoints/$leftover-data/{tenant}`.
#[derive(Debug, Default, Deserialize)]
pub struct PurgeLeftoverQuery {
    /// Must repeat the tenant id.
    #[serde(default)]
    confirm: Option<String>,
}

/// `DELETE /admin/endpoints/$leftover-data/{tenant}?confirm={tenant}`.
pub async fn purge_leftover_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    Path(tenant): Path<String>,
    Query(q): Query<PurgeLeftoverQuery>,
) -> ApiResult<Response> {
    if q.confirm.as_deref() != Some(tenant.as_str()) {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "required",
            format!("purging leftover data needs ?confirm={tenant}"),
        ));
    }
    let removed = state.purge_leftover(&tenant, &actor).await?;
    Ok(Json(json!({ "tenant": tenant, "resourcesRemoved": removed })).into_response())
}

/// `POST /admin/endpoints/{name}/$test-auth`. Body: empty (the stored auth
/// section), an `EndpointAuth` (unsaved settings), or
/// `{"auth": EndpointAuth?, "token": "<jwt>"?}` to also check a token.
pub async fn test_auth_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let (auth, token) = auth_body(&body)?;
    let report = state
        .test_endpoint_auth(Some(&name), auth, token.as_deref())
        .await?;
    Ok(Json(json!(report)).into_response())
}

/// Body of `$test-auth` / `$verify-auth`: empty, an `EndpointAuth`, or
/// `{"auth": EndpointAuth?, "token": "<jwt>"?}`.
fn auth_body(body: &[u8]) -> ApiResult<(Option<EndpointAuth>, Option<String>)> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok((None, None));
    }
    let obj = spec_input::json_object(body)?;
    if obj.contains_key("token") || obj.contains_key("auth") {
        let token = match obj.get("token") {
            None | Some(Value::Null) => None,
            Some(Value::String(t)) if t.trim().is_empty() => None,
            Some(Value::String(t)) => Some(t.clone()),
            Some(_) => {
                return Err(ApiError::invalid_field("token", "must be a JWT string"));
            }
        };
        let auth =
            match obj.get("auth") {
                None | Some(Value::Null) => None,
                Some(a) => Some(serde_json::from_value::<EndpointAuth>(a.clone()).map_err(
                    |e| ApiError::invalid_field("auth", format!("invalid auth section: {e}")),
                )?),
            };
        Ok((auth, token))
    } else {
        Ok((Some(json_body(body, "auth section")?), None))
    }
}

/// `POST /admin/endpoints/{name}/$verify-auth`: the step-by-step
/// verification (`VerifyReport`, kind `endpoint-auth`) of the stored auth
/// (empty body; the effective server settings when the endpoint inherits
/// them) or of unsaved settings (`{"auth": …, "token": …}`). Always `200`
/// with the report once the body parses; failures are steps.
pub async fn verify_auth_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    request_extensions: axum::http::Extensions,
    body: Bytes,
) -> ApiResult<Response> {
    let (auth, token) = auth_body(&body)?;
    let mut report = state
        .verify_endpoint_auth(Some(&name), auth, token.as_deref())
        .await?;
    let visibility = super::authz::visibility(&request_extensions);
    super::service::redact_endpoint_names(&mut report, |n| visibility.sees(n));
    Ok(Json(json!(report)).into_response())
}

/// `POST /admin/endpoints/$verify-auth`: [`verify_auth_handler`] for an
/// endpoint that does not exist yet (the new-endpoint wizard); an auth
/// section is required.
pub async fn verify_new_auth_handler(
    State(state): State<AdminEndpointsState>,
    body: Bytes,
) -> ApiResult<Response> {
    let (auth, token) = auth_body(&body)?;
    let report = state
        .verify_endpoint_auth(None, auth, token.as_deref())
        .await?;
    Ok(Json(json!(report)).into_response())
}

/// Body of `POST /admin/endpoints/$verify-terminology`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyTerminologyBody {
    /// Terminology server base URL.
    pub url: String,
    /// Bearer token the server is called with.
    #[serde(default)]
    pub token: Option<String>,
    /// Request timeout (default 10).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

/// `POST /admin/endpoints/$verify-terminology` → `VerifyReport` (kind
/// `terminology`).
pub async fn verify_terminology_handler(
    State(state): State<AdminEndpointsState>,
    body: Bytes,
) -> ApiResult<Response> {
    let b: VerifyTerminologyBody = json_body(&body, "terminology verification request")?;
    let report = state
        .verify_terminology(&b.url, b.token.as_deref(), b.timeout_secs)
        .await?;
    Ok(Json(json!(report)).into_response())
}

// ------------------------------------------------------------------ stats / audit

/// Query of `GET /admin/endpoints/{name}/stats`.
#[derive(Debug, Default, Deserialize)]
pub struct StatsQuery {
    /// Traffic window in seconds (60..=86400, default 3600).
    #[serde(default)]
    window: Option<i64>,
}

/// `GET /admin/endpoints/{name}/stats`
pub async fn stats_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    Query(q): Query<StatsQuery>,
) -> ApiResult<Response> {
    let s = state
        .endpoint_stats(&name, q.window.unwrap_or(3600))
        .await?;
    Ok(Json(json!(s)).into_response())
}

/// `GET /admin/endpoints/{name}/provisioning` — the duplication copy's
/// progress (phases with totals and done counts, weighted percent, ETA,
/// error, cancel / retry links).
pub async fn provisioning_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
) -> ApiResult<Response> {
    let v = state.endpoint_provisioning(&name).await?;
    Ok((
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(v),
    )
        .into_response())
}

/// Query of `GET /admin/endpoints/{name}/audit`.
#[derive(Debug, Default, Deserialize)]
pub struct AuditQuery {
    #[serde(default, rename = "_count")]
    count: Option<u32>,
    #[serde(default)]
    cursor: Option<String>,
}

/// `GET /admin/endpoints/{name}/audit` — a searchset Bundle, newest first.
pub async fn audit_handler(
    State(state): State<AdminEndpointsState>,
    Path(name): Path<String>,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Response> {
    let count = q.count.unwrap_or(50).clamp(1, 200);
    let page = state.endpoint_audit(&name, count, q.cursor).await?;
    let mut links = vec![json!({
        "relation": "self",
        "url": format!("admin/endpoints/{name}/audit?_count={count}"),
    })];
    if let Some(next) = &page.next {
        let enc: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
        links.push(json!({
            "relation": "next",
            "url": format!("admin/endpoints/{name}/audit?_count={count}&cursor={enc}"),
        }));
    }
    let entries: Vec<Value> = page
        .events
        .into_iter()
        .map(|r| json!({"resource": r, "search": {"mode": "match"}}))
        .collect();
    Ok((
        [(header::CONTENT_TYPE, "application/fhir+json")],
        Json(json!({
            "resourceType": "Bundle",
            "type": "searchset",
            "link": links,
            "entry": entries,
        })),
    )
        .into_response())
}

/// `GET /admin/audit` — the administration trail (console accounts and
/// sign-ins, endpoint administration, sync jobs), newest first. Auditors and
/// system-admins only (the access rule); no FHIR endpoint serves it.
pub async fn admin_audit_handler(
    State(state): State<AdminEndpointsState>,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Response> {
    let count = q.count.unwrap_or(50).clamp(1, 200);
    let page = state.admin_audit(count, q.cursor).await?;
    let mut links = vec![json!({
        "relation": "self",
        "url": format!("admin/audit?_count={count}"),
    })];
    if let Some(next) = &page.next {
        let enc: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
        links.push(json!({
            "relation": "next",
            "url": format!("admin/audit?_count={count}&cursor={enc}"),
        }));
    }
    let entries: Vec<Value> = page
        .events
        .into_iter()
        .map(|r| json!({"resource": r, "search": {"mode": "match"}}))
        .collect();
    Ok((
        [(header::CONTENT_TYPE, "application/fhir+json")],
        Json(json!({
            "resourceType": "Bundle",
            "type": "searchset",
            "link": links,
            "entry": entries,
        })),
    )
        .into_response())
}

// ------------------------------------------------------------------ rewrap

/// `POST /admin/secrets/$rewrap`
pub async fn rewrap_handler(
    State(state): State<AdminEndpointsState>,
    Extension(actor): Extension<Actor>,
    console: Option<Extension<std::sync::Arc<helios_admin_auth::console::ConsoleAuth>>>,
) -> ApiResult<Response> {
    let console = console.map(|Extension(c)| super::authz::ConsoleRewrap(c));
    let extra: Vec<&dyn super::RewrapParticipant> = console
        .iter()
        .map(|c| c as &dyn super::RewrapParticipant)
        .collect();
    Ok(Json(json!(state.rewrap_secrets_with(&actor, &extra).await?)).into_response())
}
