//! SQLite-backed ECL evaluator.
//!
//! Translates a parsed [`EclExpr`] into one or more SQL queries against the
//! `concepts` and `concept_hierarchy` tables and returns the matching set of
//! `(code, display)` pairs.
//!
//! Gated on `feature = "sqlite"` because every helper uses `rusqlite`
//! types directly. A future Postgres-backed evaluator will live alongside
//! this module and consume the same `EclExpr` AST from `super::parser`.
//! (The module is declared `#[cfg(feature = "sqlite")]` in `mod.rs`, so no
//! redundant inner `#![cfg]` is needed here.)
//!
//! # Strategy
//!
//! Each operator maps to a recursive CTE:
//!
//! | Operator | SQL pattern |
//! |----------|-------------|
//! | `< id` | Walk `concept_hierarchy` from `parent_code = id` downward |
//! | `<< id` | Same but seed with `id` itself |
//! | `> id` | Walk `concept_hierarchy` from `child_code = id` upward |
//! | `>> id` | Same but seed with `id` itself |
//! | `id` (exact) | Single row lookup in `concepts` |
//! | `*` | All rows in `concepts` for this system |
//! | `^ id` | `refset_members` rows of reference set `id` |
//!
//! The hierarchy operators read the precomputed `concept_closure` when it
//! holds the focus concept (its self-link), one indexed range scan; the
//! recursive CTE over `concept_hierarchy` is the fallback for systems whose
//! closure is not built yet. For `<< 404684003` on SNOMED CT the CTE took
//! over a second per evaluation.
//!
//! `AND` / `OR` / `MINUS` are evaluated by collecting both sides into
//! `HashSet<String>` (code-keyed) and performing set operations in Rust.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};

use crate::error::HtsError;

use super::parser::{ConceptOperator, EclExpr, FocusConcept};

pub use super::ResolvedConcept;

/// Evaluate an [`EclExpr`] against the given code system and return the
/// matching concepts ordered by code.
///
/// `system_id` is the opaque `code_systems.id` value (UUID string) for the
/// target code system (typically SNOMED CT).
pub fn evaluate(
    conn: &Connection,
    system_id: &str,
    expr: &EclExpr,
) -> Result<Vec<ResolvedConcept>, HtsError> {
    let map = eval_to_map(conn, system_id, expr)?;
    let mut result: Vec<ResolvedConcept> = map.into_values().collect();
    result.sort_by(|a, b| a.code.cmp(&b.code));
    Ok(result)
}

/// The subset of `candidates` that `expr` selects.
///
/// Answers each operator for the candidates only, with one indexed query per
/// focus concept: `concept_closure` for the hierarchy operators (when it is
/// built for the focus concept), `refset_members` for `^`. Sub-expressions
/// without such a shortcut are evaluated in full and intersected.
pub fn filter_codes(
    conn: &Connection,
    system_id: &str,
    expr: &EclExpr,
    candidates: &[String],
) -> Result<HashSet<String>, HtsError> {
    if candidates.is_empty() {
        return Ok(HashSet::new());
    }
    match expr {
        // A chain is walked in a loop (`super::or_operands`).
        EclExpr::And(..) => {
            // Each operand narrows what the previous ones kept.
            let mut kept: Vec<String> = candidates.to_vec();
            for operand in super::and_operands(expr) {
                kept = filter_codes(conn, system_id, operand, &kept)?
                    .into_iter()
                    .collect();
            }
            Ok(kept.into_iter().collect())
        }
        EclExpr::Or(..) => {
            // Each operand is asked only about what none before selected.
            let mut out: HashSet<String> = HashSet::new();
            for operand in super::or_operands(expr) {
                let rest: Vec<String> = candidates
                    .iter()
                    .filter(|c| !out.contains(*c))
                    .cloned()
                    .collect();
                out.extend(filter_codes(conn, system_id, operand, &rest)?);
            }
            Ok(out)
        }
        EclExpr::Minus(l, r) => {
            let left: Vec<String> = filter_codes(conn, system_id, l, candidates)?
                .into_iter()
                .collect();
            let drop = filter_codes(conn, system_id, r, &left)?;
            Ok(left.into_iter().filter(|c| !drop.contains(c)).collect())
        }
        EclExpr::Focus {
            op: Some(op),
            concept: FocusConcept::Id(id),
        } if closure_has(conn, system_id, id)? => {
            let (select, given, include_self) = match op {
                ConceptOperator::DescendantOf => ("descendant_code", "ancestor_code", false),
                ConceptOperator::DescendantOrSelf => ("descendant_code", "ancestor_code", true),
                ConceptOperator::AncestorOf => ("ancestor_code", "descendant_code", false),
                ConceptOperator::AncestorOrSelf => ("ancestor_code", "descendant_code", true),
            };
            let sql = format!(
                "SELECT {select} FROM concept_closure
                 WHERE system_id = ?1 AND {given} = ?2
                   AND {select} IN (SELECT value FROM json_each(?3))
                   AND (?4 OR {select} != ?2)"
            );
            query_codes(
                conn,
                &sql,
                rusqlite::params![system_id, id, codes_json(candidates)?, include_self],
            )
        }
        EclExpr::MemberOf(refsets) => match refsets.as_ref() {
            EclExpr::Focus {
                op: None,
                concept: FocusConcept::Id(id),
            } => {
                require_members(conn, system_id)?;
                query_codes(
                    conn,
                    "SELECT referenced_code FROM refset_members
                     WHERE system_id = ?1 AND refset_id = ?2
                       AND referenced_code IN (SELECT value FROM json_each(?3))",
                    rusqlite::params![system_id, id, codes_json(candidates)?],
                )
            }
            _ => intersect_full(conn, system_id, expr, candidates),
        },
        _ => intersect_full(conn, system_id, expr, candidates),
    }
}

