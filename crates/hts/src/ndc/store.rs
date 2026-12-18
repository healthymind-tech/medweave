//! The `ndc_*` tables, for both backends.
//!
//! `ndc_products`, `ndc_packages` and `ndc_properties` hold one NDC
//! distribution per `code_systems` row (deleted with it). They are created by
//! the first NDC import ([`sqlite::write`] / [`pg::write`]); a database
//! without them answers [`NdcAnswer::NoStore`]. The SQL is the same for both
//! backends (written with `?N` placeholders, `$N` for PostgreSQL).

use super::{FilterSpec, NdcAnswer, NdcConcept, NdcDetails, NdcQuery, NdcSystem, NdcTables};
#[allow(unused_imports)]
use crate::error::HtsError;

/// The tables, as SQLite and PostgreSQL both read them.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ndc_products (
    system_id  TEXT NOT NULL REFERENCES code_systems(id) ON DELETE CASCADE,
    nkey       BIGINT NOT NULL,
    code       TEXT NOT NULL,
    active     BIGINT NOT NULL,
    type_name  TEXT NOT NULL,
    trade_name TEXT NOT NULL,
    suffix     TEXT NOT NULL,
    dose_form  TEXT NOT NULL,
    route      TEXT NOT NULL,
    category   TEXT NOT NULL,
    company    TEXT NOT NULL,
    generics   TEXT NOT NULL,
    PRIMARY KEY (system_id, nkey)
);
CREATE INDEX IF NOT EXISTS idx_ndc_products_code ON ndc_products(system_id, code);
CREATE TABLE IF NOT EXISTS ndc_packages (
    system_id   TEXT NOT NULL REFERENCES code_systems(id) ON DELETE CASCADE,
    nkey        BIGINT NOT NULL,
    product_key BIGINT NOT NULL,
    code        TEXT NOT NULL,
    code11      TEXT NOT NULL,
    owns11      BIGINT NOT NULL,
    active      BIGINT NOT NULL,
    description TEXT NOT NULL,
    PRIMARY KEY (system_id, nkey)
);
CREATE INDEX IF NOT EXISTS idx_ndc_packages_code ON ndc_packages(system_id, code);
CREATE INDEX IF NOT EXISTS idx_ndc_packages_code11 ON ndc_packages(system_id, code11);
CREATE INDEX IF NOT EXISTS idx_ndc_packages_product ON ndc_packages(system_id, product_key);
CREATE TABLE IF NOT EXISTS ndc_properties (
    system_id  TEXT NOT NULL REFERENCES code_systems(id) ON DELETE CASCADE,
    is_package BIGINT NOT NULL,
    nkey       BIGINT NOT NULL,
    seq        BIGINT NOT NULL,
    name       TEXT NOT NULL,
    value      TEXT NOT NULL,
    PRIMARY KEY (system_id, is_package, nkey, seq)
);
";

/// A bound SQL parameter.
#[derive(Debug, Clone)]
enum Arg {
    Text(String),
    Int(i64),
}

/// Columns of a located product: key, code, active, trade name, suffix,
/// category.
const PRODUCT_COLS: &str = "p.nkey, p.code, p.active, p.trade_name, p.suffix, p.category";
/// Columns of a located package: key, code, code11, owns11, active,
/// description, product code, trade name, suffix, category.
const PACKAGE_COLS: &str = "pkg.nkey, pkg.code, pkg.code11, pkg.owns11, pkg.active, \
     pkg.description, p.code, p.trade_name, p.suffix, p.category";
const PACKAGE_FROM: &str = "ndc_packages pkg JOIN ndc_products p \
     ON p.system_id = pkg.system_id AND p.nkey = pkg.product_key";

/// What a row reader gives (both backends).
trait RowGet {
    fn text(&self, i: usize) -> String;
    fn int(&self, i: usize) -> i64;
}

