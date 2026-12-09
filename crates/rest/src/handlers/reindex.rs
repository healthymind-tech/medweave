//! `$reindex` — rebuild the search index from the stored resources.
//!
//! Needed after a `SearchParameter` is added or changed: existing resources were
//! indexed under the old definition and will not match the new one until they
//! are re-extracted.
//!
//! | Route | Effect |
//! |---|---|
//! | `POST /$reindex` | Reindex every resource type in the tenant |
//! | `POST /{type}/$reindex` | Reindex one resource type |
//! | `GET /$reindex-status/{job_id}` | Poll progress |
//! | `GET /$reindex-status` | The tenant's current job (a running one, else the latest), so a console can resume showing it, plus what the index is missing (`pending`, see below); an empty `Parameters` when there is neither |
//! | `DELETE /$reindex-status/{job_id}` | Cancel a running job |
//! | `GET /$reindex-status?_history=true` | The tenant's job history, newest first (`_count`, default 50, at most 200): one `job` parameter per job |
//!
//! Kick-off returns `202 Accepted` immediately with a job id; the rebuild runs
//! in the background.
//!
//! Only one whole-tenant rebuild runs at a time: `POST /$reindex` while a job
//! of the same tenant is queued or running answers `409` with the explained
//! code `reindex_running` and the running job's id (`jobId` detail), which a
//! client follows instead. Type-scoped kick-offs are not limited, so id
//! ranges can still be started side by side.
//!
//! # Parameters
//!
//! An optional `Parameters` body:
//!
//! | Parameter | Type | Effect |
//! |---|---|---|
//! | `clearExisting` | `valueBoolean` | Rebuild the run's scope, then drop the index entries of resources the source no longer holds. The index is not emptied first, so a crashed, cancelled or failed run leaves the old index usable |
//! | `clearOnly` | `valueBoolean` | Empty the run's scope and do not rebuild it. Destructive by design: the scope stays empty until a later rebuild; a failure names the writers already cleared |
//! | `metadataOnly` | `valueBoolean` | Recompute only per-resource search metadata (MongoDB's `missing_params`) and leave the search index untouched |
//! | `skipExistingMetadata` | `valueBoolean` | With `metadataOnly`, leave alone resources whose metadata is already current |
//! | `batchSize` | `valueInteger` | Resources per page |
//! | `idStart` | `valueString` | First id to reindex (included); `POST /{type}/$reindex` only |
//! | `idEnd` | `valueString` | Id where the run stops (not included); `POST /{type}/$reindex` only |
//! | `updatedSince` | `valueInstant` | Rebuild only resources stored or updated at or after this instant (#945 L3) |
//! | `type` | `valueCode` (repeatable) | `POST /$reindex` only: rebuild just these resource types, in one job |
//! | `pending` | `valueBoolean` | `POST /$reindex` only: rebuild exactly the types the index is missing (`pending` below), in one job; `200` with `status = nothing-pending` when there are none |
//!
//! # Pending types
//!
//! Adding, changing or removing a stored `SearchParameter` (a package
//! install, upgrade or uninstall, or a REST write) leaves the resources
//! stored before it indexed under the old definitions. The server tracks,
//! per tenant and persistently, which resource types that leaves stale —
//! types with stored resources whose applicable stored parameters differ
//! from the ones their last successful rebuild ran under
//! (`helios_persistence::search::reindex_freshness`). A rebuild that covers a
//! type in full and ends cleanly marks it fresh; one that started before a
//! newer change does not clear that change.
//!
//! `GET /$reindex-status` reports them, when there are any, as a `pending`
//! parameter (absent otherwise, so the shape is unchanged for a fresh index):
//!
//! | Part | Value |
//! |---|---|
//! | `resources` | `valueInteger` — resources of the pending types (approximate) |
//! | `since` | `valueInstant` — when the oldest pending change was seen |
//! | `type` (repeated) | parts `resourceType` (`valueCode`), `resources` (`valueInteger`), `indexedAt` (`valueInstant`, when it was last rebuilt) |
//! | `reason` (repeated) | parts `package` (`valueString` `name#version`; absent for a parameter no package owns), `kind` (`valueCode` `added` / `changed` / `removed`), `count` (`valueInteger`), `code` (`valueCode`, repeated) |
//! | `change` (repeated) | parts `url` (`valueUri`), `code`, `kind`, `package`, `resourceType` (repeated), `since` |
//!
//! `updatedSince` is what the automatic rebuild after a `$bulk-submit`
//! manifest uses to cover what the manifest wrote instead of its whole types;
//! an operator can use it the same way after a load whose automatic rebuild
//! did not run. Without it a manual `$reindex` walks the whole scope, as
//! before. It cannot be combined with clearing, an id range or a bulk index
//! rebuild (`400`), and a backend without a time index (S3 as the source)
//! answers `501`.
//!
//! Ids compare as strings, byte by byte, on every backend (PostgreSQL compares
//! them `COLLATE "C"`, not in the database's collation), so ranges laid end to
//! end (each `idEnd` the next `idStart`) cover a type exactly once. An invalid
//! combination is `400` before a job starts; an id range on a backend without
//! range support (S3, Elasticsearch as the source) is `501`, and so is
//! `metadataOnly` on a deployment without per-resource search metadata (every
//! backend but MongoDB, including MongoDB with search offloaded, #2008).
//!
//! On SQLite, ranges started together mostly queue on its single writer, and
//! can see the busy → `503` path, rather than rebuild in parallel. They are
//! for splitting a large rebuild into slices that can be resumed or retried
//! one at a time.
//!
//! # Authorization
//!
//! Starting and cancelling are gated on the `system/reindex` operation scope,
//! following `system/bulk-submit` — not on ordinary `Update` scope. A reindex
//! rewrites the entire search index for a tenant, which is an administrative
//! operation, not a resource write. Reading (`GET $reindex-status`, a job,
//! the history) also accepts a system read scope (`system/*.r`,
//! `system/*.rs`): a console viewer, who sees every job of the endpoint,
//! sees its rebuilds too, but cannot start or cancel one.
//!
//! # Job records
//!
//! Every rebuild — whole tenant, pending types, named types, an id range, a
//! time window, the automatic one after a bulk submit — is a job record:
//! besides the progress counters, `GET /$reindex-status/{job_id}` reports
//!
//! | Parameter | Value |
//! |---|---|
//! | `jobStatus` | `queued` / `running` / `succeeded` / `completed-with-errors` / `failed` / `cancelled` (the package jobs' vocabulary; `status` keeps its codes) |
//! | `createdAt` | when the job was accepted |
//! | `startedBy` | the console user, token subject or client that started it (absent for the server's own rebuilds) |
//! | `mode` | `whole`, `pending`, `types`, `resources`, `range`, `since`, `clear`, `metadata` or `automatic` |
//! | `scopeType` (repeated) | the types the request named (absent: the whole tenant) |
//! | `type` (repeated) | per type: `resourceType`, `status` (`pending` / `running` / `completed` / `failed` / `cancelled`), `total`, `processed`, `entries`, `errorCount`, `retryableErrors`, `startedAt`, `completedAt` |
//! | `cleared` | what the job marked up to date in the freshness record: `tenant = true`, or the `resourceType`s |
//! | `cancelledBy` | who asked to cancel it |
//! | `interrupted`, `errorCode` | `true` and `reindex_interrupted` for a job whose server stopped while it ran (`status = failed`); `errorCode = reindex_failed` for a run that failed |
//!
//! and each listed resource `error` carries an explained `code`
//! (`storage_error` when a rerun may fix it, `reindex_resource_rejected`
//! when the index refused the resource).
//!
//! Records are kept in the database next to the freshness record (SQLite,
//! PostgreSQL; in memory elsewhere), the newest 200 per tenant, so the
//! history survives a restart. A job that was running when its process
//! stopped is reported as `failed` with `interrupted` once its record has not
//! been updated for 20 s, and recorded so; nothing it rebuilt was marked up
//! to date, so its types stay pending.
//!
//! # Cancellation
//!
//! `DELETE /$reindex-status/{job_id}` is cooperative: the job stops at its
//! next page boundary (`202`). The types it had worked through completely
//! and without a resource error stop being pending (`cleared`); the type it
//! was on and the ones it never reached stay pending. A `clearExisting` run
//! clears nothing unless it ends, since its orphan sweep runs last. Who
//! cancelled is recorded (`cancelledBy`) and audited.
//!
//! # Audit
//!
//! Start, cancel request and end of every job are `AuditEvent`s (DCM 110100
//! Application Activity, `audit-operation = reindex`) with the requester as
//! agent, the job's mode and scope as details and the result in words as the
//! outcome description — in the audit sink when one is configured, else
//! stored in the tenant itself, like package installs.
//!
//! # Job visibility
//!
//! A job belongs to the tenant that started it. `GET` and `DELETE` on
//! `/$reindex-status/{job_id}` from any other tenant answer `404`, the same as
//! for an unknown id, so the job's existence is not disclosed (#2281).
//!
//! # Job state is per-process
//!
//! Progress lives in an in-memory map on the node that accepted the kick-off, so
//! `GET /$reindex-status/{job_id}` returns 404 on any other node. In a
//! multi-node deployment, poll the node you kicked off against. (Persisting job
//! state across the cluster is tracked separately.)
//!
//! Terminal status is available for up to 24 hours, subject to a limit of the
//! most recent 1024 statuses whose tasks have exited. Expiration is swept once
//! per minute. Evicted statuses return 404; tasks still executing (including
//! cancellation in progress) are protected from eviction.
//!
//! # Composite deployments
//!
//! The reindex driver writes to *every* search index — the primary's own index
//! table and the Elasticsearch secondary. Rebuilding only the primary on a
//! deployment where Elasticsearch serves search would rebuild an index nothing
//! queries and leave search stale.

