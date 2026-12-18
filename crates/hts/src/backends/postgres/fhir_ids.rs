//! PostgreSQL side of [`crate::resource_ids`]: per-write maintenance of the
//! `fhir_id` column, the startup repair and id resolution. Mirrors
//! `backends::sqlite::fhir_ids`; the declared id is `resource_json->>'id'`
//! (expression-indexed by `idx_*_json_id`).

use std::collections::{BTreeSet, HashSet};

use tokio_postgres::GenericClient;

use super::error_chain;
use crate::error::HtsError;
use crate::resource_ids::{self, GroupRow};

/// Resource tables that carry a reported `fhir_id`.
pub(crate) const TABLES: [&str; 3] = ["code_systems", "value_sets", "concept_maps"];

fn db(e: tokio_postgres::Error) -> HtsError {
    HtsError::StorageError(error_chain(&e))
}

fn group_order_by(table: &str) -> std::borrow::Cow<'static, str> {
    match table {
        // Upstream's ConceptMap id claiming (`bundle_parser::claims_id`):
        // when maps under different URLs declare the same id, the strongest
        // source reports it — an unattributed import cannot take an owned
        // map's public id, and an owning package takes the id it declares
        // from a weaker map that got there first (which keeps its content
        // under its versioned id). An unranked row counts as
        // `AUTHORITY_UNKNOWN`. Equal ranks keep the precedence order.
        "concept_maps" => std::borrow::Cow::Owned(format!(
            "COALESCE({table}.authority_rank, {}) ASC, {}",
            crate::import::bundle_parser::AUTHORITY_UNKNOWN,
            precedence(table, table)
        )),
        _ => precedence(table, table),
    }
}

/// The precedence order of `table` rows, with the table aliased `alias`.
fn precedence(table: &str, alias: &str) -> std::borrow::Cow<'static, str> {
    match table {
        "code_systems" => crate::backends::cs_precedence_order_by(alias),
        "concept_maps" => crate::backends::cm_precedence_order_by(alias),
        _ => crate::backends::vs_precedence_order_by(alias),
    }
}

/// The canonical an instance-level operation runs on for the row stored
/// under `storage_id`: `url`, or `url|version` when the row is not the
/// default version. See the SQLite twin.
pub(crate) async fn instance_canonical<C: GenericClient + Sync>(
    client: &C,
    table: &str,
    storage_id: &str,
) -> Result<Option<String>, HtsError> {
    let sql = format!(
        "SELECT t.url, t.version, \
                (SELECT c2.id FROM {table} c2 WHERE c2.url = t.url ORDER BY {} LIMIT 1) \
         FROM {table} t WHERE t.id = $1",
        precedence(table, "c2")
    );
    let Some(row) = client.query_opt(&sql, &[&storage_id]).await.map_err(db)? else {
        return Ok(None);
    };
    let url: String = row.get(0);
    let version: Option<String> = row.get(1);
    let default_id: Option<String> = row.get(2);
    Ok(Some(match version {
        Some(v) if default_id.as_deref() != Some(storage_id) => format!("{url}|{v}"),
        _ => url,
    }))
}

/// Recompute the reported ids of every row whose declared id is in
/// `declared` (and of the groups currently reporting one of those ids).
pub(crate) async fn reassign<C: GenericClient + Sync>(
    client: &C,
    table: &str,
    declared: &[String],
) -> Result<(), HtsError> {
    match reassign_rows(client, table, declared, RowLocks::Wait).await? {
        Reassigned::Done | Reassigned::Busy => Ok(()),
    }
}

/// How [`reassign_rows`] treats the rows it is about to rewrite.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowLocks {
    /// Take them as the `UPDATE` reaches them, waiting for their writers
    /// (a write transaction recomputing the ids of what it wrote).
    Wait,
    /// Lock every row of the groups up front with `FOR UPDATE NOWAIT` and give
    /// up when one is held ([`repair`]).
    NoWait,
}

enum Reassigned {
    Done,
    /// A row of the groups is held by another transaction ([`RowLocks::NoWait`]).
    Busy,
}

