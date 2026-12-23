//! Storage backend implementations for the Helios Terminology Server.
//!
//! Each sub-module provides a concrete implementation of [`TerminologyBackend`]
//! gated by the corresponding feature flag.
//!
//! | Module     | Feature    | Type                          |
//! |------------|------------|-------------------------------|
//! | `sqlite`   | `sqlite`   | `SqliteTerminologyBackend`    |
//! | `postgres` | `postgres` | `PostgresTerminologyBackend`  |
//!
//! [`TerminologyBackend`]: crate::traits::TerminologyBackend

use std::borrow::Cow;
use std::sync::LazyLock;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) mod closure;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) mod expansion_cache;
pub(crate) mod grouped;
mod hierarchy;
pub(crate) mod resource_memo;

#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) mod filters;
pub(crate) mod known_props;

#[cfg(feature = "sqlite")]
pub mod sqlite;

#[cfg(feature = "sqlite")]
pub use sqlite::SqliteTerminologyBackend;

#[cfg(feature = "postgres")]
pub mod postgres;

#[cfg(feature = "postgres")]
pub use postgres::PostgresTerminologyBackend;

/// The exact-match conditions of a resource search, for the columns the
/// query names only.
///
/// A fixed `(?1 IS NULL OR url = ?1) AND …` covers every combination with one
/// statement, but SQLite plans a statement once, without the bound values:
/// it cannot tell that `?1` is set, scans the whole table and sorts it, and
/// `idx_<table>_url` goes unused. A `url = ?1` it can serve from the index.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) struct ExactFilter {
    /// `url = ?1 AND version = ?2`, or `1 = 1` when no column is named.
    pub(crate) sql: String,
    /// The values to bind, in placeholder order.
    pub(crate) values: Vec<String>,
    marker: char,
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl ExactFilter {
    /// Conditions over `columns` (`(column, value)`; a `None` value adds no
    /// condition), with placeholders `<marker>1`, `<marker>2`, … (`?` for
    /// SQLite, `$` for PostgreSQL).
    pub(crate) fn new(marker: char, columns: &[(&str, Option<&str>)]) -> Self {
        let mut conditions = Vec::new();
        let mut values = Vec::new();
        for (column, value) in columns {
            if let Some(value) = value {
                values.push((*value).to_string());
                conditions.push(format!("{column} = {marker}{}", values.len()));
            }
        }
        let sql = if conditions.is_empty() {
            "1 = 1".to_string()
        } else {
            conditions.join(" AND ")
        };
        Self {
            sql,
            values,
            marker,
        }
    }

    /// The `url` / `version` / `status` conditions of `query`.
    pub(crate) fn url_version_status(
        marker: char,
        query: &crate::types::ResourceSearchQuery,
    ) -> Self {
        Self::new(
            marker,
            &[
                ("url", query.url.as_deref()),
                ("version", query.version.as_deref()),
                ("status", query.status.as_deref()),
            ],
        )
    }

    /// The conditions of `query` on every exact-match column.
    pub(crate) fn all_columns(marker: char, query: &crate::types::ResourceSearchQuery) -> Self {
        Self::new(
            marker,
            &[
                ("url", query.url.as_deref()),
                ("version", query.version.as_deref()),
                ("name", query.name.as_deref()),
                ("title", query.title.as_deref()),
                ("status", query.status.as_deref()),
            ],
        )
    }

    /// The placeholder of the `n`-th parameter after the values (from 1):
    /// `LIMIT` and `OFFSET` follow the conditions.
    pub(crate) fn placeholder_after(&self, n: usize) -> String {
        format!("{}{}", self.marker, self.values.len() + n)
    }
}

/// Stored CodeSystem, ValueSet and ConceptMap rows that no import has ranked.
///
/// A row keeps `authority_rank = NULL` when it was written before the column
/// existed and nothing has imported it since. The import check reads NULL as
/// [`AUTHORITY_UNKNOWN`](crate::import::bundle_parser::AUTHORITY_UNKNOWN), so
/// an unattributed import of the same canonical URL can replace such a row
/// even when the package that supplied it owns that URL. Importing the owning
/// package again ranks the row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnrankedContent {
    /// Unranked `code_systems` rows.
    pub code_systems: i64,
    /// Unranked `value_sets` rows.
    pub value_sets: i64,
    /// Unranked `concept_maps` rows.
    pub concept_maps: i64,
    /// Up to [`UnrankedContent::SAMPLE_LIMIT`] distinct canonical URLs of
    /// unranked rows, in ascending order.
    pub sample_urls: Vec<String>,
}

impl UnrankedContent {
    /// Most canonical URLs reported in [`UnrankedContent::sample_urls`].
    pub const SAMPLE_LIMIT: usize = 20;