use axum::{
    extract::{Path, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use helios_auth::Principal;
use helios_auth::scope::SmartPermissions;
use helios_persistence::core::ResourceStorage;
use helios_persistence::search::{ReindexError, ReindexOperation, ReindexProgress, ReindexRequest};
use serde_json::json;

use crate::error::{RestError, RestResult};
use crate::explain::{ErrorCode, Explained};
use crate::extractors::TenantExtractor;
use crate::state::AppState;

/// The operation scope a caller must hold to reindex.
const REINDEX_SCOPE: &str = "reindex";

/// `$reindex` needs somewhere to write. The `s3` backend standalone has no
/// search index of any kind — its `SearchProvider` reports search unsupported —
/// so there is genuinely nothing to rebuild, and saying so is more honest than
/// accepting the job and reporting that it processed zero resources.
fn reindex_unavailable() -> RestError {
    RestError::NotImplemented {
        feature: "$reindex is not available: this storage backend has no search index to rebuild"
            .to_string(),
    }
}

/// Upper bound on `batchSize`. `HFS_REINDEX_BATCH_BYTES` caps a page's memory
/// footprint, but only after a storage backend has already sized its page
/// buffer to `batchSize` rows — SQLite's `fetch_resources_page_capped` does
/// `Vec::with_capacity(limit as usize)` before a single row is read, so a
/// `batchSize` anywhere near `u32::MAX` aborts the process with an allocation
/// failure however small `batch_bytes` is. `10_000` rows is 100x the request
/// default and far more than the byte cap alone would ever let through.
const MAX_REINDEX_PAGE_SIZE: u32 = 10_000;

/// `batchSize` as a page size: at least 1, saturating instead of wrapping
/// (`4294967296 as u32` is 0, which reindexed nothing, #1499), and clamped to
/// [`MAX_REINDEX_PAGE_SIZE`] so an oversized value cannot force a storage
/// backend into a multi-gigabyte page preallocation.
fn batch_size_param(size: u64) -> u32 {
    u32::try_from(size)
        .unwrap_or(u32::MAX)
        .clamp(1, MAX_REINDEX_PAGE_SIZE)
}

/// Enforces the `system/reindex` operation scope, or a system wildcard that
/// carries the update bit. Auth disabled → allowed.
fn check_reindex_scope(principal: Option<&Principal>) -> RestResult<()> {
    if let Some(p) = principal
        && !p
            .scopes
            .grants_operation(REINDEX_SCOPE, SmartPermissions::UPDATE)
    {
        return Err(RestError::Forbidden {
            message: "the `system/reindex` scope (or a `system/*` scope with `u`) is required"
                .to_string(),
        });
    }
    Ok(())
}

/// Reading jobs: `system/reindex`, or a system wildcard that reads. Auth
/// disabled → allowed.
fn check_reindex_read_scope(principal: Option<&Principal>) -> RestResult<()> {
    if let Some(p) = principal
        && !p
            .scopes
            .grants_operation(REINDEX_SCOPE, SmartPermissions::READ)
    {
        return Err(RestError::Forbidden {
            message: "the `system/reindex` scope (or a `system/*` scope with `r`) is required"
                .to_string(),
        });
    }
    Ok(())
}

/// Who a job record names as having started (or cancelled) it: a console
/// user's display name, else the token's client, else its subject.
fn who(principal: Option<&Principal>) -> Option<String> {
    let p = principal?;
    let claim = |name: &str| {
        p.custom_claims
            .get(name)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let subject = Some(p.subject.trim().to_string()).filter(|s| !s.is_empty());
    claim("name")
        .or_else(|| claim("client_id"))
        .or_else(|| claim("azp"))
        .or(subject)
}

/// Returns the configured driver, or 501 when the backend has no search index.
fn driver<S>(state: &AppState<S>) -> RestResult<&std::sync::Arc<ReindexOperation>>
where
    S: ResourceStorage,
{
    let op = state.reindex().ok_or_else(reindex_unavailable)?;
    if !op.has_writers() {
        return Err(reindex_unavailable());
    }
    Ok(op)
}

/// Shared kick-off for the system- and type-scoped routes.
///
/// The body is read after the scope and backend checks, so a caller without
/// the scope gets 403 and a backend without a search index gets 501 whatever
/// the body contains.
async fn kickoff<S>(
    state: &AppState<S>,
    tenant: &TenantExtractor,
    resource_types: Option<Vec<String>>,
    http_request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    let principal = http_request.extensions().get::<Principal>().cloned();
    let principal = principal.as_ref();
    check_reindex_scope(principal)?;
    let headers = http_request.headers().clone();
    let op = driver(state)?;
    let body = read_optional_json_body(http_request).await?;
    let system_level = resource_types.is_none();
    let selection = if system_level {
        parse_type_selection(body.as_ref())?
    } else {
        TypeSelection::Whole
    };
    let pending_mode = selection == TypeSelection::Pending;
    let (resource_types, follow_running) = match selection {
        TypeSelection::Whole => {
            let whole = resource_types.is_none();
            (resource_types, whole)
        }
        TypeSelection::Named(types) => (Some(types), false),
        TypeSelection::Pending => {
            // A second "rebuild what is pending" while one runs follows it,
            // like a second whole-tenant rebuild.
            if let Some(running) = running_job(op, tenant.tenant_id()) {
                return Ok(already_running(&running));
            }
            let pending = op
                .freshness()
                .pending(tenant.context())
                .await
                .map_err(|e| RestError::InternalError {
                    message: format!("reading the pending reindex types failed: {e}"),
                })?;
            if pending.is_empty() {
                return Ok((
                    StatusCode::OK,
                    axum::Json(json!({
                        "resourceType": "Parameters",
                        "parameter": [{"name": "status", "valueString": "nothing-pending"}]
                    })),
                )
                    .into_response());
            }
            (Some(pending.type_names()), false)
        }
    };
    let request = parse_reindex_request(resource_types, body.as_ref())?;
    if follow_running && let Some(running) = running_job(op, tenant.tenant_id()) {
        return Ok(already_running(&running));
    }

    // The requesting principal is threaded into the job so the terminal audit
    // event can attribute the rebuild. The job runs in the background, long
    // after this request is gone.
    let agent = match who(principal) {
        Some(who) => Some(who),
        None => crate::endpoint::auth::console_session_name(&headers).await,
    };

    let started = if pending_mode {
        op.start_with_mode(tenant.context().clone(), request, agent, "pending")
            .await
    } else {
        op.start(tenant.context().clone(), request, agent).await
    };
    let job_id = started.map_err(|e| match e {
        // A capability the backend lacks (an id range on a source
        // without range support) is 501, as everywhere else (#1739).
        ReindexError::Unsupported { .. } => RestError::NotImplemented {
            feature: e.to_string(),
        },
        e => RestError::BadRequest {
            message: format!("failed to start reindex: {e}"),
        },
    })?;

    Ok((
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "resourceType": "Parameters",
            "parameter": [
                {"name": "jobId", "valueString": job_id},
                {"name": "status", "valueString": "queued"}
            ]
        })),
    )
        .into_response())
}