async fn reassign_rows<C: GenericClient + Sync>(
    client: &C,
    table: &str,
    declared: &[String],
    locks: RowLocks,
) -> Result<Reassigned, HtsError> {
    if declared.is_empty() {
        return Ok(Reassigned::Done);
    }
    let mut ids: BTreeSet<String> = declared.iter().cloned().collect();
    let more = client
        .query(
            &format!(
                "SELECT DISTINCT resource_json->>'id' FROM {table} \
                 WHERE fhir_id = ANY($1) AND resource_json->>'id' IS NOT NULL"
            ),
            &[&declared],
        )
        .await
        .map_err(db)?;
    ids.extend(more.into_iter().map(|r| r.get::<_, String>(0)));
    let ids: Vec<String> = ids.into_iter().collect();
    let lock_clause = match locks {
        RowLocks::Wait => String::new(),
        RowLocks::NoWait => format!(" FOR UPDATE OF {table} NOWAIT"),
    };
    let rows = match client
        .query(
            &format!(
                "SELECT id, resource_json->>'id', version, fhir_id FROM {table} \
                 WHERE resource_json->>'id' = ANY($1) \
                 ORDER BY resource_json->>'id', {}{lock_clause}",
                group_order_by(table)
            ),
            &[&ids],
        )
        .await
    {
        Ok(rows) => rows,
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::LOCK_NOT_AVAILABLE) => {
            return Ok(Reassigned::Busy);
        }
        Err(e) => return Err(db(e)),
    };
    let rows: Vec<GroupRow> = rows
        .into_iter()
        .map(|r| GroupRow {
            storage_id: r.get(0),
            declared: r.get(1),
            version: r.get(2),
            current: r.get(3),
        })
        .collect();
    if rows.is_empty() {
        return Ok(Reassigned::Done);
    }
    let in_batch: HashSet<&str> = rows.iter().map(|r| r.storage_id.as_str()).collect();
    let mut reserved: HashSet<String> = HashSet::new();
    let mut changes = resource_ids::assign(&rows, &reserved);
    // A versioned id may already be reported (or declared) by a row outside
    // these groups; reserve it and recompute.
    for _ in 0..8 {
        let wanted: Vec<&str> = changes.iter().map(|(_, id)| id.as_str()).collect();
        if wanted.is_empty() {
            break;
        }
        let taken: Vec<String> = client
            .query(
                &format!(
                    "SELECT id, fhir_id FROM {table} WHERE fhir_id = ANY($1) \
                     UNION ALL \
                     SELECT id, resource_json->>'id' FROM {table} WHERE resource_json->>'id' = ANY($1)"
                ),
                &[&wanted],
            )
            .await
            .map_err(db)?
            .into_iter()
            .map(|r| (r.get::<_, String>(0), r.get::<_, String>(1)))
            .filter(|(sid, _)| !in_batch.contains(sid.as_str()))
            .map(|(_, id)| id)
            .filter(|id| !reserved.contains(id))
            .collect();
        if taken.is_empty() {
            break;
        }
        reserved.extend(taken);
        changes = resource_ids::assign(&rows, &reserved);
    }
    if changes.is_empty() {
        return Ok(Reassigned::Done);
    }
    let (sids, fids): (Vec<String>, Vec<String>) = changes.into_iter().unzip();
    client
        .execute(
            &format!(
                "UPDATE {table} t SET fhir_id = v.f \
                 FROM UNNEST($1::text[], $2::text[]) AS v(s, f) WHERE t.id = v.s"
            ),
            &[&sids, &fids],
        )
        .await
        .map_err(db)?;
    Ok(Reassigned::Done)
}

/// Startup repair: assign ids to rows that have none (written before the
/// column existed) and split every group whose rows report the same id —
/// e.g. LOINC 2.80 and 2.83 both reporting `loinc`. Idempotent.
///
/// It runs while other instances may be serving and importing into the same
/// database (a rolling restart, a second replica, `hts import`), so it never
/// waits for a lock while it holds one, and cannot be part of a deadlock:
///
/// - Every write to the resource tables bumps the one `terminology_epoch` row
///   (a statement trigger) and keeps it locked until commit. A repair that
///   updated rows first and then reached the epoch row from its own trigger
///   could wait there for an import that was in turn waiting for those rows
///   (`INSERT … ON CONFLICT` on a row the repair had just updated): the
///   deadlock seen when instances started during an import. Each repair
///   transaction therefore locks the epoch row first, holding nothing yet,
///   with a short `lock_timeout`.
/// - It then locks the rows of the groups it rewrites with
///   `FOR UPDATE NOWAIT`. A row held by another transaction means a writer is
///   in the middle of that group (and recomputes its ids itself), so the
///   groups are left for later, as is everything when the epoch row stays
///   busy.
///
/// Groups left this way are tried again a few times, then left to the next
/// start; until then their rows report the id they had.
pub async fn repair(client: &mut deadpool_postgres::Object) -> Result<usize, HtsError> {
    const PASSES: u32 = 3;
    let mut fixed = 0;
    for table in TABLES {
        let pending: Vec<String> = client
            .query(
                &format!(
                    "SELECT DISTINCT resource_json->>'id' FROM {table} \
                     WHERE fhir_id IS NULL AND resource_json->>'id' IS NOT NULL \
                     UNION \
                     SELECT resource_json->>'id' FROM {table} \
                     WHERE resource_json->>'id' IS NOT NULL AND fhir_id IN \
                       (SELECT fhir_id FROM {table} WHERE fhir_id IS NOT NULL \
                        GROUP BY fhir_id HAVING COUNT(*) > 1)"
                ),
                &[],
            )
            .await
            .map_err(db)?
            .into_iter()
            .map(|r| r.get(0))
            .collect();
        if pending.is_empty() {
            continue;
        }
        let mut left: Vec<String> = pending;
        let mut done = 0;
        for pass in 1..=PASSES {
            let mut busy = Vec::new();
            for chunk in left.chunks(1000) {
                if repair_groups(client, table, chunk).await? {
                    done += chunk.len();
                } else if chunk.len() == 1 {
                    busy.extend_from_slice(chunk);
                } else {
                    // One group in use holds back no other.
                    for group in chunk {
                        if repair_groups(client, table, std::slice::from_ref(group)).await? {
                            done += 1;
                        } else {
                            busy.push(group.clone());
                        }
                    }
                }
            }
            left = busy;
            if left.is_empty() || pass == PASSES {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500 * u64::from(pass))).await;
        }
        if done > 0 {
            tracing::info!(table, groups = done, "Assigned unique resource ids");
        }
        if !left.is_empty() {
            tracing::warn!(
                table,
                groups = left.len(),
                "Resource id repair skipped groups another transaction is writing; \
                 that write assigns their ids, else the next start repairs them"
            );
        }
        fixed += done;
    }
    Ok(fixed)
}