    /// Number of unranked rows across the three resource tables.
    pub fn total(&self) -> i64 {
        self.code_systems + self.value_sets + self.concept_maps
    }

    /// Whether every stored row has a rank.
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }

    /// Log a warning that names the unranked content and how to rank it.
    /// Returns whether a warning was logged; nothing is logged when every row
    /// is ranked.
    pub fn warn_if_any(&self) -> bool {
        if self.is_empty() {
            return false;
        }
        tracing::warn!(
            code_systems = self.code_systems,
            value_sets = self.value_sets,
            concept_maps = self.concept_maps,
            sample_urls = ?self.sample_urls,
            "Terminology content stored before import ownership was recorded has no \
             authority rank, so an unattributed import of the same canonical URL can \
             replace it. Import the package or bundle that supplied it again \
             (`hts import <file>`) to rank it"
        );
        true
    }
}

/// Counts the unranked rows of each resource table, in the column order
/// `code_systems`, `value_sets`, `concept_maps`. Valid on both backends.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) const UNRANKED_COUNTS_SQL: &str = "SELECT \
     (SELECT COUNT(*) FROM code_systems WHERE authority_rank IS NULL), \
     (SELECT COUNT(*) FROM value_sets WHERE authority_rank IS NULL), \
     (SELECT COUNT(*) FROM concept_maps WHERE authority_rank IS NULL)";

/// Selects the distinct canonical URLs of unranked rows in ascending order,
/// at most [`UnrankedContent::SAMPLE_LIMIT`]. Valid on both backends.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) const UNRANKED_SAMPLE_SQL: &str = "SELECT url FROM ( \
     SELECT url FROM code_systems WHERE authority_rank IS NULL \
     UNION SELECT url FROM value_sets WHERE authority_rank IS NULL \
     UNION SELECT url FROM concept_maps WHERE authority_rank IS NULL \
     ) AS unranked ORDER BY url LIMIT 20";

/// Largest key, in bytes, a backend response cache stores.
///
/// The keys are built from request parameters whose length the caller
/// chooses, and the caches bound their entries by count only. With this cap a
/// cache of `n` entries holds at most `n` times this many key bytes. Real
/// keys (canonical URLs, codes, versions, a property list) are far shorter.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) const BACKEND_CACHE_MAX_KEY_BYTES: usize = 4 * 1024;