/// The tenant's queued or running job, if any (the oldest first).
fn running_job(op: &ReindexOperation, tenant_id: &str) -> Option<ReindexProgress> {
    let mut running: Vec<ReindexProgress> = op
        .list_jobs()
        .into_iter()
        .filter(|p| p.tenant_id.as_deref() == Some(tenant_id) && p.status.is_running())
        .collect();
    running.sort_by(|a, b| a.started_at.cmp(&b.started_at));
    running.into_iter().next()
}

/// `409`: a whole-tenant rebuild while `running` is still going, explained
/// (`reindex_running`, with its `jobId`).
fn already_running(running: &ReindexProgress) -> Response {
    let message = format!(
        "a search index rebuild of this tenant is already running (job {}, {} of {} \
         resources); follow it at $reindex-status/{} instead of starting another",
        running.job_id, running.processed_resources, running.total_resources, running.job_id
    );
    let mut body = json!({
        "resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": "conflict", "diagnostics": message}],
    });
    Explained::new(ErrorCode::ReindexRunning)
        .with("jobId", running.job_id.as_str())
        .annotate_outcome(&mut body);
    (
        StatusCode::CONFLICT,
        [(axum::http::header::CONTENT_TYPE, "application/fhir+json")],
        axum::Json(body),
    )
        .into_response()
}