fn product_concept(r: &dyn RowGet) -> NdcConcept {
    NdcConcept {
        key: r.int(0),
        code: r.text(1),
        is_package: false,
        active: r.int(2) == 1,
        trade_name: r.text(3),
        suffix: r.text(4),
        category: r.text(5),
        description: String::new(),
        code10: String::new(),
        code11: String::new(),
        owns_code11: false,
        product_code: String::new(),
    }
}

/// A package row; written as its 11-digit code when `code11`.
fn package_concept(r: &dyn RowGet, code11: bool) -> NdcConcept {
    let code10 = r.text(1);
    let eleven = r.text(2);
    NdcConcept {
        key: r.int(0),
        code: if code11 {
            eleven.clone()
        } else {
            code10.clone()
        },
        is_package: true,
        code10,
        code11: eleven,
        owns_code11: r.int(3) == 1,
        active: r.int(4) == 1,
        description: r.text(5),
        product_code: r.text(6),
        trade_name: r.text(7),
        suffix: r.text(8),
        category: r.text(9),
    }
}

/// A statement under construction: SQL with `?N` placeholders and its
/// arguments.
#[derive(Default)]
struct Sql {
    text: String,
    args: Vec<Arg>,
}

impl Sql {
    fn new(text: &str) -> Self {
        Sql {
            text: text.to_string(),
            args: Vec::new(),
        }
    }
    /// The placeholder for a new argument.
    fn bind(&mut self, a: Arg) -> String {
        self.args.push(a);
        format!("?{}", self.args.len())
    }
    fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }
    /// The statement with PostgreSQL placeholders.
    #[cfg(feature = "postgres")]
    fn pg_text(&self) -> String {
        self.text.replace('?', "$")
    }
}

/// `LIKE` pattern text with `%`, `_` and `\` escaped.
fn like_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The conditions of `spec` on products (`package = false`) or packages.
fn conditions(sql: &mut Sql, spec: &FilterSpec, package: bool) {
    if let Some(active) = spec.active {
        let p = sql.bind(Arg::Int(i64::from(active)));
        let alias = if package { "pkg" } else { "p" };
        sql.push(&format!(" AND {alias}.active = {p}"));
    }
    for list in &spec.categories {
        let marks: Vec<String> = list
            .iter()
            .map(|v| sql.bind(Arg::Text(v.clone())))
            .collect();
        sql.push(&format!(" AND p.category IN ({})", marks.join(", ")));
    }
    let eleven = package && spec.form == Some(super::PackageForm::ElevenDigit);
    if eleven {
        sql.push(" AND pkg.owns11 = 1");
    }
    let (display, code) = if package {
        (
            "LOWER(p.trade_name || ' ' || p.suffix || ' ' || pkg.description)",
            if eleven { "pkg.code11" } else { "pkg.code" },
        )
    } else {
        ("LOWER(p.trade_name || ' ' || p.suffix)", "p.code")
    };
    for w in &spec.words {
        let w = like_escape(&w.to_lowercase());
        let contains = sql.bind(Arg::Text(format!("%{w}%")));
        let prefix = sql.bind(Arg::Text(format!("{w}%")));
        sql.push(&format!(
            " AND ({display} LIKE {contains} ESCAPE '\\' OR {code} LIKE {prefix} ESCAPE '\\')"
        ));
    }
}

/// `SELECT <select> FROM` the products (or packages) `spec` selects.
fn filtered(system_id: &str, spec: &FilterSpec, package: bool, select: &str) -> Sql {
    let mut sql = Sql::default();
    let from = if package {
        PACKAGE_FROM
    } else {
        "ndc_products p"
    };
    let alias = if package { "pkg" } else { "p" };
    let sid = sql.bind(Arg::Text(system_id.to_string()));
    sql.push(&format!(
        "SELECT {select} FROM {from} WHERE {alias}.system_id = {sid}"
    ));
    conditions(&mut sql, spec, package);
    sql
}