/// Evaluate `expr` in full and keep the candidates it selects.
fn intersect_full(
    conn: &Connection,
    system_id: &str,
    expr: &EclExpr,
    candidates: &[String],
) -> Result<HashSet<String>, HtsError> {
    let members = eval_to_map(conn, system_id, expr)?;
    Ok(candidates
        .iter()
        .filter(|c| members.contains_key(c.as_str()))
        .cloned()
        .collect())
}

fn codes_json(codes: &[String]) -> Result<String, HtsError> {
    serde_json::to_string(codes).map_err(|e| HtsError::Internal(e.to_string()))
}

/// Run a query whose single column is a code.
fn query_codes(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<HashSet<String>, HtsError> {
    let mut stmt = conn
        .prepare_cached(sql)
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    stmt.query_map(params, |r| r.get::<_, String>(0))
        .map_err(|e| HtsError::StorageError(e.to_string()))?
        .collect::<Result<HashSet<_>, _>>()
        .map_err(|e| HtsError::StorageError(e.to_string()))
}

// ── Core recursive evaluator ──────────────────────────────────────────────────

/// Evaluate `expr` to a `HashMap<code, ResolvedConcept>` for set operations.
fn eval_to_map(
    conn: &Connection,
    system_id: &str,
    expr: &EclExpr,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    match expr {
        EclExpr::Focus { op, concept } => eval_focus(conn, system_id, op.as_ref(), concept),

        // A chain is walked in a loop (`super::or_operands`).
        EclExpr::And(..) => {
            // Intersection: the first operand's concepts that every later
            // one selects.
            let mut operands = super::and_operands(expr).into_iter();
            let first = operands.next().expect("a chain has an operand");
            let mut l = eval_to_map(conn, system_id, first)?;
            for operand in operands {
                let r = eval_to_map(conn, system_id, operand)?;
                l.retain(|code, _| r.contains_key(code.as_str()));
            }
            Ok(l)
        }

        EclExpr::Or(..) => {
            // Union: an earlier operand's entry for a code is kept (for its
            // display).
            let mut l = HashMap::new();
            for operand in super::or_operands(expr) {
                for (code, concept) in eval_to_map(conn, system_id, operand)? {
                    l.entry(code).or_insert(concept);
                }
            }
            Ok(l)
        }

        EclExpr::Minus(left, right) => {
            let l = eval_to_map(conn, system_id, left)?;
            let r_keys: HashSet<String> =
                eval_to_map(conn, system_id, right)?.into_keys().collect();
            // Difference: remove codes present in the right side.
            let result = l
                .into_iter()
                .filter(|(code, _)| !r_keys.contains(code.as_str()))
                .collect();
            Ok(result)
        }

        EclExpr::MemberOf(refsets) => match refsets.as_ref() {
            EclExpr::Focus {
                op: None,
                concept: FocusConcept::Wildcard,
            } => fetch_members(conn, system_id, &[], true),
            // `^ id` names the refset directly; whether `id` is itself a
            // concept of the system does not matter.
            EclExpr::Focus {
                op: None,
                concept: FocusConcept::Id(id),
            } => fetch_members(conn, system_id, std::slice::from_ref(id), false),
            inner => {
                let ids: Vec<String> = eval_to_map(conn, system_id, inner)?.into_keys().collect();
                fetch_members(conn, system_id, &ids, false)
            }
        },
    }
}

/// Members (referenced components) of the given reference sets, or of every
/// reference set when `any` is set.
///
/// Membership comes from `refset_members`, which the SNOMED CT RF2 importer
/// fills from the Simple reference set files ([`require_members`]).
fn fetch_members(
    conn: &Connection,
    system_id: &str,
    refsets: &[String],
    any: bool,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    let err = |e: rusqlite::Error| HtsError::StorageError(e.to_string());
    require_members(conn, system_id)?;
    let mut out = HashMap::new();
    let mut push = |row: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
        let code: String = row.get(0)?;
        let display: Option<String> = row.get(1)?;
        out.entry(code.clone())
            .or_insert(ResolvedConcept { code, display });
        Ok(())
    };
    if any {
        let mut stmt = conn
            .prepare_cached(
                "SELECT DISTINCT c.code, c.display FROM refset_members m
                 JOIN concepts c ON c.system_id = m.system_id AND c.code = m.referenced_code
                 WHERE m.system_id = ?1",
            )
            .map_err(err)?;
        let mut rows = stmt.query([system_id]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            push(row).map_err(err)?;
        }
    } else {
        let mut stmt = conn
            .prepare_cached(
                "SELECT c.code, c.display FROM refset_members m
                 JOIN concepts c ON c.system_id = m.system_id AND c.code = m.referenced_code
                 WHERE m.system_id = ?1 AND m.refset_id = ?2",
            )
            .map_err(err)?;
        for refset in refsets {
            let mut rows = stmt.query([system_id, refset.as_str()]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                push(row).map_err(err)?;
            }
        }
    }
    Ok(out)
}