/// `GET /$reindex-status` — the tenant's current job: a queued or running
/// one, else the most recently started; an empty `Parameters` when the
/// tenant has none (retained statuses expire, see the module docs).
pub async fn reindex_current_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    let principal = request.extensions().get::<Principal>().cloned();
    check_reindex_read_scope(principal.as_ref())?;
    let op = driver(&state)?;
    let query = HistoryQuery::parse(request.uri().query())?;
    if query.history {
        let jobs = op
            .list_jobs_for_tenant(tenant.tenant_id(), query.count)
            .await;
        return Ok((StatusCode::OK, axum::Json(history_parameters(&jobs))).into_response());
    }
    let current = match running_job(op, tenant.tenant_id()).or_else(|| {
        op.list_jobs()
            .into_iter()
            .filter(|p| p.tenant_id.as_deref() == Some(tenant.tenant_id()))
            .max_by(|a, b| a.started_at.cmp(&b.started_at))
    }) {
        Some(job) => Some(job),
        // After a restart, the latest recorded job.
        None => op
            .list_jobs_for_tenant(tenant.tenant_id(), 1)
            .await
            .into_iter()
            .next(),
    };
    let mut body = match current {
        Some(progress) => progress.to_parameters(),
        None => json!({"resourceType": "Parameters", "parameter": []}),
    };
    match op.freshness().pending(tenant.context()).await {
        Ok(pending) if !pending.is_empty() => {
            if let Some(list) = body.get_mut("parameter").and_then(|p| p.as_array_mut()) {
                list.push(pending_parameter(&pending));
            }
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "reading the pending reindex types failed"),
    }
    Ok((StatusCode::OK, axum::Json(body)).into_response())
}

/// Jobs listed by `_history=true` when `_count` is absent.
const DEFAULT_HISTORY_COUNT: usize = 50;
/// The most `_count` may ask for (the records kept per tenant).
const MAX_HISTORY_COUNT: usize =
    helios_persistence::core::reindex_jobs::MAX_REINDEX_JOBS_PER_TENANT;

/// `GET $reindex-status` query: `_history=true` lists the jobs, `_count`
/// caps how many.
#[derive(Debug, PartialEq)]
struct HistoryQuery {
    history: bool,
    count: usize,
}

impl HistoryQuery {
    fn parse(query: Option<&str>) -> RestResult<Self> {
        let mut out = Self {
            history: false,
            count: DEFAULT_HISTORY_COUNT,
        };
        for (key, value) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            match key.as_ref() {
                "_history" => {
                    out.history = match value.as_ref() {
                        "true" => true,
                        "false" | "" => false,
                        other => {
                            return Err(RestError::BadRequest {
                                message: format!("_history must be true or false, not `{other}`"),
                            });
                        }
                    }
                }
                "_count" => {
                    let n: usize = value.parse().map_err(|_| RestError::BadRequest {
                        message: format!("_count must be a number, not `{value}`"),
                    })?;
                    out.count = n.clamp(1, MAX_HISTORY_COUNT);
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

/// The `_history=true` answer: one `job` parameter per job (newest first)
/// whose parts are the job's status parameters, without the per-resource
/// errors, warnings and per-type table (read the job for those).
fn history_parameters(jobs: &[helios_persistence::search::ReindexProgress]) -> serde_json::Value {
    let list: Vec<serde_json::Value> = jobs
        .iter()
        .map(|job| {
            let mut body = job.to_parameters();
            let parts: Vec<serde_json::Value> = body
                .get_mut("parameter")
                .and_then(|p| p.as_array_mut())
                .map(std::mem::take)
                .unwrap_or_default()
                .into_iter()
                .filter(|p| {
                    !matches!(
                        p.get("name").and_then(|n| n.as_str()),
                        Some("error" | "parameterWarning" | "type")
                    )
                })
                .collect();
            json!({"name": "job", "part": parts})
        })
        .collect();
    json!({"resourceType": "Parameters", "parameter": list})
}

/// Which types a system-level kick-off rebuilds.
#[derive(Debug, PartialEq)]
enum TypeSelection {
    /// Every type (the default).
    Whole,
    /// The types named by `type` parameters.
    Named(Vec<String>),
    /// The pending types (`pending = true`).
    Pending,
}

/// Reads `type` / `pending` from a system-level kick-off body.
fn parse_type_selection(body: Option<&serde_json::Value>) -> RestResult<TypeSelection> {
    let bad_request = |message: String| RestError::BadRequest { message };
    let mut named = Vec::new();
    let mut pending = false;
    for param in body
        .and_then(|params| params.get("parameter"))
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        match param.get("name").and_then(|n| n.as_str()) {
            Some("type") => {
                let value = param
                    .get("valueCode")
                    .or_else(|| param.get("valueString"))
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| bad_request("type requires valueCode".to_string()))?;
                for t in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    if !t.chars().all(|c| c.is_ascii_alphanumeric()) {
                        return Err(bad_request(format!("type `{t}` is not a resource type")));
                    }
                    if !named.iter().any(|n| n == t) {
                        named.push(t.to_string());
                    }
                }
            }
            Some("pending") => {
                pending = param
                    .get("valueBoolean")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| bad_request("pending requires valueBoolean".to_string()))?;
            }
            _ => {}
        }
    }
    match (pending, named.is_empty()) {
        (true, false) => Err(bad_request(
            "pending cannot be combined with type".to_string(),
        )),
        (true, true) => Ok(TypeSelection::Pending),
        (false, false) => Ok(TypeSelection::Named(named)),
        (false, true) => Ok(TypeSelection::Whole),
    }
}