/// The system query: newest (or the named) distribution that has NDC rows.
fn system_sql(version: Option<&str>) -> Sql {
    let mut sql = Sql::new("SELECT cs.id, cs.version FROM code_systems cs WHERE cs.url = ?1");
    sql.args.push(Arg::Text(super::NDC_URL.to_string()));
    if let Some(v) = version {
        let p = sql.bind(Arg::Text(v.to_string()));
        sql.push(&format!(" AND cs.version = {p}"));
    }
    sql.push(
        " AND EXISTS (SELECT 1 FROM ndc_products n WHERE n.system_id = cs.id) \
         ORDER BY CASE WHEN cs.current_pin = 1 THEN 1 ELSE 0 END DESC, cs.version_sort DESC \
         LIMIT 1",
    );
    sql
}

/// How to find a code: as a package code (hyphenated) or 11-digit code, then
/// as a product code.
fn locate_sqls(system_id: &str, code: &str) -> Vec<(Sql, bool, bool)> {
    let mut out = Vec::new();
    let sid = Arg::Text(system_id.to_string());
    let c = Arg::Text(code.to_string());
    if code.contains('-') {
        let mut s = Sql::new(&format!(
            "SELECT {PACKAGE_COLS} FROM {PACKAGE_FROM} WHERE pkg.system_id = ?1 AND pkg.code = ?2 \
             ORDER BY pkg.nkey LIMIT 1"
        ));
        s.args = vec![sid.clone(), c.clone()];
        out.push((s, true, false));
        let mut s = Sql::new(&format!(
            "SELECT {PRODUCT_COLS} FROM ndc_products p WHERE p.system_id = ?1 AND p.code = ?2 \
             ORDER BY p.nkey LIMIT 1"
        ));
        s.args = vec![sid, c];
        out.push((s, false, false));
    } else if code.len() == 11 && code.bytes().all(|b| b.is_ascii_digit()) {
        let mut s = Sql::new(&format!(
            "SELECT {PACKAGE_COLS} FROM {PACKAGE_FROM} WHERE pkg.system_id = ?1 AND pkg.code11 = ?2 \
             AND pkg.owns11 = 1 LIMIT 1"
        ));
        s.args = vec![sid, c];
        out.push((s, true, true));
    }
    out
}

/// The product details of a concept (its own, or its package's product).
fn details_sql(system_id: &str, c: &NdcConcept) -> Sql {
    let mut s = if c.is_package {
        Sql::new(
            "SELECT p.nkey, p.type_name, p.dose_form, p.route, p.company, p.generics \
             FROM ndc_products p WHERE p.system_id = ?1 AND p.nkey = \
             (SELECT product_key FROM ndc_packages WHERE system_id = ?1 AND nkey = ?2)",
        )
    } else {
        Sql::new(
            "SELECT p.nkey, p.type_name, p.dose_form, p.route, p.company, p.generics \
             FROM ndc_products p WHERE p.system_id = ?1 AND p.nkey = ?2",
        )
    };
    s.args = vec![Arg::Text(system_id.to_string()), Arg::Int(c.key)];
    s
}

fn properties_sql(system_id: &str, c: &NdcConcept, product_key: i64) -> Sql {
    // Two index lookups (an OR would scan the system's rows).
    let mut s = Sql::new(
        "SELECT is_package, name, value, seq FROM ndc_properties \
         WHERE system_id = ?1 AND is_package = 1 AND nkey = ?2 \
         UNION ALL SELECT is_package, name, value, seq FROM ndc_properties \
         WHERE system_id = ?1 AND is_package = 0 AND nkey = ?3 \
         ORDER BY 1 DESC, 4",
    );
    let own = if c.is_package { c.key } else { -1 };
    s.args = vec![
        Arg::Text(system_id.to_string()),
        Arg::Int(own),
        Arg::Int(product_key),
    ];
    s
}