/// Fail unless the system has reference set members: a system with none was
/// imported without them (or before HTS read them), and an empty `^` answer
/// would look like a real one.
fn require_members(conn: &Connection, system_id: &str) -> Result<(), HtsError> {
    let imported: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM refset_members WHERE system_id = ?1)",
            [system_id],
            |r| r.get(0),
        )
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    if imported {
        return Ok(());
    }
    Err(HtsError::NotSupported(
        "Reference set membership (ECL `^`) is not available for this code system: no \
         reference set members were imported. Re-import the SNOMED CT RF2 release to load \
         the Simple reference sets."
            .into(),
    ))
}

/// `true` when `concept_closure` is built for `code` — every built closure
/// holds a self-link per concept.
fn closure_has(conn: &Connection, system_id: &str, code: &str) -> Result<bool, HtsError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM concept_closure
             WHERE system_id = ?1 AND ancestor_code = ?2 AND descendant_code = ?2)",
        rusqlite::params![system_id, code],
        |r| r.get(0),
    )
    .map_err(|e| HtsError::StorageError(e.to_string()))
}

/// Evaluate a focus concept with its optional unary operator.
fn eval_focus(
    conn: &Connection,
    system_id: &str,
    op: Option<&ConceptOperator>,
    concept: &FocusConcept,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    match (op, concept) {
        // Wildcard — return all concepts in the system.
        (_, FocusConcept::Wildcard) => fetch_all(conn, system_id),

        // No operator — exact concept lookup.
        (None, FocusConcept::Id(id)) => fetch_exact(conn, system_id, id),

        // < id — strict descendants.
        (Some(ConceptOperator::DescendantOf), FocusConcept::Id(id)) => {
            fetch_descendants(conn, system_id, id, false)
        }

        // << id — self + descendants.
        (Some(ConceptOperator::DescendantOrSelf), FocusConcept::Id(id)) => {
            fetch_descendants(conn, system_id, id, true)
        }

        // > id — strict ancestors.
        (Some(ConceptOperator::AncestorOf), FocusConcept::Id(id)) => {
            fetch_ancestors(conn, system_id, id, false)
        }

        // >> id — self + ancestors.
        (Some(ConceptOperator::AncestorOrSelf), FocusConcept::Id(id)) => {
            fetch_ancestors(conn, system_id, id, true)
        }
    }
}

// ── SQL helpers ───────────────────────────────────────────────────────────────