/// The `pending` parameter of `GET /$reindex-status` (see the module docs).
fn pending_parameter(pending: &helios_persistence::search::PendingIndex) -> serde_json::Value {
    let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    let mut parts = vec![json!({"name": "resources", "valueInteger": int(pending.resources)})];
    if let Some(since) = pending.since {
        parts.push(json!({"name": "since", "valueInstant": since.to_rfc3339()}));
    }
    for t in &pending.types {
        let mut type_parts = vec![
            json!({"name": "resourceType", "valueCode": t.resource_type}),
            json!({"name": "resources", "valueInteger": int(t.resources)}),
        ];
        if let Some(at) = t.indexed_at {
            type_parts.push(json!({"name": "indexedAt", "valueInstant": at.to_rfc3339()}));
        }
        parts.push(json!({"name": "type", "part": type_parts}));
    }
    // Reasons: the changes grouped by package and kind (they arrive sorted
    // that way).
    let mut groups: Vec<(Option<&str>, &'static str, Vec<&str>)> = Vec::new();
    for c in &pending.changes {
        let key = (c.package.as_deref(), c.kind.as_str());
        match groups.last_mut() {
            Some(g) if (g.0, g.1) == key => g.2.push(&c.code),
            _ => groups.push((key.0, key.1, vec![&c.code])),
        }
    }
    for (package, kind, codes) in groups {
        let mut reason = Vec::new();
        if let Some(package) = package {
            reason.push(json!({"name": "package", "valueString": package}));
        }
        reason.push(json!({"name": "kind", "valueCode": kind}));
        reason.push(json!({"name": "count", "valueInteger": codes.len()}));
        for code in codes {
            reason.push(json!({"name": "code", "valueCode": code}));
        }
        parts.push(json!({"name": "reason", "part": reason}));
    }
    for c in &pending.changes {
        let mut change = vec![
            json!({"name": "url", "valueUri": c.url}),
            json!({"name": "code", "valueCode": c.code}),
            json!({"name": "kind", "valueCode": c.kind.as_str()}),
        ];
        if let Some(package) = &c.package {
            change.push(json!({"name": "package", "valueString": package}));
        }
        for t in &c.types {
            change.push(json!({"name": "resourceType", "valueCode": t}));
        }
        change.push(json!({"name": "since", "valueInstant": c.since.to_rfc3339()}));
        parts.push(json!({"name": "change", "part": change}));
    }
    json!({"name": "pending", "part": parts})
}

/// Builds the request from the optional `Parameters` body (see the module
/// docs) and rejects an invalid combination with 400.
fn parse_reindex_request(
    resource_types: Option<Vec<String>>,
    body: Option<&serde_json::Value>,
) -> RestResult<ReindexRequest> {
    let mut request = ReindexRequest::default();
    request.resource_types = resource_types;

    let bad_request = |message: String| RestError::BadRequest { message };
    for param in body
        .and_then(|params| params.get("parameter"))
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        match param.get("name").and_then(|n| n.as_str()) {
            Some("clearExisting") => {
                request.clear_existing = param
                    .get("valueBoolean")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
            }
            Some("clearOnly") => {
                request.clear_only = param
                    .get("valueBoolean")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| bad_request("clearOnly requires valueBoolean".to_string()))?;
            }
            Some(name @ ("metadataOnly" | "skipExistingMetadata")) => {
                let on = param
                    .get("valueBoolean")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| bad_request(format!("{name} requires valueBoolean")))?;
                if name == "metadataOnly" {
                    request.metadata_only = on;
                } else {
                    request.skip_existing_metadata = on;
                }
            }
            Some(name @ ("idStart" | "idEnd")) => {
                let id = param
                    .get("valueString")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| bad_request(format!("{name} requires valueString")))?
                    .to_string();
                if name == "idStart" {
                    request.id_start = Some(id);
                } else {
                    request.id_end = Some(id);
                }
            }
            Some("batchSize") => {
                if let Some(size) = param
                    .get("valueInteger")
                    .and_then(serde_json::Value::as_u64)
                {
                    request.batch_size = batch_size_param(size);
                }
            }
            Some("updatedSince") => {
                let since = param
                    .get("valueInstant")
                    .or_else(|| param.get("valueDateTime"))
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        bad_request(
                            "updatedSince requires valueInstant or valueDateTime".to_string(),
                        )
                    })?;
                let since = chrono::DateTime::parse_from_rfc3339(since)
                    .map_err(|e| {
                        bad_request(format!("updatedSince is not an RFC 3339 instant: {e}"))
                    })?
                    .with_timezone(&chrono::Utc);
                request.updated_since = Some(since);
            }
            _ => {}
        }
    }

    request.validate().map_err(|e| bad_request(e.to_string()))?;
    Ok(request)
}