/// The page of a filter: `(sql, package)` for the products and packages
/// parts, given the number of products it selects.
fn page_sqls(
    system_id: &str,
    spec: &FilterSpec,
    product_count: u64,
    offset: u64,
    count: u64,
) -> Vec<(Sql, bool)> {
    let mut out = Vec::new();
    let mut offset = offset;
    let mut count = count;
    if spec.products && offset < product_count {
        let mut s = filtered(system_id, spec, false, PRODUCT_COLS);
        s.push(&format!(" ORDER BY p.nkey LIMIT {count} OFFSET {offset}"));
        out.push((s, false));
        let taken = (product_count - offset).min(count);
        count -= taken;
        offset = 0;
    } else if spec.products {
        offset -= product_count;
    }
    if spec.packages && count > 0 {
        let mut s = filtered(system_id, spec, true, PACKAGE_COLS);
        s.push(&format!(" ORDER BY pkg.nkey LIMIT {count} OFFSET {offset}"));
        out.push((s, true));
    }
    out
}

// ── SQLite ──────────────────────────────────────────────────────────────────

#[cfg(feature = "sqlite")]
pub mod sqlite {
    use super::*;
    use rusqlite::{Connection, OptionalExtension, ToSql, params};

    fn err(e: rusqlite::Error) -> HtsError {
        HtsError::StorageError(e.to_string())
    }