/// Fetch a single concept by code.
fn fetch_exact(
    conn: &Connection,
    system_id: &str,
    code: &str,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    let result: Option<Option<String>> = conn
        .query_row(
            "SELECT display FROM concepts WHERE system_id = ?1 AND code = ?2",
            rusqlite::params![system_id, code],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;

    let mut map = HashMap::new();
    if let Some(display) = result {
        map.insert(
            code.to_string(),
            ResolvedConcept {
                code: code.to_string(),
                display,
            },
        );
    }
    Ok(map)
}

/// Fetch all concepts in the system.
fn fetch_all(
    conn: &Connection,
    system_id: &str,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    let mut stmt = conn
        .prepare("SELECT code, display FROM concepts WHERE system_id = ?1")
        .map_err(|e| HtsError::StorageError(e.to_string()))?;

    let rows = stmt
        .query_map(rusqlite::params![system_id], |row| {
            Ok(ResolvedConcept {
                code: row.get(0)?,
                display: row.get(1)?,
            })
        })
        .map_err(|e| HtsError::StorageError(e.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;

    Ok(rows.into_iter().map(|c| (c.code.clone(), c)).collect())
}

/// The strict descendants of `?2` in system `?1`, with their displays.
///
/// The CTE seeds with the immediate children of the root and walks down.
/// `CROSS JOIN` fixes the join order: the recursion row stays on the outside
/// and each step is one lookup by parent code, and each walked code is then
/// one lookup in `concepts`. Left to the planner, the recursive step reads
/// every hierarchy row of the system for each row walked, which makes the
/// walk quadratic in its result.
const DESCENDANTS_SQL: &str = "
    WITH RECURSIVE desc_cte(code) AS (
        SELECT child_code
        FROM   concept_hierarchy
        WHERE  system_id = ?1 AND parent_code = ?2
        UNION
        SELECT h.child_code
        FROM   desc_cte d
        CROSS JOIN concept_hierarchy h
        WHERE  h.system_id = ?1 AND h.parent_code = d.code
    )
    SELECT c.code, c.display
    FROM   desc_cte d
    CROSS JOIN concepts c
    WHERE  c.system_id = ?1 AND c.code = d.code
";

/// The strict ancestors of `?2` in system `?1`, with their displays.
///
/// The mirror of [`DESCENDANTS_SQL`]: `CROSS JOIN` keeps the recursion row on
/// the outside and `INDEXED BY` makes each step a lookup by child code.
const ANCESTORS_SQL: &str = "
    WITH RECURSIVE anc_cte(code) AS (
        SELECT parent_code
        FROM   concept_hierarchy INDEXED BY idx_hierarchy_child
        WHERE  system_id = ?1 AND child_code = ?2
        UNION
        SELECT h.parent_code
        FROM   anc_cte a
        CROSS JOIN concept_hierarchy h INDEXED BY idx_hierarchy_child
        WHERE  h.system_id = ?1 AND h.child_code = a.code
    )
    SELECT c.code, c.display
    FROM   anc_cte a
    CROSS JOIN concepts c
    WHERE  c.system_id = ?1 AND c.code = a.code
";

/// Fetch descendants of `root_code` using a recursive CTE.
///
/// When `include_self` is `true` (`<< operator`), the root concept is also
/// included in the result.
pub(crate) fn fetch_descendants(
    conn: &Connection,
    system_id: &str,
    root_code: &str,
    include_self: bool,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    if closure_has(conn, system_id, root_code)? {
        let sql = "SELECT c.code, c.display
                   FROM concept_closure cc
                   JOIN concepts c ON c.system_id = ?1 AND c.code = cc.descendant_code
                   WHERE cc.system_id = ?1 AND cc.ancestor_code = ?2
                     AND (?3 OR cc.descendant_code != ?2)";
        return collect_rows(
            conn,
            sql,
            rusqlite::params![system_id, root_code, include_self],
        );
    }

    // The CTE seeds with the immediate children of root_code (< operator).
    // For << (include_self), we additionally union in the root itself.
    let mut map = collect_query(conn, DESCENDANTS_SQL, system_id, root_code)?;

    if include_self {
        // Also add the root concept itself.
        let self_row: Option<Option<String>> = conn
            .query_row(
                "SELECT display FROM concepts WHERE system_id = ?1 AND code = ?2",
                rusqlite::params![system_id, root_code],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e: rusqlite::Error| HtsError::StorageError(e.to_string()))?;

        if let Some(display) = self_row {
            map.entry(root_code.to_string()).or_insert(ResolvedConcept {
                code: root_code.to_string(),
                display,
            });
        }
    }

    Ok(map)
}

/// Fetch ancestors of `start_code` using a recursive CTE.
///
/// When `include_self` is `true` (`>> operator`), the start concept is also
/// included in the result.
fn fetch_ancestors(
    conn: &Connection,
    system_id: &str,
    start_code: &str,
    include_self: bool,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    if closure_has(conn, system_id, start_code)? {
        let sql = "SELECT c.code, c.display
                   FROM concept_closure cc INDEXED BY idx_closure_descendant
                   JOIN concepts c ON c.system_id = ?1 AND c.code = cc.ancestor_code
                   WHERE cc.system_id = ?1 AND cc.descendant_code = ?2
                     AND (?3 OR cc.ancestor_code != ?2)";
        return collect_rows(
            conn,
            sql,
            rusqlite::params![system_id, start_code, include_self],
        );
    }

    let mut map = collect_query(conn, ANCESTORS_SQL, system_id, start_code)?;

    if include_self {
        let self_row: Option<Option<String>> = conn
            .query_row(
                "SELECT display FROM concepts WHERE system_id = ?1 AND code = ?2",
                rusqlite::params![system_id, start_code],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e: rusqlite::Error| HtsError::StorageError(e.to_string()))?;

        if let Some(display) = self_row {
            map.entry(start_code.to_string())
                .or_insert(ResolvedConcept {
                    code: start_code.to_string(),
                    display,
                });
        }
    }

    Ok(map)
}

/// Run a `(code, display)` query and collect the rows by code.
fn collect_rows(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    let mut stmt = conn
        .prepare_cached(sql)
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    let rows = stmt
        .query_map(params, |row| {
            Ok(ResolvedConcept {
                code: row.get(0)?,
                display: row.get(1)?,
            })
        })
        .map_err(|e| HtsError::StorageError(e.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;
    Ok(rows.into_iter().map(|c| (c.code.clone(), c)).collect())
}

/// Execute a two-parameter `(system_id, code)` query and collect results into
/// a `HashMap<code, ResolvedConcept>`.
fn collect_query(
    conn: &Connection,
    sql: &str,
    system_id: &str,
    code: &str,
) -> Result<HashMap<String, ResolvedConcept>, HtsError> {
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| HtsError::StorageError(e.to_string()))?;

    let rows = stmt
        .query_map(rusqlite::params![system_id, code], |row| {
            Ok(ResolvedConcept {
                code: row.get(0)?,
                display: row.get(1)?,
            })
        })
        .map_err(|e| HtsError::StorageError(e.to_string()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| HtsError::StorageError(e.to_string()))?;

    Ok(rows.into_iter().map(|c| (c.code.clone(), c)).collect())
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;
    use crate::backends::SqliteTerminologyBackend;
    use crate::ecl::parser;

    /// Minimal hierarchy for tests:
    ///
    /// ```text
    /// ROOT (000)
    /// └── Disease (100)
    ///     ├── Infectious (101)
    ///     │   ├── Bacterial (102)
    ///     │   └── Viral (103)
    ///     └── Chronic (104)
    ///         └── Diabetes (105)
    /// ```
    fn setup_db() -> (SqliteTerminologyBackend, String) {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let pool = backend.pool();
        let conn = pool.get().unwrap();

        let now = "2024-01-01T00:00:00Z";
        let sys_id = "test-system-id";

        conn.execute(
            "INSERT INTO code_systems (id, url, version, name, status, content, created_at, updated_at)
             VALUES (?1, 'http://snomed.info/sct', '20240101', 'SNOMED CT', 'active', 'complete', ?2, ?2)",
            rusqlite::params![sys_id, now],
        ).unwrap();

        let concepts = [
            ("000", "Root"),
            ("100", "Disease"),
            ("101", "Infectious Disease"),
            ("102", "Bacterial Disease"),
            ("103", "Viral Disease"),
            ("104", "Chronic Disease"),
            ("105", "Diabetes"),
        ];

        for (code, display) in concepts {
            conn.execute(
                "INSERT INTO concepts (system_id, code, display) VALUES (?1, ?2, ?3)",
                rusqlite::params![sys_id, code, display],
            )
            .unwrap();
        }

        let edges = [
            ("000", "100"),
            ("100", "101"),
            ("100", "104"),
            ("101", "102"),
            ("101", "103"),
            ("104", "105"),
        ];

        for (parent, child) in edges {
            conn.execute(
                "INSERT INTO concept_hierarchy (system_id, parent_code, child_code)
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![sys_id, parent, child],
            )
            .unwrap();
        }

        drop(conn);
        (backend, sys_id.to_string())
    }

    fn eval(backend: &SqliteTerminologyBackend, system_id: &str, ecl: &str) -> Vec<String> {
        let expr = parser::parse(ecl).expect("parse failed");
        let conn = backend.pool().get().unwrap();
        let mut codes: Vec<String> = evaluate(&conn, system_id, &expr)
            .expect("eval failed")
            .into_iter()
            .map(|c| c.code)
            .collect();
        codes.sort();
        codes
    }

    // ── Exact concept ─────────────────────────────────────────────────────────

    #[test]
    fn exact_concept_returns_single() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "100");
        assert_eq!(codes, vec!["100"]);
    }

    #[test]
    fn exact_concept_not_found_returns_empty() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "999");
        assert!(codes.is_empty());
    }

    // ── Wildcard ──────────────────────────────────────────────────────────────

    #[test]
    fn wildcard_returns_all_concepts() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "*");
        assert_eq!(codes.len(), 7);
    }

    // ── Descendant of (<) ────────────────────────────────────────────────────

    #[test]
    fn descendant_of_disease_does_not_include_self() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "< 100");
        assert!(!codes.contains(&"100".to_string()), "self must be excluded");
        assert!(codes.contains(&"101".to_string()));
        assert!(codes.contains(&"102".to_string()));
        assert!(codes.contains(&"103".to_string()));
        assert!(codes.contains(&"104".to_string()));
        assert!(codes.contains(&"105".to_string()));
        assert_eq!(codes.len(), 5);
    }

    #[test]
    fn descendant_of_leaf_returns_empty() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "< 105");
        assert!(codes.is_empty());
    }

    #[test]
    fn descendant_of_infectious_returns_direct_and_indirect() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "< 101");
        assert_eq!(codes, vec!["102", "103"]);
    }

    // ── Descendant or self (<<) ───────────────────────────────────────────────

    #[test]
    fn descendant_or_self_includes_root() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "<< 100");
        assert!(codes.contains(&"100".to_string()), "self must be included");
        assert_eq!(codes.len(), 6);
    }

    #[test]
    fn descendant_or_self_leaf_returns_only_self() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "<< 105");
        assert_eq!(codes, vec!["105"]);
    }

    // ── Ancestor of (>) ───────────────────────────────────────────────────────

    #[test]
    fn ancestor_of_does_not_include_self() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "> 105");
        assert!(!codes.contains(&"105".to_string()), "self must be excluded");
        assert!(codes.contains(&"104".to_string()));
        assert!(codes.contains(&"100".to_string()));
        assert!(codes.contains(&"000".to_string()));
        assert_eq!(codes.len(), 3);
    }

    #[test]
    fn ancestor_of_root_returns_empty() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "> 000");
        assert!(codes.is_empty());
    }

    // ── Ancestor or self (>>) ─────────────────────────────────────────────────

    #[test]
    fn ancestor_or_self_includes_self() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, ">> 105");
        assert!(codes.contains(&"105".to_string()), "self must be included");
        assert_eq!(codes.len(), 4);
    }

    // ── AND (intersection) ────────────────────────────────────────────────────

    #[test]
    fn and_intersection_overlapping() {
        let (backend, sys_id) = setup_db();
        // descendants of 100 ∩ descendants of 101 = descendants of 101
        let codes = eval(&backend, &sys_id, "< 100 AND < 101");
        assert_eq!(codes, vec!["102", "103"]);
    }

    #[test]
    fn and_intersection_disjoint_returns_empty() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "<< 101 AND << 104");
        assert!(codes.is_empty());
    }

    // ── OR (union) ────────────────────────────────────────────────────────────

    #[test]
    fn or_union_combines_sets() {
        let (backend, sys_id) = setup_db();
        let codes = eval(&backend, &sys_id, "<< 102 OR << 105");
        assert_eq!(codes, vec!["102", "105"]);
    }

    #[test]
    fn or_union_no_duplicates() {
        let (backend, sys_id) = setup_db();
        // Both sides include 100; result must deduplicate.
        let codes = eval(&backend, &sys_id, "<< 100 OR << 100");
        let unique: HashSet<_> = codes.iter().cloned().collect();
        assert_eq!(codes.len(), unique.len(), "duplicates found: {codes:?}");
    }

    // ── MINUS (exclusion) ─────────────────────────────────────────────────────

    #[test]
    fn minus_removes_subtree() {
        let (backend, sys_id) = setup_db();
        // All of 100's descendants minus infectious subtree
        let codes = eval(&backend, &sys_id, "< 100 MINUS << 101");
        // Remaining: 104, 105 (infectious subtree 101/102/103 removed)
        assert!(!codes.contains(&"101".to_string()));
        assert!(!codes.contains(&"102".to_string()));
        assert!(!codes.contains(&"103".to_string()));
        assert!(codes.contains(&"104".to_string()));
        assert!(codes.contains(&"105".to_string()));
    }

    #[test]
    fn minus_removes_nothing_if_disjoint() {
        let (backend, sys_id) = setup_db();
        let left = eval(&backend, &sys_id, "<< 101");
        let codes = eval(&backend, &sys_id, "<< 101 MINUS << 104");
        assert_eq!(codes, left);
    }

    // ── Compound / grouped ────────────────────────────────────────────────────

    #[test]
    fn compound_grouped_expression() {
        let (backend, sys_id) = setup_db();
        // (infectious OR chronic) AND leaf of chronic = diabetes
        let codes = eval(&backend, &sys_id, "(<< 101 OR << 104) AND << 105");
        assert_eq!(codes, vec!["105"]);
    }

    // ── Query plans ───────────────────────────────────────────────────────────

    fn query_plan(backend: &SqliteTerminologyBackend, sql: &str) -> Vec<String> {
        let conn = backend.pool().get().unwrap();
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map(rusqlite::params!["test-system-id", "000"], |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    }

    /// Every table access of the walk must be a lookup that binds the code
    /// column; a step that binds only `system_id` reads the whole system for
    /// each row walked.
    fn assert_walk_is_keyed(plan: &[String], hierarchy_key: &str) {
        let searches: Vec<&String> = plan.iter().filter(|l| l.starts_with("SEARCH")).collect();
        assert_eq!(searches.len(), 3, "plan: {plan:#?}");
        let hierarchy = format!("(system_id=? AND {hierarchy_key}=?)");
        assert!(searches[0].contains(hierarchy.as_str()), "plan: {plan:#?}");
        assert!(searches[1].contains(hierarchy.as_str()), "plan: {plan:#?}");
        assert!(
            searches[2].contains("(system_id=? AND code=?)"),
            "plan: {plan:#?}"
        );
        assert!(
            !plan.iter().any(|l| l.contains("AUTOMATIC")),
            "plan: {plan:#?}"
        );
    }

    #[test]
    fn descendant_walk_looks_up_each_step_by_parent_code() {
        let (backend, _) = setup_db();
        assert_walk_is_keyed(&query_plan(&backend, DESCENDANTS_SQL), "parent_code");
    }

    #[test]
    fn ancestor_walk_looks_up_each_step_by_child_code() {
        let (backend, _) = setup_db();
        assert_walk_is_keyed(&query_plan(&backend, ANCESTORS_SQL), "child_code");
    }

    /// 40,000 children under one root. A walk that reads the hierarchy once
    /// per child needs minutes for this; keyed lookups need well under a
    /// second, so the bound is loose enough for a slow machine.
    #[test]
    fn descendants_of_a_wide_root_are_fetched_in_linear_time() {
        const CHILDREN: usize = 40_000;
        let (backend, sys_id) = setup_db();
        {
            let mut conn = backend.pool().get().unwrap();
            let tx = conn.transaction().unwrap();
            {
                let mut concept = tx
                    .prepare("INSERT INTO concepts (system_id, code, display) VALUES (?1, ?2, ?2)")
                    .unwrap();
                let mut edge = tx
                    .prepare(
                        "INSERT INTO concept_hierarchy (system_id, parent_code, child_code)
                         VALUES (?1, '105', ?2)",
                    )
                    .unwrap();
                for i in 0..CHILDREN {
                    let code = format!("w{i}");
                    concept.execute(rusqlite::params![sys_id, code]).unwrap();
                    edge.execute(rusqlite::params![sys_id, code]).unwrap();
                }
            }
            tx.commit().unwrap();
        }

        let started = std::time::Instant::now();
        let down = eval(&backend, &sys_id, "<< 105");
        let up = eval(&backend, &sys_id, ">> w7");
        let elapsed = started.elapsed();

        assert_eq!(down.len(), CHILDREN + 1);
        assert_eq!(up, vec!["000", "100", "104", "105", "w7"]);
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "took {elapsed:?}"
        );
    }

    #[test]
    fn a_hierarchy_cycle_does_not_loop() {
        let (backend, sys_id) = setup_db();
        backend
            .pool()
            .get()
            .unwrap()
            .execute(
                "INSERT INTO concept_hierarchy (system_id, parent_code, child_code)
                 VALUES (?1, '105', '100')",
                rusqlite::params![sys_id],
            )
            .unwrap();
        assert_eq!(
            eval(&backend, &sys_id, "< 104"),
            vec!["100", "101", "102", "103", "104", "105"]
        );
        assert_eq!(
            eval(&backend, &sys_id, "> 104"),
            vec!["000", "100", "104", "105"]
        );
    }

    #[test]
    fn a_hierarchy_edge_to_an_unknown_code_is_not_returned() {
        let (backend, sys_id) = setup_db();
        backend
            .pool()
            .get()
            .unwrap()
            .execute(
                "INSERT INTO concept_hierarchy (system_id, parent_code, child_code)
                 VALUES (?1, '105', 'ghost')",
                rusqlite::params![sys_id],
            )
            .unwrap();
        assert_eq!(eval(&backend, &sys_id, "<< 105"), vec!["105"]);
    }

    // ── Display values ────────────────────────────────────────────────────────

    #[test]
    fn resolved_concepts_carry_display() {
        let (backend, sys_id) = setup_db();
        let expr = parser::parse("<< 105").unwrap();
        let conn = backend.pool().get().unwrap();
        let results = evaluate(&conn, &sys_id, &expr).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].display.as_deref(), Some("Diabetes"));
    }

    // ── Closure-backed hierarchy operators ────────────────────────────────────

    #[test]
    fn closure_and_hierarchy_walk_agree() {
        let (backend, sys_id) = setup_db();
        let exprs = [
            "< 100", "<< 100", "< 105", "<< 105", "> 105", ">> 105", "> 000", ">> 101", "< 999",
            "<< 999",
        ];
        let walked: Vec<Vec<String>> = exprs.iter().map(|e| eval(&backend, &sys_id, e)).collect();
        {
            let conn = backend.pool().get().unwrap();
            crate::backends::sqlite::schema::build_concept_closure(&conn, &sys_id).unwrap();
            assert!(closure_has(&conn, &sys_id, "100").unwrap());
        }
        for (e, before) in exprs.iter().zip(walked) {
            assert_eq!(eval(&backend, &sys_id, e), before, "{e}");
        }
    }

    // ── Member-of (^) ─────────────────────────────────────────────────────────

    fn add_members(backend: &SqliteTerminologyBackend, sys_id: &str, rows: &[(&str, &str)]) {
        let conn = backend.pool().get().unwrap();
        for (refset, code) in rows {
            conn.execute(
                "INSERT INTO refset_members (system_id, refset_id, referenced_code)
                 VALUES (?1, ?2, ?3)",
                rusqlite::params![sys_id, refset, code],
            )
            .unwrap();
        }
    }

    #[test]
    fn member_of_returns_refset_members() {
        let (backend, sys_id) = setup_db();
        add_members(
            &backend,
            &sys_id,
            &[("R1", "102"), ("R1", "105"), ("R2", "103"), ("R1", "999")],
        );
        // 999 is a member but not a concept of the system: dropped.
        assert_eq!(eval(&backend, &sys_id, "^ R1"), vec!["102", "105"]);
        assert_eq!(eval(&backend, &sys_id, "^ *"), vec!["102", "103", "105"]);
        // `^ (expr)`: the refsets are the concepts `expr` selects.
        assert!(eval(&backend, &sys_id, "^ (R1 OR R2)").is_empty());
        backend
            .pool()
            .get()
            .unwrap()
            .execute_batch(
                "INSERT INTO concepts (system_id, code, display) VALUES
                     ('test-system-id', 'R1', 'Refset one'), ('test-system-id', 'R2', 'Refset two')",
            )
            .unwrap();
        assert_eq!(
            eval(&backend, &sys_id, "^ (R1 OR R2)"),
            vec!["102", "103", "105"]
        );
        assert_eq!(eval(&backend, &sys_id, "^ R1 AND << 101"), vec!["102"]);
        assert_eq!(eval(&backend, &sys_id, "<< 100 MINUS ^ R1").len(), 4);
        assert!(eval(&backend, &sys_id, "^ R9").is_empty());
    }

    #[test]
    fn member_of_without_imported_members_is_an_error() {
        let (backend, sys_id) = setup_db();
        let conn = backend.pool().get().unwrap();
        let expr = parser::parse("^ R1").unwrap();
        assert!(matches!(
            evaluate(&conn, &sys_id, &expr),
            Err(HtsError::NotSupported(_))
        ));
    }

    /// `filter_codes` (candidate-restricted) agrees with full evaluation,
    /// with and without the closure, for every operator.
    #[test]
    fn filter_codes_agrees_with_full_evaluation() {
        let (backend, sys_id) = setup_db();
        add_members(&backend, &sys_id, &[("R1", "102"), ("R1", "105")]);
        let candidates: Vec<String> = ["000", "100", "101", "102", "103", "104", "105", "999"]
            .iter()
            .map(|c| c.to_string())
            .collect();
        let exprs = [
            "< 100",
            "<< 101",
            "> 105",
            ">> 103",
            "^ R1",
            "^ R1 OR < 104",
            "<< 100 MINUS << 101",
            "<< 100 AND ^ R1",
            "*",
            "101",
        ];
        let check = |label: &str| {
            let conn = backend.pool().get().unwrap();
            for e in exprs {
                let expr = parser::parse(e).unwrap();
                let mut got: Vec<String> = filter_codes(&conn, &sys_id, &expr, &candidates)
                    .unwrap()
                    .into_iter()
                    .collect();
                got.sort();
                assert_eq!(got, eval(&backend, &sys_id, e), "{label}: {e}");
            }
        };
        check("hierarchy walk");
        crate::backends::sqlite::schema::build_concept_closure(
            &backend.pool().get().unwrap(),
            &sys_id,
        )
        .unwrap();
        check("closure");
    }
    /// The longest chains the parser accepts are evaluated in a loop, on a
    /// 2 MiB stack (a blocking pool thread's), in full and against
    /// candidates: one recursion per term would be as deep as the chain.
    #[test]
    fn the_longest_chains_evaluate_on_a_small_stack() {
        let (backend, sys_id) = setup_db();
        let max = parser::MAX_FOCUS_CONCEPTS;
        let or = vec!["<< 101"; max].join(" OR ");
        let and = vec!["<< 100"; max].join(" AND ");
        let got = std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(move || {
                let conn = backend.pool().get().unwrap();
                let candidates: Vec<String> =
                    ["100", "101", "102", "105"].map(String::from).to_vec();
                [&or, &and]
                    .map(|e| {
                        let expr = parser::parse(e).unwrap();
                        let mut full: Vec<String> = evaluate(&conn, &sys_id, &expr)
                            .unwrap()
                            .into_iter()
                            .map(|c| c.code)
                            .collect();
                        full.sort();
                        let mut some: Vec<String> =
                            filter_codes(&conn, &sys_id, &expr, &candidates)
                                .unwrap()
                                .into_iter()
                                .collect();
                        some.sort();
                        (full, some)
                    })
                    .to_vec()
            })
            .unwrap()
            .join()
            .expect("no stack overflow");
        assert_eq!(got[0].0, ["101", "102", "103"]);
        assert_eq!(got[0].1, ["101", "102"]);
        assert_eq!(got[1].0, ["100", "101", "102", "103", "104", "105"]);
        assert_eq!(got[1].1, ["100", "101", "102", "105"]);
    }
}