/// `POST /$reindex` — reindex every resource type in the tenant.
pub async fn reindex_system_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    kickoff(&state, &tenant, None, request).await
}

/// `POST /{resource_type}/$reindex` — reindex a single resource type.
pub async fn reindex_type_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    Path(resource_type): Path<String>,
    request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    kickoff(&state, &tenant, Some(vec![resource_type]), request).await
}

/// `GET /$reindex-status/{job_id}` — poll a job's progress.
pub async fn reindex_status_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    Path(job_id): Path<String>,
    request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    let principal = request.extensions().get::<Principal>().cloned();
    check_reindex_read_scope(principal.as_ref())?;
    let op = driver(&state)?;

    // A job of another tenant is indistinguishable from an unknown id (#2281).
    let progress = op
        .get_progress_for_tenant(tenant.tenant_id(), &job_id)
        .await
        .ok_or_else(|| RestError::NotFound {
            resource_type: "ReindexJob".to_string(),
            id: job_id.clone(),
        })?;

    Ok((StatusCode::OK, axum::Json(progress.to_parameters())).into_response())
}

/// `DELETE /$reindex-status/{job_id}` — cancel a running job.
pub async fn reindex_cancel_handler<S>(
    State(state): State<AppState<S>>,
    tenant: TenantExtractor,
    Path(job_id): Path<String>,
    request: Request,
) -> RestResult<Response>
where
    S: ResourceStorage + Send + Sync + 'static,
{
    let principal = request.extensions().get::<Principal>().cloned();
    check_reindex_scope(principal.as_ref())?;
    let op = driver(&state)?;

    let canceller = match who(principal.as_ref()) {
        Some(who) => Some(who),
        None => crate::endpoint::auth::console_session_name(request.headers()).await,
    };
    if op
        .cancel_for_tenant_by(tenant.tenant_id(), &job_id, canceller)
        .await
        .is_err()
    {
        // A recorded job no process here runs (one of an earlier process,
        // already ended or interrupted) has nothing left to cancel.
        if op
            .get_progress_for_tenant(tenant.tenant_id(), &job_id)
            .await
            .is_none()
        {
            return Err(RestError::NotFound {
                resource_type: "ReindexJob".to_string(),
                id: job_id.clone(),
            });
        }
    }

    Ok(StatusCode::ACCEPTED.into_response())
}