    impl RowGet for rusqlite::Row<'_> {
        fn text(&self, i: usize) -> String {
            match self.get_ref(i) {
                Ok(rusqlite::types::ValueRef::Text(t)) | Ok(rusqlite::types::ValueRef::Blob(t)) => {
                    String::from_utf8_lossy(t).into_owned()
                }
                Ok(rusqlite::types::ValueRef::Integer(n)) => n.to_string(),
                _ => String::new(),
            }
        }
        fn int(&self, i: usize) -> i64 {
            self.get::<_, i64>(i).unwrap_or(0)
        }
    }

    fn bound(args: &[Arg]) -> Vec<Box<dyn ToSql>> {
        args.iter()
            .map(|a| -> Box<dyn ToSql> {
                match a {
                    Arg::Text(s) => Box::new(s.clone()),
                    Arg::Int(n) => Box::new(*n),
                }
            })
            .collect()
    }

    fn rows<T>(
        conn: &Connection,
        sql: &Sql,
        f: impl Fn(&rusqlite::Row<'_>) -> T,
    ) -> Result<Vec<T>, HtsError> {
        let mut stmt = conn.prepare(&sql.text).map_err(err)?;
        let args = bound(&sql.args);
        let refs: Vec<&dyn ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let mut out = Vec::new();
        let mut rs = stmt.query(refs.as_slice()).map_err(err)?;
        while let Some(r) = rs.next().map_err(err)? {
            out.push(f(r));
        }
        Ok(out)
    }

    fn has_tables(conn: &Connection) -> Result<bool, HtsError> {
        conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'ndc_properties'",
            [],
            |_| Ok(()),
        )
        .optional()
        .map(|o| o.is_some())
        .map_err(err)
    }

    /// Answer a read.
    pub fn query(conn: &Connection, q: &NdcQuery) -> Result<NdcAnswer, HtsError> {
        if !has_tables(conn)? {
            return Ok(NdcAnswer::NoStore);
        }
        Ok(match q {
            NdcQuery::System { version } => {
                let sql = system_sql(version.as_deref());
                NdcAnswer::System(
                    rows(conn, &sql, |r| NdcSystem {
                        system_id: r.text(0),
                        version: r.text(1),
                    })?
                    .pop(),
                )
            }
            NdcQuery::Locate { system_id, code } => {
                let mut found = None;
                for (sql, package, code11) in locate_sqls(system_id, code) {
                    let hit = rows(conn, &sql, |r| {
                        let mut c = if package {
                            package_concept(r, code11)
                        } else {
                            product_concept(r)
                        };
                        c.code = code.clone();
                        c
                    })?
                    .pop();
                    if hit.is_some() {
                        found = hit;
                        break;
                    }
                }
                NdcAnswer::Concept(found)
            }
            NdcQuery::Details { system_id, concept } => {
                let head = rows(conn, &details_sql(system_id, concept), |r| {
                    (
                        r.int(0),
                        NdcDetails {
                            type_name: r.text(1),
                            dose_form: r.text(2),
                            route: r.text(3),
                            company: r.text(4),
                            generics: r.text(5),
                            properties: Vec::new(),
                        },
                    )
                })?
                .pop();
                NdcAnswer::Details(match head {
                    None => None,
                    Some((product_key, mut d)) => {
                        d.properties = rows(
                            conn,
                            &properties_sql(system_id, concept, product_key),
                            |r| (r.int(0) == 1, r.text(1), r.text(2)),
                        )?;
                        Some(d)
                    }
                })
            }
            NdcQuery::Count { system_id, spec } => NdcAnswer::Count(count(conn, system_id, spec)?),
            NdcQuery::Page {
                system_id,
                spec,
                offset,
                count: n,
            } => {
                let products = if spec.products {
                    count_part(conn, system_id, spec, false)?
                } else {
                    0
                };
                let code11 = spec.form == Some(super::super::PackageForm::ElevenDigit);
                let mut out = Vec::new();
                for (sql, package) in page_sqls(system_id, spec, products, *offset, *n) {
                    out.extend(rows(conn, &sql, |r| {
                        if package {
                            package_concept(r, code11)
                        } else {
                            product_concept(r)
                        }
                    })?);
                }
                NdcAnswer::Page(out)
            }
        })
    }

    fn count_part(
        conn: &Connection,
        system_id: &str,
        spec: &FilterSpec,
        package: bool,
    ) -> Result<u64, HtsError> {
        let sql = filtered(system_id, spec, package, "COUNT(*)");
        Ok(rows(conn, &sql, |r| r.int(0))?.pop().unwrap_or(0).max(0) as u64)
    }

    fn count(conn: &Connection, system_id: &str, spec: &FilterSpec) -> Result<u64, HtsError> {
        let mut n = 0;
        if spec.products {
            n += count_part(conn, system_id, spec, false)?;
        }
        if spec.packages {
            n += count_part(conn, system_id, spec, true)?;
        }
        Ok(n)
    }

    /// Replace the NDC tables of `url|version` (the CodeSystem row must
    /// exist); returns the rows written.
    pub fn write(
        conn: &mut Connection,
        url: &str,
        version: Option<&str>,
        data: &NdcTables,
    ) -> Result<u64, HtsError> {
        // The properties' key is all SQLite needs to keep them by.
        let schema = SCHEMA.replace(
            "PRIMARY KEY (system_id, is_package, nkey, seq)\n);",
            "PRIMARY KEY (system_id, is_package, nkey, seq)\n) WITHOUT ROWID;",
        );
        conn.execute_batch(&schema).map_err(err)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(err)?;
        let system_id: Option<String> = tx
            .query_row(
                "SELECT id FROM code_systems WHERE url = ?1 AND COALESCE(version, '') = COALESCE(?2, '')",
                params![url, version],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let Some(system_id) = system_id else {
            return Err(HtsError::NotFound(format!(
                "CodeSystem {url}|{} is not imported; cannot store its NDC tables",
                version.unwrap_or("")
            )));
        };
        for t in ["ndc_properties", "ndc_packages", "ndc_products"] {
            tx.execute(
                &format!("DELETE FROM {t} WHERE system_id = ?1"),
                [&system_id],
            )
            .map_err(err)?;
        }
        let mut n = 0u64;
        {
            let mut st = tx
                .prepare(
                    "INSERT INTO ndc_products (system_id, nkey, code, active, type_name, trade_name, \
                     suffix, dose_form, route, category, company, generics) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )
                .map_err(err)?;
            for p in &data.products {
                st.execute(params![
                    system_id,
                    p.key,
                    p.code,
                    i64::from(p.active),
                    p.type_name,
                    p.trade_name,
                    p.suffix,
                    p.dose_form,
                    p.route,
                    p.category,
                    p.company,
                    p.generics
                ])
                .map_err(err)?;
                n += 1;
            }
            let mut st = tx
                .prepare(
                    "INSERT INTO ndc_packages (system_id, nkey, product_key, code, code11, owns11, \
                     active, description) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )
                .map_err(err)?;
            for p in &data.packages {
                st.execute(params![
                    system_id,
                    p.key,
                    p.product_key,
                    p.code,
                    p.code11,
                    i64::from(p.owns_code11),
                    i64::from(p.active),
                    p.description
                ])
                .map_err(err)?;
                n += 1;
            }
            let mut st = tx
                .prepare(
                    "INSERT INTO ndc_properties (system_id, is_package, nkey, seq, name, value) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(err)?;
            for (seq, p) in data.properties.iter().enumerate() {
                st.execute(params![
                    system_id,
                    i64::from(p.is_package),
                    p.key,
                    seq as i64,
                    p.name,
                    p.value
                ])
                .map_err(err)?;
                n += 1;
            }
        }
        tx.commit().map_err(err)?;
        Ok(n)
    }
}

// ── PostgreSQL ──────────────────────────────────────────────────────────────

#[cfg(feature = "postgres")]
pub mod pg {
    use super::*;
    use tokio_postgres::Client;
    use tokio_postgres::types::ToSql;

    fn err(e: tokio_postgres::Error) -> HtsError {
        HtsError::StorageError(crate::backends::postgres::error_chain(&e))
    }

    impl RowGet for tokio_postgres::Row {
        fn text(&self, i: usize) -> String {
            self.try_get::<_, Option<String>>(i)
                .ok()
                .flatten()
                .unwrap_or_default()
        }
        fn int(&self, i: usize) -> i64 {
            self.try_get::<_, i64>(i)
                .or_else(|_| self.try_get::<_, i32>(i).map(i64::from))
                .unwrap_or(0)
        }
    }

    async fn rows<T>(
        client: &Client,
        sql: &Sql,
        f: impl Fn(&tokio_postgres::Row) -> T,
    ) -> Result<Vec<T>, HtsError> {
        let args: Vec<Box<dyn ToSql + Sync + Send>> = sql
            .args
            .iter()
            .map(|a| -> Box<dyn ToSql + Sync + Send> {
                match a {
                    Arg::Text(s) => Box::new(s.clone()),
                    Arg::Int(n) => Box::new(*n),
                }
            })
            .collect();
        let refs: Vec<&(dyn ToSql + Sync)> = args
            .iter()
            .map(|b| b.as_ref() as &(dyn ToSql + Sync))
            .collect();
        let rs = client
            .query(sql.pg_text().as_str(), &refs)
            .await
            .map_err(err)?;
        Ok(rs.iter().map(f).collect())
    }

    async fn has_tables(client: &Client) -> Result<bool, HtsError> {
        let row = client
            .query_one(
                "SELECT to_regclass(format('%I.%I', current_schema(), 'ndc_properties')) IS NOT NULL",
                &[],
            )
            .await
            .map_err(err)?;
        Ok(row.get::<_, bool>(0))
    }

    async fn count_part(
        client: &Client,
        system_id: &str,
        spec: &FilterSpec,
        package: bool,
    ) -> Result<u64, HtsError> {
        let sql = filtered(system_id, spec, package, "COUNT(*)");
        Ok(rows(client, &sql, |r| r.int(0))
            .await?
            .pop()
            .unwrap_or(0)
            .max(0) as u64)
    }

    /// Answer a read.
    pub async fn query(client: &Client, q: &NdcQuery) -> Result<NdcAnswer, HtsError> {
        if !has_tables(client).await? {
            return Ok(NdcAnswer::NoStore);
        }
        Ok(match q {
            NdcQuery::System { version } => {
                let sql = system_sql(version.as_deref());
                NdcAnswer::System(
                    rows(client, &sql, |r| NdcSystem {
                        system_id: r.text(0),
                        version: r.text(1),
                    })
                    .await?
                    .pop(),
                )
            }
            NdcQuery::Locate { system_id, code } => {
                let mut found = None;
                for (sql, package, code11) in locate_sqls(system_id, code) {
                    let hit = rows(client, &sql, |r| {
                        let mut c = if package {
                            package_concept(r, code11)
                        } else {
                            product_concept(r)
                        };
                        c.code = code.clone();
                        c
                    })
                    .await?
                    .pop();
                    if hit.is_some() {
                        found = hit;
                        break;
                    }
                }
                NdcAnswer::Concept(found)
            }
            NdcQuery::Details { system_id, concept } => {
                let head = rows(client, &details_sql(system_id, concept), |r| {
                    (
                        r.int(0),
                        NdcDetails {
                            type_name: r.text(1),
                            dose_form: r.text(2),
                            route: r.text(3),
                            company: r.text(4),
                            generics: r.text(5),
                            properties: Vec::new(),
                        },
                    )
                })
                .await?
                .pop();
                NdcAnswer::Details(match head {
                    None => None,
                    Some((product_key, mut d)) => {
                        d.properties = rows(
                            client,
                            &properties_sql(system_id, concept, product_key),
                            |r| (r.int(0) == 1, r.text(1), r.text(2)),
                        )
                        .await?;
                        Some(d)
                    }
                })
            }
            NdcQuery::Count { system_id, spec } => {
                let mut n = 0;
                if spec.products {
                    n += count_part(client, system_id, spec, false).await?;
                }
                if spec.packages {
                    n += count_part(client, system_id, spec, true).await?;
                }
                NdcAnswer::Count(n)
            }
            NdcQuery::Page {
                system_id,
                spec,
                offset,
                count: n,
            } => {
                let products = if spec.products {
                    count_part(client, system_id, spec, false).await?
                } else {
                    0
                };
                let code11 = spec.form == Some(super::super::PackageForm::ElevenDigit);
                let mut out = Vec::new();
                for (sql, package) in page_sqls(system_id, spec, products, *offset, *n) {
                    out.extend(
                        rows(client, &sql, |r| {
                            if package {
                                package_concept(r, code11)
                            } else {
                                product_concept(r)
                            }
                        })
                        .await?,
                    );
                }
                NdcAnswer::Page(out)
            }
        })
    }

    /// Replace the NDC tables of `url|version` (the CodeSystem row must
    /// exist); returns the rows written.
    pub async fn write(
        client: &mut Client,
        url: &str,
        version: Option<&str>,
        data: &NdcTables,
    ) -> Result<u64, HtsError> {
        client.batch_execute(SCHEMA).await.map_err(err)?;
        let tx = client.transaction().await.map_err(err)?;
        let system_id: Option<String> = tx
            .query_opt(
                "SELECT id FROM code_systems WHERE url = $1 AND COALESCE(version, '') = COALESCE($2, '')",
                &[&url, &version],
            )
            .await
            .map_err(err)?
            .map(|r| r.get(0));
        let Some(system_id) = system_id else {
            return Err(HtsError::NotFound(format!(
                "CodeSystem {url}|{} is not imported; cannot store its NDC tables",
                version.unwrap_or("")
            )));
        };
        for t in ["ndc_properties", "ndc_packages", "ndc_products"] {
            tx.execute(
                &format!("DELETE FROM {t} WHERE system_id = $1"),
                &[&system_id],
            )
            .await
            .map_err(err)?;
        }
        let mut n = 0u64;
        for chunk in data.products.chunks(20_000) {
            let key: Vec<i64> = chunk.iter().map(|p| p.key).collect();
            let code: Vec<&str> = chunk.iter().map(|p| p.code.as_str()).collect();
            let active: Vec<i64> = chunk.iter().map(|p| i64::from(p.active)).collect();
            let ty: Vec<&str> = chunk.iter().map(|p| p.type_name.as_str()).collect();
            let trade: Vec<&str> = chunk.iter().map(|p| p.trade_name.as_str()).collect();
            let suffix: Vec<&str> = chunk.iter().map(|p| p.suffix.as_str()).collect();
            let form: Vec<&str> = chunk.iter().map(|p| p.dose_form.as_str()).collect();
            let route: Vec<&str> = chunk.iter().map(|p| p.route.as_str()).collect();
            let cat: Vec<&str> = chunk.iter().map(|p| p.category.as_str()).collect();
            let company: Vec<&str> = chunk.iter().map(|p| p.company.as_str()).collect();
            let generics: Vec<&str> = chunk.iter().map(|p| p.generics.as_str()).collect();
            n += tx
                .execute(
                    "INSERT INTO ndc_products (system_id, nkey, code, active, type_name, trade_name, \
                     suffix, dose_form, route, category, company, generics) \
                     SELECT $1, * FROM UNNEST($2::int8[], $3::text[], $4::int8[], $5::text[], \
                     $6::text[], $7::text[], $8::text[], $9::text[], $10::text[], $11::text[], $12::text[])",
                    &[
                        &system_id, &key, &code, &active, &ty, &trade, &suffix, &form, &route,
                        &cat, &company, &generics,
                    ],
                )
                .await
                .map_err(err)?;
        }
        for chunk in data.packages.chunks(20_000) {
            let key: Vec<i64> = chunk.iter().map(|p| p.key).collect();
            let product: Vec<i64> = chunk.iter().map(|p| p.product_key).collect();
            let code: Vec<&str> = chunk.iter().map(|p| p.code.as_str()).collect();
            let code11: Vec<&str> = chunk.iter().map(|p| p.code11.as_str()).collect();
            let owns: Vec<i64> = chunk.iter().map(|p| i64::from(p.owns_code11)).collect();
            let active: Vec<i64> = chunk.iter().map(|p| i64::from(p.active)).collect();
            let desc: Vec<&str> = chunk.iter().map(|p| p.description.as_str()).collect();
            n += tx
                .execute(
                    "INSERT INTO ndc_packages (system_id, nkey, product_key, code, code11, owns11, \
                     active, description) SELECT $1, * FROM UNNEST($2::int8[], $3::int8[], \
                     $4::text[], $5::text[], $6::int8[], $7::int8[], $8::text[])",
                    &[
                        &system_id, &key, &product, &code, &code11, &owns, &active, &desc,
                    ],
                )
                .await
                .map_err(err)?;
        }
        for (i, chunk) in data.properties.chunks(50_000).enumerate() {
            let base = (i * 50_000) as i64;
            let pkg: Vec<i64> = chunk.iter().map(|p| i64::from(p.is_package)).collect();
            let key: Vec<i64> = chunk.iter().map(|p| p.key).collect();
            let seq: Vec<i64> = (0..chunk.len() as i64).map(|j| base + j).collect();
            let name: Vec<&str> = chunk.iter().map(|p| p.name.as_str()).collect();
            let value: Vec<&str> = chunk.iter().map(|p| p.value.as_str()).collect();
            n += tx
                .execute(
                    "INSERT INTO ndc_properties (system_id, is_package, nkey, seq, name, value) \
                     SELECT $1, * FROM UNNEST($2::int8[], $3::int8[], $4::int8[], $5::text[], $6::text[])",
                    &[&system_id, &pkg, &key, &seq, &name, &value],
                )
                .await
                .map_err(err)?;
        }
        tx.commit().await.map_err(err)?;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_spans_products_then_packages() {
        let spec = FilterSpec::all();
        let parts = page_sqls("s", &spec, 10, 8, 5);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].0.text.ends_with("LIMIT 5 OFFSET 8"));
        assert!(parts[1].0.text.ends_with("LIMIT 3 OFFSET 0"));
        let parts = page_sqls("s", &spec, 10, 12, 5);
        assert_eq!(parts.len(), 1);
        assert!(parts[0].1);
        assert!(parts[0].0.text.ends_with("LIMIT 5 OFFSET 2"));
    }

    #[test]
    fn like_patterns_are_escaped() {
        assert_eq!(like_escape("10%_a\\"), "10\\%\\_a\\\\");
    }
}