/// The heap bytes a cache key holds, for [`cache_key_fits`].
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) trait CacheKeyBytes {
    fn key_bytes(&self) -> usize;
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for String {
    fn key_bytes(&self) -> usize {
        self.len()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for &str {
    fn key_bytes(&self) -> usize {
        self.len()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for u8 {
    fn key_bytes(&self) -> usize {
        0
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl<T: CacheKeyBytes> CacheKeyBytes for Option<T> {
    fn key_bytes(&self) -> usize {
        self.as_ref().map_or(0, CacheKeyBytes::key_bytes)
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl<A: CacheKeyBytes, B: CacheKeyBytes> CacheKeyBytes for (A, B) {
    fn key_bytes(&self) -> usize {
        self.0.key_bytes() + self.1.key_bytes()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl<A: CacheKeyBytes, B: CacheKeyBytes, C: CacheKeyBytes> CacheKeyBytes for (A, B, C) {
    fn key_bytes(&self) -> usize {
        self.0.key_bytes() + self.1.key_bytes() + self.2.key_bytes()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl<A: CacheKeyBytes, B: CacheKeyBytes, C: CacheKeyBytes, D: CacheKeyBytes> CacheKeyBytes
    for (A, B, C, D)
{
    fn key_bytes(&self) -> usize {
        self.0.key_bytes() + self.1.key_bytes() + self.2.key_bytes() + self.3.key_bytes()
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for bool {
    fn key_bytes(&self) -> usize {
        1
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for u32 {
    fn key_bytes(&self) -> usize {
        4
    }
}

#[cfg(any(feature = "sqlite", feature = "postgres"))]
impl CacheKeyBytes for usize {
    fn key_bytes(&self) -> usize {
        std::mem::size_of::<usize>()
    }
}

#[cfg(test)]
impl CacheKeyBytes for i32 {
    fn key_bytes(&self) -> usize {
        std::mem::size_of::<i32>()
    }
}

/// Whether a backend response cache may store `key`: it is no larger than
/// [`BACKEND_CACHE_MAX_KEY_BYTES`].
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(crate) fn cache_key_fits<K: CacheKeyBytes>(key: &K) -> bool {
    key.key_bytes() <= BACKEND_CACHE_MAX_KEY_BYTES
}

/// Precedence among `code_systems` rows sharing one canonical URL.
///
/// This is the single definition of "which row wins when the caller did not pin
/// a version". Both backends embed it verbatim, so SQLite and Postgres cannot
/// drift apart. It assumes the candidate table is named/aliased `code_systems`.
///
/// Tiers, in order:
///
/// 1. **`content`** — a usable definition beats a `fragment`/`example`, which
///    beats a `not-present` stub, which beats a supplement published under the
///    URL of the code system it supplements. Load-bearing: VSAC and the FHIR core packages
///    ship empty `not-present` stubs for SNOMED/LOINC whose `version` string
///    (`"current"`) text-sorts *above* a real edition (`"20260501"`), so this
///    tier is the only thing keeping `version=current` resolving to the real
///    import. See `docs/ig-publisher-compatibility.md`.
/// 2. **has concepts** — a populated row beats an empty one, for the same reason.
/// 3. **`current_pin`** — a version an operator explicitly marked "current"
///    through the admin API beats every other populated row. It sits below
///    tiers 1–2 so pinning an empty stub cannot hide the real edition, and
///    above provenance and version order because it is an explicit decision.
///    Unpinned (the default), the semantic newest version wins as before.
/// 4. **`authority_rank`** — the original beats a re-published copy. This is the
///    tier that fixes the `terminology.hl7.org` collisions: `hl7.fhir.r4.core`
///    re-ships 746 THO CodeSystems stamped with the *FHIR release* version
///    (`4.0.1`), which outsorts the code system's own version (`1.0.0`) under any
///    ordering — lexicographic or semver — even though the copy is truncated.
///    Provenance is the only thing that separates those rows; nothing intrinsic
///    to them does. `NULL` (a row imported before the column existed) coalesces
///    to 0, so an un-re-imported database keeps its previous behaviour.
/// 5. **`version`** — highest version string wins, as before.
/// 6. **`id`** — a stable, deterministic final tiebreak.
///
/// Tier 4 sits *below* 1 and 2 deliberately: if a package that owns a canonical
/// ships only an empty stub of it while some other package ships a populated
/// copy, the populated row should still win — being authoritative is worthless
/// if the row has no concepts to validate against.
///
/// `alias` is how the `code_systems` table is named in the enclosing query
/// (`"code_systems"` when unaliased, or e.g. `"s"` / `"cs"`).
///
/// Every query that has to choose one row for a canonical URL must order by
/// this. When they disagree, the server becomes internally incoherent — e.g.
/// `$validate-code` resolving against the authoritative row while `$lookup`
/// reads `resource_json` from the truncated copy. That incoherence is what
/// let this bug class persist.
pub(crate) fn cs_precedence_order_by(alias: &str) -> Cow<'static, str> {
    // This clause is spliced into a `format!`-built SQL string at ~40 hot-path
    // resolver call sites, once (or more) per request. Only three aliases are
    // ever passed (`"code_systems"`, `"s"`, `"value_sets"` is vs-only), so cache
    // their rendered form and rebuild only for an unexpected alias. The cached
    // value is produced by the same `build_cs_precedence_order_by` as the
    // fallback, so the SQL text is identical whichever branch is taken.
    match alias {
        "code_systems" => Cow::Borrowed(CS_ORDER_BY_CODE_SYSTEMS.as_str()),
        "s" => Cow::Borrowed(CS_ORDER_BY_S.as_str()),
        other => Cow::Owned(build_cs_precedence_order_by(other)),
    }
}

fn build_cs_precedence_order_by(alias: &str) -> String {
    format!(
        "(CASE COALESCE({alias}.content, 'complete') \
              WHEN 'complete'    THEN 0 \
              WHEN 'fragment'    THEN 1 \
              WHEN 'example'     THEN 1 \
              WHEN 'not-present' THEN 2 \
              WHEN 'supplement'  THEN 3 \
              ELSE 1 END), \
         (CASE WHEN EXISTS \
             (SELECT 1 FROM concepts hc WHERE hc.system_id = {alias}.id) \
             THEN 0 ELSE 1 END), \
         (CASE WHEN {alias}.current_pin = 1 THEN 0 ELSE 1 END), \
         COALESCE({alias}.authority_rank, 0), \
         COALESCE({alias}.version_sort, {alias}.version, '') DESC, \
         {alias}.id",
    )
}

static CS_ORDER_BY_CODE_SYSTEMS: LazyLock<String> =
    LazyLock::new(|| build_cs_precedence_order_by("code_systems"));
static CS_ORDER_BY_S: LazyLock<String> = LazyLock::new(|| build_cs_precedence_order_by("s"));

/// `ORDER BY` for a resource search (`GET /CodeSystem?url=…`, and every
/// operation that resolves "the" CodeSystem, ValueSet or ConceptMap for a URL
/// with `search(url, count: 1)`).
///
/// A search restricted to one canonical URL without a version — `url`, or
/// CodeSystem `system` (its alias), whatever other parameters (`name`,
/// `title`, `status`, `_id`, …) narrow it further — lists the rows in
/// [`cs_precedence_order_by`] / [`vs_precedence_order_by`] /
/// [`cm_precedence_order_by`] order, so its first hit is the row every other
/// versionless resolver picks. Before, it listed them by `created_at`: with
/// the THO `v3-loinc` stub (`content=not-present`, version `3.1.0`) imported
/// before the real LOINC 2.83, `$expand` expanded 2.83 but reported
/// `used-codesystem = http://loinc.org|3.1.0` from the stub. Other searches
/// span several canonicals and keep insertion order. Both orders are total
/// (they end in a unique column), so paging stays stable.
pub(crate) fn search_order_by(
    table: &str,
    query: &crate::types::ResourceSearchQuery,
) -> Cow<'static, str> {
    if let Some(sort) = query.sort {
        return Cow::Owned(explicit_sort_order_by(table, sort));
    }
    let single_canonical =
        (query.url.is_some() || query.system.is_some()) && query.version.is_none();
    match (table, single_canonical) {
        ("code_systems", true) => cs_precedence_order_by("code_systems"),
        ("value_sets", true) => vs_precedence_order_by("value_sets"),
        ("concept_maps", true) => cm_precedence_order_by("concept_maps"),
        _ => Cow::Borrowed("created_at, id"),
    }
}

/// `ORDER BY` for an explicit `_sort`. Text columns sort case-insensitively
/// with empty values last in either direction (a nameless row is not "before
/// A"), and every order ends in `id` so paging stays stable. Valid in both
/// SQLite and PostgreSQL.
fn explicit_sort_order_by(table: &str, sort: crate::types::SearchSort) -> String {
    use crate::types::SearchSortField as F;
    let column = match sort.field {
        F::Name => "name",
        F::Title => "title",
        F::Url => "url",
        F::Version => "version",
        F::Status => "status",
        // `concept_maps` has no `updated_at`; its rows are written once.
        F::LastUpdated if table == "concept_maps" => "created_at",
        F::LastUpdated => "updated_at",
    };
    let dir = if sort.descending { "DESC" } else { "ASC" };
    if sort.field == F::LastUpdated {
        format!("{column} {dir}, id {dir}")
    } else {
        format!(
            "(CASE WHEN {column} IS NULL OR {column} = '' THEN 1 ELSE 0 END), \
             LOWER({column}) {dir}, {column} {dir}, id"
        )
    }
}

/// Precedence among `value_sets` rows sharing one canonical URL.
///
/// The ValueSet analogue of [`cs_precedence_order_by`]. `value_sets` has no
/// `content` column and no concept rows, so only the provenance and version
/// tiers apply: original beats re-published copy, then highest version, then a
/// stable `id`.
///
/// This matters for the same reason: `hl7.fhir.r4.core` re-ships 603 THO
/// ValueSets under canonical URLs it does not own.
pub(crate) fn vs_precedence_order_by(alias: &str) -> Cow<'static, str> {
    // Only `"value_sets"` is ever passed; cache it and rebuild for any other.
    // Same builder feeds cache and fallback, so the SQL text is identical.
    match alias {
        "value_sets" => Cow::Borrowed(VS_ORDER_BY_VALUE_SETS.as_str()),
        other => Cow::Owned(build_vs_precedence_order_by(other)),
    }
}

fn build_vs_precedence_order_by(alias: &str) -> String {
    format!(
        "COALESCE({alias}.authority_rank, 0), \
         COALESCE({alias}.version_sort, {alias}.version, '') DESC, \
         {alias}.id",
    )
}

static VS_ORDER_BY_VALUE_SETS: LazyLock<String> =
    LazyLock::new(|| build_vs_precedence_order_by("value_sets"));

/// Precedence among `concept_maps` rows sharing one canonical URL: the
/// highest version (semantic order, [`crate::version_order`]), then a stable
/// `id`. The ConceptMap analogue of [`vs_precedence_order_by`]; ConceptMaps
/// carry no provenance rank.
///
/// Every place that picks "the" ConceptMap for a URL without a version — a
/// versionless `GET /ConceptMap?url=…`, `$translate` with `url` (or without,
/// per map) — orders by this.
pub(crate) fn cm_precedence_order_by(alias: &str) -> Cow<'static, str> {
    match alias {
        "concept_maps" => Cow::Borrowed(CM_ORDER_BY_CONCEPT_MAPS.as_str()),
        other => Cow::Owned(build_cm_precedence_order_by(other)),
    }
}

fn build_cm_precedence_order_by(alias: &str) -> String {
    format!("COALESCE({alias}.version_sort, {alias}.version, '') DESC, {alias}.id")
}

static CM_ORDER_BY_CONCEPT_MAPS: LazyLock<String> =
    LazyLock::new(|| build_cm_precedence_order_by("concept_maps"));

/// `expansion.contains` entries built straight from `compose.include.concept[]`
/// (code + embedded display), skipping codes already in `skip`.
/// Extension HTS puts on the includes it derives from a stored `expansion`
/// (a ValueSet published without `compose`, see
/// `import::bundle_parser::compose_from_expansion`). Such an include lists
/// the ValueSet's members as published: its codes are kept as listed even
/// when the loaded CodeSystem (another edition or version) lacks them.
pub const STORED_EXPANSION_INCLUDE_EXT: &str =
    "http://helios-software.com/fhir/StructureDefinition/hts-include-from-stored-expansion";

/// Whether `include` was derived from a stored expansion (see
/// [`STORED_EXPANSION_INCLUDE_EXT`]).
pub(crate) fn include_is_stored_expansion(include: &serde_json::Value) -> bool {
    include["extension"].as_array().is_some_and(|exts| {
        exts.iter()
            .any(|e| e["url"].as_str() == Some(STORED_EXPANSION_INCLUDE_EXT))
    })
}

pub(crate) fn enumerated_from_compose(
    system_url: &str,
    version: Option<&str>,
    explicit_codes: &[serde_json::Value],
    skip: &std::collections::HashSet<String>,
) -> Vec<crate::types::ExpansionContains> {
    let mut out = Vec::new();
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for entry in explicit_codes {
        let Some(code) = entry["code"].as_str() else {
            continue;
        };
        if skip.contains(code) || !seen.insert(code) {
            continue;
        }
        out.push(crate::types::ExpansionContains {
            system: system_url.to_owned(),
            version: version.map(str::to_owned),
            code: code.to_owned(),
            display: entry["display"].as_str().map(str::to_owned),
            is_abstract: None,
            inactive: None,
            designations: vec![],
            properties: vec![],
            extensions: vec![],
            contains: vec![],
        });
    }
    out
}

/// Enumerated UCUM codes (`compose.include.concept[]` over
/// `http://unitsofmeasure.org`) the stored UCUM code system does not list but
/// the UCUM grammar accepts, as `expansion.contains` entries.
///
/// The stored UCUM content (`ucum-essence`, imported by the bootstrap as a
/// `complete` code system) holds atoms only — prefixes, base units and named
/// units — so `mm[Hg]`, `kg`, `cm` or `/min` never match a concept row. UCUM
/// is a grammar system: a well-formed expression is a member of the code
/// system whether or not a row exists for it. Without this, value sets such as
/// `ucum-vitals-common` lose most of their codes as soon as a UCUM code system
/// is stored (and US Core vital-sign examples fail validation). Non-UCUM
/// systems and malformed units return nothing (IG `simple-expand-enum-bad`
/// still drops unknown codes of enumerating code systems).
pub(crate) fn ucum_grammar_from_compose(
    system_url: &str,
    version: Option<&str>,
    explicit_codes: &[serde_json::Value],
    skip: &std::collections::HashSet<String>,
) -> Vec<crate::types::ExpansionContains> {
    if !crate::ucum_validate::is_ucum_url(system_url) {
        return Vec::new();
    }
    let valid: Vec<serde_json::Value> = explicit_codes
        .iter()
        .filter(|e| {
            e["code"]
                .as_str()
                .is_some_and(crate::ucum_validate::is_valid_ucum_code)
        })
        .cloned()
        .collect();
    let mut out = enumerated_from_compose(system_url, version, &valid, skip);
    for c in &mut out {
        if c.display.is_none() {
            c.display = Some(c.code.clone());
        }
    }
    out
}

/// VSAC's compose filters carry the real operator in a modifier extension:
/// `{"op": "is-a", "value": "2133-7", "modifierExtension": [{"url":
/// "vsacOpModifier", "valueString": "childOf"}]}` means *child-of*
/// (VSAC/US Core `detailed-ethnicity` excludes the two OMB categories this
/// way). Read as plain `is-a`, that exclude removed every ethnicity code.
/// Rewrites `op` for the modifiers VSAC uses; leaves other filters alone.
pub(crate) fn apply_vsac_op_modifier(filter: &mut serde_json::Value) {
    let modifier = filter
        .get("modifierExtension")
        .and_then(|m| m.as_array())
        .and_then(|exts| {
            exts.iter().find_map(|e| {
                (e.get("url").and_then(|u| u.as_str()) == Some("vsacOpModifier"))
                    .then(|| e.get("valueString").and_then(|v| v.as_str()))
                    .flatten()
            })
        });
    let op = match modifier {
        Some("childOf") => "child-of",
        Some("descendantOf") => "descendent-of",
        _ => return,
    };
    filter["op"] = serde_json::Value::String(op.to_string());
}

/// The canonicals a ValueSet compose names directly: code system urls
/// (`include/exclude.system`) and value set urls (`include/exclude.valueSet`,
/// version suffix dropped). Feeds the `value_set_dependencies` table.
pub(crate) fn compose_dependencies(compose: &serde_json::Value) -> (Vec<String>, Vec<String>) {
    let mut systems = Vec::new();
    let mut value_sets = Vec::new();
    for key in ["include", "exclude"] {
        for inc in compose
            .get(key)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            if let Some(s) = inc.get("system").and_then(|v| v.as_str())
                && !systems.iter().any(|x| x == s)
            {
                systems.push(s.to_string());
            }
            for vs in inc
                .get("valueSet")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
            {
                let url = vs.split('|').next().unwrap_or(vs).to_string();
                if !value_sets.contains(&url) {
                    value_sets.push(url);
                }
            }
        }
    }
    (systems, value_sets)
}

/// Every canonical a compose depends on, following `valueSet` references
/// through `lookup` (value set url → its stored composes, any version) to
/// depth 4.
pub(crate) fn transitive_dependencies(
    compose: &serde_json::Value,
    mut lookup: impl FnMut(&str) -> Vec<serde_json::Value>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut frontier = vec![compose.clone()];
    for _depth in 0..5 {
        let mut next = Vec::new();
        for c in &frontier {
            let (systems, value_sets) = compose_dependencies(c);
            for s in systems {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            for vs in value_sets {
                if !out.contains(&vs) {
                    out.push(vs.clone());
                    next.extend(lookup(&vs));
                }
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    out
}

/// Re-sort `out` into the order the codes are listed in `explicit_codes`
/// (codes appended after the concept-table join keep the compose order).
pub(crate) fn sort_by_compose_order(
    out: &mut [crate::types::ExpansionContains],
    explicit_codes: &[serde_json::Value],
) {
    let pos: std::collections::HashMap<&str, usize> = explicit_codes
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e["code"].as_str().map(|c| (c, i)))
        .rev()
        .collect();
    out.sort_by_key(|c| pos.get(c.code.as_str()).copied().unwrap_or(usize::MAX));
}

/// Warning issue for a code accepted through ValueSet enumeration while the
/// CodeSystem has no loaded content to verify it against. Shared by both
/// storage backends.
pub(crate) fn push_unverified_code_system_warning(
    response: &mut crate::types::ValidateCodeResponse,
    system_url: &str,
    value_set_url: &str,
) {
    if response
        .issues
        .iter()
        .any(|i| i.message_id.as_deref() == Some("UNKNOWN_CODESYSTEM"))
    {
        return;
    }
    response.issues.push(crate::types::ValidationIssue {
        severity: "warning".into(),
        fhir_code: "not-found".into(),
        tx_code: "not-found".into(),
        text: format!(
            "A definition for CodeSystem '{system_url}' could not be found, so the code could not \
             be checked against it; it was accepted because the ValueSet '{value_set_url}' \
             enumerates it"
        ),
        expression: None,
        location: None,
        message_id: Some("UNKNOWN_CODESYSTEM".into()),
    });
}

/// True when `ver` is the sentinel `current` (case-insensitive).
///
/// IG Publisher, VSAC stubs, and CQL-generated Library `dataRequirement` entries
/// validate SNOMED with `version=current`. HTS resolves that to the best loaded
/// edition (complete row with concepts), not a literal version string match.
/// See `docs/ig-publisher-compatibility.md` and `fetch_versions` ordering in
/// `sqlite/code_system.rs` / `postgres/code_system.rs`.
pub(super) fn code_system_version_is_current(ver: &str) -> bool {
    ver.eq_ignore_ascii_case("current")
}

/// Re-rank typeahead hits for clinician-facing search (exact / short terms first).
///
/// Shared by both backends: SQLite ranks text-filtered expansions with it, and
/// so does PostgreSQL, so a filtered page lists the same codes in the same order.
/// Aligns with SNOMED Search and Data Entry Guide: prefer exact/preferred terms
/// and short common phrases over long FSNs.
pub(crate) fn sort_typeahead_candidates(
    candidates: &mut [crate::types::ExpansionContains],
    query: &str,
) {
    candidates.sort_by(|a, b| {
        typeahead_match_score(query, a)
            .cmp(&typeahead_match_score(query, b))
            .then_with(|| {
                a.display
                    .as_deref()
                    .unwrap_or("")
                    .len()
                    .cmp(&b.display.as_deref().unwrap_or("").len())
            })
            .then_with(|| a.code.cmp(&b.code))
    });
}

fn typeahead_match_score(query: &str, hit: &crate::types::ExpansionContains) -> i32 {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return i32::MAX;
    }
    let display = hit.display.as_deref().unwrap_or("").to_lowercase();
    let code = hit.code.to_lowercase();

    if display == q {
        return 0;
    }
    if code == q {
        return 1;
    }
    if typeahead_word_match(&display, &q) {
        return 20 + display.len() as i32;
    }
    if display.starts_with(&q) {
        return 10 + display.len() as i32;
    }
    if let Some(pos) = display.find(&q) {
        return 30 + pos as i32 + display.len() as i32;
    }
    i32::MAX
}

fn typeahead_word_match(display: &str, query: &str) -> bool {
    display
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word == query)
}

/// Insert `(key, value)` into a bounded cache, evicting one existing entry when
/// the map is already at `max` capacity.
///
/// The response and concept-flag caches are read under a shared (`read`) lock
/// on the `$lookup` / `$validate-code` hot paths, so we deliberately do **not**
/// track per-entry recency: true LRU would require taking a write lock on every
/// read to bump a recency counter, serializing the very lookups the cache
/// exists to speed up. Instead, when the map is full we evict a single
/// arbitrary entry (std `HashMap` iteration order is randomized per process, so
/// this is effectively random replacement) and admit the new key.
///
/// This replaces the previous "insert only while `len < max`" policy, which
/// *froze* each cache once it filled: the first `max` distinct keys held their
/// slots permanently and every later key missed forever, making the cache
/// useless for any working set larger than `max` (e.g. diverse-code `$lookup`
/// traffic against a 600 K-concept SNOMED system). Random replacement keeps the
/// same memory ceiling while letting hot keys re-enter the cache.
///
/// Nothing is stored on behalf of a SQLite request that has been dropped: its
/// statements may have been interrupted, and `value` may come from one that
/// was (upstream #3310, `sqlite::request_scope`). PostgreSQL work runs inside
/// the request future and stops with it, so it never gets here abandoned.
pub(crate) fn bounded_cache_insert<K, V, S>(
    map: &mut std::collections::HashMap<K, V, S>,
    key: K,
    value: V,
    max: usize,
) where
    K: std::hash::Hash + Eq + Clone + CacheKeyBytes,
    S: std::hash::BuildHasher,
{
    // A key above `BACKEND_CACHE_MAX_KEY_BYTES` is not stored: the keys are
    // built from request parameters, so their size is the caller's choice
    // (upstream 184a7e286 / #3519).
    if max == 0 || !cache_key_fits(&key) || request_abandoned() {
        return;
    }
    // Only evict when inserting a genuinely new key would exceed the bound;
    // overwriting an existing key does not grow the map.
    if map.len() >= max && !map.contains_key(&key) {
        // Clone one key to end the immutable borrow before removing. The keys
        // here are small (`String` / `(String, String)`) and this only runs on
        // a cache miss, so the clone is negligible next to the SQLite work that
        // produced `value`.
        if let Some(evict) = map.keys().next().cloned() {
            map.remove(&evict);
        }
    }
    map.insert(key, value);
}

/// Whether the SQLite request the current thread works for was dropped.
#[cfg(feature = "sqlite")]
fn request_abandoned() -> bool {
    sqlite::request_cancelled()
}

#[cfg(not(feature = "sqlite"))]
fn request_abandoned() -> bool {
    false
}

#[cfg(test)]
mod sort_tests {
    use super::*;
    use crate::types::{ResourceSearchQuery, SearchSort};

    #[test]
    fn explicit_sort_overrides_insertion_order() {
        let q = ResourceSearchQuery {
            sort: SearchSort::parse("name"),
            ..Default::default()
        };
        let o = search_order_by("code_systems", &q);
        assert!(o.contains("LOWER(name) ASC"), "{o}");
        assert!(o.ends_with("id"), "{o}");
        assert!(
            o.starts_with("(CASE WHEN name IS NULL"),
            "empty names last: {o}"
        );
    }

    #[test]
    fn descending_and_last_updated_map_per_table() {
        let q = ResourceSearchQuery {
            sort: SearchSort::parse("-_lastUpdated"),
            ..Default::default()
        };
        assert_eq!(
            search_order_by("code_systems", &q),
            "updated_at DESC, id DESC"
        );
        assert_eq!(
            search_order_by("concept_maps", &q),
            "created_at DESC, id DESC"
        );
    }

    #[test]
    fn unsupported_sort_keys_parse_to_none() {
        assert_eq!(SearchSort::parse("publisher"), None);
        assert_eq!(SearchSort::parse("-url").map(|s| s.descending), Some(true));
    }

    #[test]
    fn no_sort_keeps_the_default_order() {
        let q = ResourceSearchQuery::default();
        assert_eq!(search_order_by("code_systems", &q), "created_at, id");
    }
}

#[cfg(test)]
mod precedence_tests {
    use super::*;

    // Locks the exact ORDER BY text. The precedence order is the single arbiter
    // of which same-canonical-URL row wins (content > has-concepts > authority >
    // version > id); a silent change to this string would re-open the
    // resolution-incoherence bug class #200 closed. These literals are the
    // clause as it shipped, so both the cached fast path and the owned fallback
    // are asserted byte-for-byte.
    const CS_EXPECTED_CODE_SYSTEMS: &str = "(CASE COALESCE(code_systems.content, 'complete') \
              WHEN 'complete'    THEN 0 \
              WHEN 'fragment'    THEN 1 \
              WHEN 'example'     THEN 1 \
              WHEN 'not-present' THEN 2 \
              WHEN 'supplement'  THEN 3 \
              ELSE 1 END), \
         (CASE WHEN EXISTS \
             (SELECT 1 FROM concepts hc WHERE hc.system_id = code_systems.id) \
             THEN 0 ELSE 1 END), \
         (CASE WHEN code_systems.current_pin = 1 THEN 0 ELSE 1 END), \
         COALESCE(code_systems.authority_rank, 0), \
         COALESCE(code_systems.version_sort, code_systems.version, '') DESC, \
         code_systems.id";

    #[test]
    fn cs_precedence_cached_and_fallback_match_shipped_sql() {
        // Cached fast paths (the only aliases used in the codebase).
        assert_eq!(
            &*cs_precedence_order_by("code_systems"),
            CS_EXPECTED_CODE_SYSTEMS
        );
        assert_eq!(
            &*cs_precedence_order_by("s"),
            CS_EXPECTED_CODE_SYSTEMS
                .replace("code_systems", "s")
                .as_str()
        );
        // Fallback (unexpected alias) renders through the same builder, so it is
        // byte-identical to the cached form with the alias substituted.
        assert_eq!(
            &*cs_precedence_order_by("cs"),
            CS_EXPECTED_CODE_SYSTEMS
                .replace("code_systems", "cs")
                .as_str()
        );
        // The cached value equals a fresh build — no drift between the two paths.
        assert_eq!(
            &*cs_precedence_order_by("code_systems"),
            build_cs_precedence_order_by("code_systems").as_str()
        );
    }

    #[test]
    fn vs_precedence_cached_and_fallback_match_shipped_sql() {
        const VS_EXPECTED: &str = "COALESCE(value_sets.authority_rank, 0), \
         COALESCE(value_sets.version_sort, value_sets.version, '') DESC, \
         value_sets.id";
        assert_eq!(&*vs_precedence_order_by("value_sets"), VS_EXPECTED);
        assert_eq!(
            &*vs_precedence_order_by("s"),
            VS_EXPECTED.replace("value_sets", "s").as_str()
        );
        assert_eq!(
            &*vs_precedence_order_by("value_sets"),
            build_vs_precedence_order_by("value_sets").as_str()
        );
    }
}

#[cfg(all(test, any(feature = "sqlite", feature = "postgres")))]
mod exact_filter_tests {
    use super::ExactFilter;
    use crate::types::ResourceSearchQuery;

    #[test]
    fn only_the_named_columns_are_compared() {
        let q = ResourceSearchQuery {
            url: Some("http://x/vs".into()),
            status: Some("active".into()),
            ..Default::default()
        };
        let f = ExactFilter::all_columns('?', &q);
        assert_eq!(f.sql, "url = ?1 AND status = ?2");
        assert_eq!(f.values, ["http://x/vs", "active"]);
        assert_eq!(f.placeholder_after(1), "?3");
        assert_eq!(f.placeholder_after(2), "?4");

        let f = ExactFilter::url_version_status('$', &q);
        assert_eq!(f.sql, "url = $1 AND status = $2");
    }

    #[test]
    fn no_named_column_matches_every_row() {
        let f = ExactFilter::all_columns('$', &ResourceSearchQuery::default());
        assert_eq!(f.sql, "1 = 1");
        assert!(f.values.is_empty());
        assert_eq!(f.placeholder_after(1), "$1");
    }

    #[test]
    fn a_name_is_not_part_of_the_url_version_status_conditions() {
        let q = ResourceSearchQuery {
            name: Some("n".into()),
            version: Some("2".into()),
            ..Default::default()
        };
        let f = ExactFilter::url_version_status('?', &q);
        assert_eq!(f.sql, "version = ?1");
        assert_eq!(f.values, ["2"]);
    }
}