/// Reads a JSON body if one was sent. A reindex kick-off with no body is valid
/// (reindex everything with the defaults). A body that cannot be read or is not
/// JSON is a client error: running with the defaults instead would start a
/// different job from the one requested.
async fn read_optional_json_body(request: Request) -> RestResult<Option<serde_json::Value>> {
    let bytes = axum::body::to_bytes(request.into_body(), 1024 * 64)
        .await
        .map_err(|e| RestError::BadRequest {
            message: format!("failed to read reindex request body: {e}"),
        })?;
    if bytes.is_empty() {
        return Ok(None);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| RestError::BadRequest {
            message: format!("invalid JSON in reindex request body: {e}"),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use helios_auth::scope::ScopeSet;

    fn principal(scopes: &str) -> Principal {
        Principal {
            subject: "client-1".to_string(),
            issuer: "https://idp.example.com".to_string(),
            tenant_id: Some("t1".to_string()),
            scopes: ScopeSet::parse(scopes),
            jti: None,
            expires_at: Utc::now() + chrono::Duration::hours(1),
            custom_claims: serde_json::Map::new(),
            ..Default::default()
        }
    }

    /// Ordinary update scope must not authorize a full index rebuild.
    #[test]
    fn test_update_scope_does_not_grant_reindex() {
        let p = principal("system/Patient.u user/Patient.cruds");
        assert!(check_reindex_scope(Some(&p)).is_err());
    }

    #[test]
    fn test_explicit_reindex_scope_grants_reindex() {
        let p = principal("system/reindex");
        assert!(check_reindex_scope(Some(&p)).is_ok());
    }

    #[test]
    fn test_system_wildcard_grants_reindex() {
        let p = principal("system/*.crud");
        assert!(check_reindex_scope(Some(&p)).is_ok());
    }

    /// A read-only system wildcard must not rebuild the tenant's search index.
    #[test]
    fn test_read_only_system_wildcard_does_not_grant_reindex() {
        for scopes in ["system/*.r", "system/*.rs", "system/*.crds", "user/*.cruds"] {
            let p = principal(scopes);
            assert!(check_reindex_scope(Some(&p)).is_err(), "{scopes}");
        }
    }

    /// A console viewer (system read wildcard) reads jobs but cannot start
    /// or cancel one.
    #[test]
    fn read_scope_lets_viewers_read_but_not_start() {
        for scopes in [
            "system/*.rs",
            "system/*.r",
            "system/reindex",
            "system/*.cruds",
        ] {
            assert!(
                check_reindex_read_scope(Some(&principal(scopes))).is_ok(),
                "{scopes}"
            );
        }
        for scopes in ["user/*.rs", "system/Patient.rs", "patient/*.rs"] {
            assert!(
                check_reindex_read_scope(Some(&principal(scopes))).is_err(),
                "{scopes}"
            );
        }
        assert!(check_reindex_scope(Some(&principal("system/*.rs"))).is_err());
        assert!(check_reindex_read_scope(None).is_ok());
    }

    #[test]
    fn who_prefers_the_console_name_then_the_client_then_the_subject() {
        let mut p = principal("system/reindex");
        assert_eq!(who(Some(&p)).as_deref(), Some("client-1"));
        p.custom_claims
            .insert("client_id".into(), serde_json::Value::String("etl".into()));
        assert_eq!(who(Some(&p)).as_deref(), Some("etl"));
        p.custom_claims
            .insert("name".into(), serde_json::Value::String("Ada Admin".into()));
        assert_eq!(who(Some(&p)).as_deref(), Some("Ada Admin"));
        assert_eq!(who(None), None);
    }

    #[test]
    fn history_query_parses_and_clamps() {
        assert_eq!(
            HistoryQuery::parse(None).unwrap(),
            HistoryQuery {
                history: false,
                count: DEFAULT_HISTORY_COUNT
            }
        );
        assert_eq!(
            HistoryQuery::parse(Some("_history=true&_count=5")).unwrap(),
            HistoryQuery {
                history: true,
                count: 5
            }
        );
        assert_eq!(
            HistoryQuery::parse(Some("_history=true&_count=0"))
                .unwrap()
                .count,
            1
        );
        assert_eq!(
            HistoryQuery::parse(Some("_count=100000")).unwrap().count,
            MAX_HISTORY_COUNT
        );
        assert!(HistoryQuery::parse(Some("_history=yes")).is_err());
        assert!(HistoryQuery::parse(Some("_count=x")).is_err());
    }

    #[test]
    fn history_lists_jobs_without_the_heavy_parts() {
        use helios_persistence::search::{ReindexProgress, ReindexProgressError, ReindexStatus};
        let mut job = ReindexProgress::new("j1");
        job.status = ReindexStatus::Completed;
        job.mode = Some("pending".into());
        job.scope_types = vec!["Patient".into()];
        job.started_by = Some("Ada".into());
        job.errors.push(ReindexProgressError {
            resource_type: "Patient".into(),
            resource_id: "p1".into(),
            error: "x".into(),
            retryable: false,
        });
        let body = history_parameters(&[job]);
        let jobs = body["parameter"].as_array().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0]["name"], "job");
        let names: Vec<&str> = jobs[0]["part"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        for want in [
            "jobId",
            "status",
            "jobStatus",
            "mode",
            "scopeType",
            "startedBy",
            "errorCount",
        ] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        assert!(!names.contains(&"error"));
        let status = jobs[0]["part"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "jobStatus")
            .unwrap();
        assert_eq!(status["valueCode"], "completed-with-errors");
    }

    #[test]
    fn test_no_principal_allows_reindex() {
        assert!(check_reindex_scope(None).is_ok());
    }

    #[tokio::test]
    async fn empty_reindex_body_uses_defaults() {
        let request = Request::builder().body(axum::body::Body::empty()).unwrap();

        assert!(read_optional_json_body(request).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn valid_reindex_body_is_returned() {
        let parameters = json!({
            "resourceType": "Parameters",
            "parameter": [{ "name": "batchSize", "valueInteger": 500 }]
        });
        let request = Request::builder()
            .body(axum::body::Body::from(parameters.to_string()))
            .unwrap();

        assert_eq!(
            read_optional_json_body(request).await.unwrap(),
            Some(parameters)
        );
    }

    #[tokio::test]
    async fn malformed_reindex_body_is_rejected() {
        let request = Request::builder()
            .body(axum::body::Body::from("{not-json"))
            .unwrap();

        let error = read_optional_json_body(request).await.unwrap_err();

        assert!(matches!(&error, RestError::BadRequest { message }
            if message.starts_with("invalid JSON in reindex request body:")));
        assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn oversized_reindex_body_is_rejected() {
        let request = Request::builder()
            .body(axum::body::Body::from(" ".repeat(1024 * 64 + 1)))
            .unwrap();

        let error = read_optional_json_body(request).await.unwrap_err();

        assert!(matches!(&error, RestError::BadRequest { message }
            if message.starts_with("failed to read reindex request body:")));
        assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
    }

    fn parameters(parameter: serde_json::Value) -> serde_json::Value {
        json!({ "resourceType": "Parameters", "parameter": parameter })
    }

    fn patient() -> Option<Vec<String>> {
        Some(vec!["Patient".to_string()])
    }

    #[test]
    fn id_range_and_clear_only_parameters_are_parsed() {
        let body = parameters(json!([
            { "name": "idStart", "valueString": "4" },
            { "name": "idEnd", "valueString": "8" },
            { "name": "batchSize", "valueInteger": 50 }
        ]));
        let request = parse_reindex_request(patient(), Some(&body)).unwrap();
        assert_eq!(request.id_start.as_deref(), Some("4"));
        assert_eq!(request.id_end.as_deref(), Some("8"));
        assert_eq!(request.batch_size, 50);
        assert!(!request.clear_only);

        let open_start = parameters(json!([{ "name": "idEnd", "valueString": "4" }]));
        let request = parse_reindex_request(patient(), Some(&open_start)).unwrap();
        assert_eq!(request.id_start, None);
        assert_eq!(request.id_end.as_deref(), Some("4"));

        for resource_types in [patient(), None] {
            let body = parameters(json!([{ "name": "clearOnly", "valueBoolean": true }]));
            let request = parse_reindex_request(resource_types.clone(), Some(&body)).unwrap();
            assert!(request.clear_only);
            assert_eq!(request.resource_types, resource_types);
        }

        let body = parameters(json!([{ "name": "clearOnly", "valueBoolean": false }]));
        let request = parse_reindex_request(patient(), Some(&body)).unwrap();
        assert!(!request.clear_only);

        let request = parse_reindex_request(patient(), None).unwrap();
        assert_eq!((request.id_start, request.id_end), (None, None));
        assert!(!request.clear_only);
    }

    #[test]
    fn metadata_only_parameters_are_parsed() {
        let body = parameters(json!([
            { "name": "metadataOnly", "valueBoolean": true },
            { "name": "skipExistingMetadata", "valueBoolean": true },
            { "name": "idStart", "valueString": "4" }
        ]));
        let request = parse_reindex_request(patient(), Some(&body)).unwrap();
        assert!(request.metadata_only);
        assert!(request.skip_existing_metadata);
        assert_eq!(request.id_start.as_deref(), Some("4"));

        let request = parse_reindex_request(None, None).unwrap();
        assert!(!request.metadata_only);
        assert!(!request.skip_existing_metadata);
    }

    #[test]
    fn invalid_metadata_only_parameters_are_rejected() {
        let cases = [
            (
                json!([{ "name": "skipExistingMetadata", "valueBoolean": true }]),
                "skipExistingMetadata requires metadataOnly",
            ),
            (
                json!([{ "name": "metadataOnly", "valueString": "true" }]),
                "metadataOnly requires valueBoolean",
            ),
            (
                json!([
                    { "name": "metadataOnly", "valueBoolean": true },
                    { "name": "clearExisting", "valueBoolean": true }
                ]),
                "metadataOnly cannot be combined with clearExisting",
            ),
            (
                json!([
                    { "name": "metadataOnly", "valueBoolean": true },
                    { "name": "clearOnly", "valueBoolean": true }
                ]),
                "metadataOnly cannot be combined with clearOnly",
            ),
        ];
        for (parameter, expected) in cases {
            let body = parameters(parameter);
            let error = parse_reindex_request(patient(), Some(&body)).unwrap_err();
            assert!(
                matches!(&error, RestError::BadRequest { message } if message.contains(expected)),
                "{body}: {error:?}"
            );
        }
    }

    #[test]
    fn invalid_id_range_and_clear_only_parameters_are_rejected() {
        let cases = [
            (
                None,
                json!([{ "name": "idStart", "valueString": "4" }]),
                "exactly one resource type",
            ),
            (
                patient(),
                json!([{ "name": "idStart", "valueInteger": 4 }]),
                "idStart requires valueString",
            ),
            (
                patient(),
                json!([{ "name": "idEnd", "valueBoolean": true }]),
                "idEnd requires valueString",
            ),
            (
                patient(),
                json!([{ "name": "idStart", "valueString": "" }]),
                "cannot be empty",
            ),
            (
                patient(),
                json!([{ "name": "idEnd", "valueString": "" }]),
                "cannot be empty",
            ),
            (
                patient(),
                json!([
                    { "name": "idStart", "valueString": "8" },
                    { "name": "idEnd", "valueString": "4" }
                ]),
                "idStart must be less than idEnd",
            ),
            (
                patient(),
                json!([
                    { "name": "idStart", "valueString": "4" },
                    { "name": "idEnd", "valueString": "4" }
                ]),
                "idStart must be less than idEnd",
            ),
            (
                patient(),
                json!([
                    { "name": "idStart", "valueString": "4" },
                    { "name": "clearExisting", "valueBoolean": true }
                ]),
                "cannot be combined with clearExisting",
            ),
            (
                patient(),
                json!([
                    { "name": "idEnd", "valueString": "8" },
                    { "name": "clearOnly", "valueBoolean": true }
                ]),
                "cannot be combined with clearOnly",
            ),
            (
                patient(),
                json!([{ "name": "clearOnly", "valueString": "true" }]),
                "clearOnly requires valueBoolean",
            ),
        ];
        for (resource_types, parameter, expected) in cases {
            let body = parameters(parameter);
            let error = parse_reindex_request(resource_types, Some(&body)).unwrap_err();
            assert!(
                matches!(&error, RestError::BadRequest { message } if message.contains(expected)),
                "{body}: {error:?}"
            );
            assert_eq!(error.into_response().status(), StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn batch_size_param_clamps_and_saturates() {
        assert_eq!(batch_size_param(0), 1);
        assert_eq!(batch_size_param(1), 1);
        assert_eq!(batch_size_param(1000), 1000);
        assert_eq!(
            batch_size_param(MAX_REINDEX_PAGE_SIZE as u64),
            MAX_REINDEX_PAGE_SIZE
        );
        assert_eq!(
            batch_size_param(MAX_REINDEX_PAGE_SIZE as u64 + 1),
            MAX_REINDEX_PAGE_SIZE
        );
        assert_eq!(batch_size_param(4_294_967_296), MAX_REINDEX_PAGE_SIZE);
        assert_eq!(batch_size_param(u64::MAX), MAX_REINDEX_PAGE_SIZE);
    }

    #[test]
    fn updated_since_param_parses_an_instant_and_rejects_garbage() {
        let body = serde_json::json!({
            "resourceType": "Parameters",
            "parameter": [{"name": "updatedSince", "valueInstant": "2026-10-10T12:00:00+02:00"}]
        });
        let request =
            parse_reindex_request(Some(vec!["Patient".to_string()]), Some(&body)).unwrap();
        assert_eq!(
            request.updated_since.map(|since| since.to_rfc3339()),
            Some("2026-10-10T10:00:00+00:00".to_string())
        );
        assert!(request.validate().is_ok());

        for bad in [
            serde_json::json!({"name": "updatedSince", "valueInstant": "yesterday"}),
            serde_json::json!({"name": "updatedSince", "valueInteger": 3}),
        ] {
            let body = serde_json::json!({"resourceType": "Parameters", "parameter": [bad]});
            assert!(parse_reindex_request(None, Some(&body)).is_err());
        }
        let request = parse_reindex_request(None, None).unwrap();
        assert!(request.updated_since.is_none());
    }
}