/// One repair transaction over the groups `declared` (see [`repair`]):
/// `false` when the epoch row or a row of the groups is held by another
/// transaction, and nothing was changed.
async fn repair_groups(
    client: &mut deadpool_postgres::Object,
    table: &str,
    declared: &[String],
) -> Result<bool, HtsError> {
    let busy = |e: &tokio_postgres::Error| {
        e.code() == Some(&tokio_postgres::error::SqlState::LOCK_NOT_AVAILABLE)
    };
    let tx = client.transaction().await.map_err(db)?;
    tx.batch_execute("SET LOCAL lock_timeout = '2s'")
        .await
        .map_err(db)?;
    match tx
        .query(
            "SELECT 1 FROM terminology_epoch WHERE id = 1 FOR UPDATE",
            &[],
        )
        .await
    {
        Ok(_) => {}
        Err(e) if busy(&e) => {
            let _ = tx.rollback().await;
            return Ok(false);
        }
        Err(e) => return Err(db(e)),
    }
    match reassign_rows(&*tx, table, declared, RowLocks::NoWait).await? {
        Reassigned::Done => {
            tx.commit().await.map_err(db)?;
            Ok(true)
        }
        Reassigned::Busy => {
            let _ = tx.rollback().await;
            Ok(false)
        }
    }
}

/// Resolve a requested id to `(storage id, reported id)`: the row reporting
/// it; else a storage id (best version by precedence when it names several);
/// else `<declared>-<version>` of the default version. See the SQLite twin.
pub(crate) async fn resolve<C: GenericClient + Sync>(
    client: &C,
    table: &str,
    id: &str,
) -> Result<Option<(String, String)>, HtsError> {
    if let Some(row) = client
        .query_opt(
            &format!("SELECT id FROM {table} WHERE fhir_id = $1 LIMIT 1"),
            &[&id],
        )
        .await
        .map_err(db)?
    {
        return Ok(Some((row.get(0), id.to_owned())));
    }
    // Matched on the segment before the first `|` (expression-indexed)
    // rather than an `id >= x||'|'` range, which does not hold under a
    // linguistic collation.
    if let Some(row) = client
        .query_opt(
            &format!(
                "SELECT id, fhir_id FROM {table} \
                 WHERE id = $1 OR (split_part(id, '|', 1) = $1 AND strpos(id, '|') > 0) \
                 ORDER BY (id = $1) DESC, {} LIMIT 1",
                group_order_by(table)
            ),
            &[&id],
        )
        .await
        .map_err(db)?
    {
        let sid: String = row.get(0);
        let fhir: Option<String> = row.get(1);
        let reported = resource_ids::reported_id(&sid, fhir.as_deref());
        return Ok(Some((sid, reported)));
    }
    for (declared, _) in resource_ids::versioned_id_candidates(id) {
        let rows = client
            .query(
                &format!("SELECT id, version FROM {table} WHERE resource_json->>'id' = $1"),
                &[&declared],
            )
            .await
            .map_err(db)?;
        if let Some(row) = rows.into_iter().find(|r| {
            resource_ids::versioned_id(declared, r.get::<_, Option<String>>(1).as_deref()) == id
        }) {
            return Ok(Some((row.get(0), id.to_owned())));
        }
    }
    Ok(None)
}

/// `(storage id, declared id)` of the row reporting `id`.
pub(crate) async fn reported_row<C: GenericClient + Sync>(
    client: &C,
    table: &str,
    id: &str,
) -> Result<Option<(String, Option<String>)>, HtsError> {
    Ok(client
        .query_opt(
            &format!("SELECT id, resource_json->>'id' FROM {table} WHERE fhir_id = $1 LIMIT 1"),
            &[&id],
        )
        .await
        .map_err(db)?
        .map(|r| (r.get(0), r.get(1))))
}
