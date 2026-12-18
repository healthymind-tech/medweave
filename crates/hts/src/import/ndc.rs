//! FDA National Drug Code (NDC) Directory importer.
//!
//! Reads one NDC distribution and stores it twice (see [`crate::ndc`]):
//!
//! * as ordinary concepts, under a product-type hierarchy: product codes
//!   (`0777-3105`), package codes (`0777-3105-02`) under their product, and
//!   the 11-digit (5-4-2, HIPAA) form of each package (`00777310502`) under
//!   its 10-digit code. Inactive codes carry `status = inactive`;
//! * in the NDC tables, with what NDC means beyond a code and a display:
//!   the product / package / 11-digit forms, which package an 11-digit code
//!   shared by two packages means, whether a code is still listed, and the
//!   FDA / openFDA properties.
//!
//! Two sources are read:
//!
//! * the **FDA NDC text files**: a ZIP (`ndctext.zip`, optionally with FDA's
//!   "NDC excluded" files `Products_excluded.txt` / `Packages_excluded.txt`
//!   — expired, delisted and unfinished listings, from `ndc_excluded.zip`)
//!   or a bare `product.txt`. A code is active when it is in `product.txt` /
//!   `package.txt` and its `NDC_EXCLUDE_FLAG` is blank, `N` or `Y`; the
//!   excluded files' codes are imported as inactive — historical NDCs in
//!   older records and IG examples (US Core `49281012165`) then validate as
//!   inactive instead of unknown. Codes that are not a real NDC (placeholders,
//!   letters) are reported and left out;
//! * an **NDC database as tx.fhir.org builds it** (an SQLite file with the
//!   tables `NDCProducts`, `NDCPackages`, `NDCProperties`, `NDCVersion`, …),
//!   which accumulates every FDA download back to 2009, codes no longer
//!   listed included, with the openFDA properties.
//!
//! The version of a distribution is its date, `YYYYMMDD` (as HL7 names NDC
//! versions): the database's `NDCVersion`; for the FDA files the date that
//! begins the ZIP's (or its folder's) name (`20251202-ndctext.zip`,
//! `2025-07-11/product.txt`), or else the file's modification date.
//!
//! # No license required
//!
//! The NDC Directory is published by the U.S. Food and Drug Administration (FDA),
//! a US federal government work in the public domain.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;

use helios_persistence::tenant::TenantContext;

use crate::error::HtsError;
use crate::import::BundleImportBackend;
use crate::import::ImportStats;
use crate::import::bundle_builder::{
    BuilderConcept, BuilderProperty, CodeSystemMeta, build_native_batch,
};
use crate::ndc::{NdcTables, PackageRow, ProductRow, PropertyRow};

// ── Constants ─────────────────────────────────────────────────────────────────

pub(crate) const NDC_URL: &str = "http://hl7.org/fhir/sid/ndc";
pub(crate) const NDC_ID: &str = "ndc";
const NDC_NAME: &str = "NDC";
const NDC_TITLE: &str = "NDC (National Drug Code Directory)";
const ROOT_CODE: &str = "NDC";

/// One NDC distribution, read from its source.
#[derive(Debug, Default)]
pub(crate) struct NdcData {
    /// `YYYYMMDD`.
    pub version: String,
    pub tables: NdcTables,
    /// Rows left out, with why.
    pub errors: Vec<String>,
}

/// The 11-digit (5-4-2) form of a hyphenated 10-digit NDC package code:
/// the short segment is zero-padded (4-4-2 → `0`+labeler, 5-3-2 → `0`+product,
/// 5-4-1 → `0`+package). `None` for anything else.
pub fn ndc_11_digit(code: &str) -> Option<String> {
    let parts: Vec<&str> = code.split('-').collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (l, p, k) = (parts[0], parts[1], parts[2]);
    match (l.len(), p.len(), k.len()) {
        (4, 4, 2) => Some(format!("0{l}{p}{k}")),
        (5, 3, 2) => Some(format!("{l}0{p}{k}")),
        (5, 4, 1) => Some(format!("{l}{p}0{k}")),
        (5, 4, 2) => Some(format!("{l}{p}{k}")),
        _ => None,
    }
}

/// A product code in one of the three configurations (4-4, 5-3, 5-4).
fn is_product_code(code: &str) -> bool {
    match code.split_once('-') {
        Some((l, p)) => {
            l.bytes().all(|b| b.is_ascii_digit())
                && p.bytes().all(|b| b.is_ascii_digit())
                && matches!((l.len(), p.len()), (4, 4) | (5, 3) | (5, 4))
        }
        None => false,
    }
}

/// A package code in one of the three 10-digit configurations.
fn is_package_code(code: &str) -> bool {
    let parts: Vec<&str> = code.split('-').collect();
    parts.len() == 3
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit()))
        && matches!(
            (parts[0].len(), parts[1].len(), parts[2].len()),
            (4, 4, 2) | (5, 3, 2) | (5, 4, 1)
        )
}

// ── Public entry point ────────────────────────────────────────────────────────

/// Import an NDC distribution (FDA text files or a tx.fhir.org NDC database)
/// through the given backend.
pub async fn import_ndc(
    backend: &dyn BundleImportBackend,
    ctx: &TenantContext,
    path: &Path,
    batch_size: usize,
    dry_run: bool,
) -> Result<ImportStats, HtsError> {
    let batch_size = batch_size.max(1);

    let path_owned = path.to_path_buf();
    let data = tokio::task::spawn_blocking(move || read_source(&path_owned))
        .await
        .map_err(|e| HtsError::Internal(format!("NDC parser panicked: {e}")))??;
    let NdcData {
        version,
        tables,
        errors,
    } = data;

    let mut stats = ImportStats {
        errors,
        ..Default::default()
    };
    let owners = tables.packages.iter().filter(|p| p.owns_code11).count();
    if dry_run {
        stats.code_systems = 1;
        stats.concepts = (tables.products.len() + tables.packages.len() + owners) as u32;
        eprintln!(
            "[ndc] dry-run — version {version}: {} products, {} packages parsed, no DB writes",
            tables.products.len(),
            tables.packages.len()
        );
        return Ok(stats);
    }

    let meta = CodeSystemMeta {
        id: NDC_ID,
        url: NDC_URL,
        version: Some(&version),
        name: Some(NDC_NAME),
        title: Some(NDC_TITLE),
        status: "active",
        content: "complete",
    };

    // Collect unique product-type grouper names.
    let product_types: BTreeSet<&str> = tables
        .products
        .iter()
        .filter(|p| !p.type_name.is_empty())
        .map(|p| p.type_name.as_str())
        .collect();

    // Seed bundle: virtual root + grouper concepts.
    let mut seed_concepts: Vec<BuilderConcept<'_>> = Vec::with_capacity(1 + product_types.len());
    seed_concepts.push(BuilderConcept {
        code: ROOT_CODE,
        display: Some(NDC_TITLE),
        definition: Some("header"),
        ..Default::default()
    });
    for pt in &product_types {
        seed_concepts.push(BuilderConcept {
            code: pt,
            display: Some(pt),
            definition: Some("header"),
            parent_code: Some(ROOT_CODE),
            ..Default::default()
        });
    }
    let seed = build_native_batch(&meta, &seed_concepts);
    let seed_stats = backend.import_parsed(ctx, seed).await?;
    stats.code_systems = seed_stats.code_systems;
    stats.take_errors(seed_stats);

    const INACTIVE: &[BuilderProperty<'static>] = &[BuilderProperty {
        code: "status",
        value_key: "valueCode",
        value: "inactive",
    }];
    let status = |active: bool| if active { &[] } else { INACTIVE };

    // Products under their type, packages under their product, the 11-digit
    // form of a package under it (only the package it means).
    struct Row {
        code: String,
        display: String,
        parent: String,
        active: bool,
    }
    let mut rows: Vec<Row> = Vec::with_capacity(tables.products.len() + 2 * tables.packages.len());
    let mut product_by_key: HashMap<i64, &ProductRow> = HashMap::new();
    for p in &tables.products {
        product_by_key.insert(p.key, p);
        rows.push(Row {
            code: p.code.clone(),
            display: crate::ndc::product_display(&p.trade_name, &p.suffix),
            parent: if p.type_name.is_empty() {
                ROOT_CODE.to_string()
            } else {
                p.type_name.clone()
            },
            active: p.active,
        });
    }
    for pkg in &tables.packages {
        let product = product_by_key.get(&pkg.product_key);
        let display = crate::ndc::package_display(
            product.map(|p| p.trade_name.as_str()).unwrap_or_default(),
            product.map(|p| p.suffix.as_str()).unwrap_or_default(),
            &pkg.description,
        );
        rows.push(Row {
            code: pkg.code.clone(),
            display: display.clone(),
            parent: product
                .map(|p| p.code.clone())
                .unwrap_or_else(|| ROOT_CODE.to_string()),
            active: pkg.active,
        });
        if pkg.owns_code11 {
            rows.push(Row {
                code: pkg.code11.clone(),
                display,
                parent: pkg.code.clone(),
                active: pkg.active,
            });
        }
    }
    let total_rows = rows.len();
    let total_batches = total_rows.div_ceil(batch_size).max(1);
    for (batch_idx, batch) in rows.chunks(batch_size).enumerate() {
        let builder: Vec<BuilderConcept<'_>> = batch
            .iter()
            .map(|r| BuilderConcept {
                code: &r.code,
                display: Some(r.display.as_str()).filter(|s| !s.is_empty()),
                parent_code: Some(r.parent.as_str()),
                extra_properties: status(r.active),
                ..Default::default()
            })
            .collect();
        let parsed = build_native_batch(&meta, &builder);
        let chunk = backend.import_parsed(ctx, parsed).await?;
        stats.take_errors(chunk);
        if (batch_idx + 1) % 50 == 0 || batch_idx + 1 == total_batches {
            eprintln!(
                "[ndc] batch {}/{total_batches} — {} concepts",
                batch_idx + 1,
                ((batch_idx + 1) * batch_size).min(total_rows)
            );
        }
    }
    let (n_products, n_packages, n_props) = (
        tables.products.len(),
        tables.packages.len(),
        tables.properties.len(),
    );
    let written = backend
        .import_ndc_tables(ctx, NDC_URL, Some(&version), tables)
        .await?;
    eprintln!(
        "[ndc] version {version}: {n_products} products, {n_packages} packages, \
         {owners} 11-digit codes ({total_rows} concepts); NDC tables: {n_props} properties, \
         {written} rows"
    );

    stats.concepts = total_rows as u32;
    Ok(stats)
}

/// Read the distribution at `path`: a tx.fhir.org NDC database, an FDA ZIP,
/// or a bare `product.txt`.
pub(crate) fn read_source(path: &Path) -> Result<NdcData, HtsError> {
    if is_ndc_database(path) {
        return read_database(path);
    }
    let files = read_ndc_files(path)?;
    if !files.contains_key("product.txt") {
        return Err(HtsError::InvalidRequest(format!(
            "No 'product.txt' found in '{}'",
            path.display()
        )));
    }
    let mut b = FdaBuilder::default();
    // Listings first, then the excluded files: the first sighting of a code
    // is the one kept.
    for (name, listed, package) in [
        ("product.txt", true, false),
        ("package.txt", true, true),
        ("products_excluded.txt", false, false),
        ("packages_excluded.txt", false, true),
    ] {
        if let Some(text) = files.get(name) {
            b.read_file(name, text, listed, package)?;
        }
    }
    let mut tables = b.tables;
    assign_code11_owners(&mut tables.packages, &HashMap::new());
    Ok(NdcData {
        version: snapshot_date(path),
        tables,
        errors: b.errors,
    })
}

/// Which package each 11-digit code means: the active one, then the one
/// seen most recently (`last_seen`, by package key), then the first imported.
fn assign_code11_owners(packages: &mut [PackageRow], last_seen: &HashMap<i64, String>) {
    let mut best: HashMap<String, usize> = HashMap::new();
    let empty = String::new();
    for (i, p) in packages.iter().enumerate() {
        match best.get(&p.code11) {
            None => {
                best.insert(p.code11.clone(), i);
            }
            Some(&j) => {
                let q = &packages[j];
                let seen = |r: &PackageRow| last_seen.get(&r.key).unwrap_or(&empty).clone();
                let better = (p.active, seen(p), std::cmp::Reverse(p.key))
                    > (q.active, seen(q), std::cmp::Reverse(q.key));
                if better {
                    best.insert(p.code11.clone(), i);
                }
            }
        }
    }
    for p in packages.iter_mut() {
        p.owns_code11 = false;
    }
    for (_, i) in best {
        packages[i].owns_code11 = true;
    }
}

/// The date of an FDA download, `YYYYMMDD`: the date its file (or folder)
/// name begins with, else its modification date.
fn snapshot_date(path: &Path) -> String {
    let named = |p: Option<&std::ffi::OsStr>| p.and_then(|n| n.to_str()).and_then(date_prefix);
    if let Some(d) = named(path.file_name()) {
        return d;
    }
    if let Some(d) = named(path.parent().and_then(Path::file_name)) {
        return d;
    }
    let modified = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(chrono::DateTime::<chrono::Utc>::from)
        .unwrap_or_else(chrono::Utc::now);
    modified.format("%Y%m%d").to_string()
}

/// `YYYYMMDD` from a name that begins with a date: `20160609215020-…`,
/// `20251202…`, `2025-07-11…`.
fn date_prefix(name: &str) -> Option<String> {
    let b = name.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.len() >= r.end && b[r.clone()].iter().all(u8::is_ascii_digit);
    let date = if digits(0..4) && b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        if !(digits(5..7) && digits(8..10)) {
            return None;
        }
        format!("{}{}{}", &name[0..4], &name[5..7], &name[8..10])
    } else if digits(0..8) && !(b.len() > 8 && b[8].is_ascii_digit() && !digits(0..14)) {
        name[0..8].to_string()
    } else {
        return None;
    };
    let (y, m, d) = (&date[0..4], &date[4..6], &date[6..8]);
    let ok =
        ("1990"..="2999").contains(&y) && ("01"..="12").contains(&m) && ("01"..="31").contains(&d);
    ok.then_some(date)
}

/// Builds the tables from FDA text files, as tx.fhir.org's importer does.
#[derive(Default)]
struct FdaBuilder {
    tables: NdcTables,
    product_keys: HashMap<String, i64>,
    package_keys: HashMap<String, i64>,
    /// Products known only from a package so far.
    stubs: HashMap<String, usize>,
    invalid: BTreeSet<String>,
    errors: Vec<String>,
}

/// A row of an FDA text file, by column name.
struct FdaRow<'a> {
    cols: &'a HashMap<String, usize>,
    fields: Vec<&'a str>,
}

impl FdaRow<'_> {
    fn get(&self, name: &str) -> &str {
        self.cols
            .get(name)
            .and_then(|&i| self.fields.get(i))
            .map(|s| s.trim())
            .unwrap_or("")
    }
}

/// `YYYYMMDD` (or as given) from an FDA date, with its known typos fixed.
fn fda_date(s: &str) -> String {
    let fix = |d: &str| -> String {
        if let Some(rest) = d.strip_prefix("2388") {
            format!("2018{rest}")
        } else if let Some(rest) = d.strip_prefix("3030") {
            format!("2020{rest}")
        } else {
            d.to_string()
        }
    };
    let fixed = fix(s.trim());
    let parts: Vec<&str> = fixed.split('/').collect();
    if parts.len() == 3 {
        return format!("{}-{:0>2}-{:0>2}", parts[2], parts[0], parts[1]);
    }
    fixed
}

fn fda_end_date(s: &str) -> String {
    match s.trim().strip_prefix("3031") {
        Some(rest) => format!("2031{rest}"),
        None => fda_date(s),
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl FdaBuilder {
    fn property(&mut self, is_package: bool, key: i64, name: &str, value: &str) {
        let value = value.trim();
        if !value.is_empty() {
            self.tables.properties.push(PropertyRow {
                is_package,
                key,
                name: name.to_string(),
                value: value.to_string(),
            });
        }
    }

    fn read_file(
        &mut self,
        name: &str,
        text: &str,
        listed: bool,
        package: bool,
    ) -> Result<(), HtsError> {
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| HtsError::InvalidRequest(format!("{name} is empty")))?;
        let cols: HashMap<String, usize> = header
            .split('\t')
            .enumerate()
            .map(|(i, h)| {
                (
                    h.trim().trim_start_matches('\u{feff}').to_ascii_uppercase(),
                    i,
                )
            })
            .collect();
        let required: &[&str] = if package {
            &["PRODUCTNDC", "NDCPACKAGECODE", "PACKAGEDESCRIPTION"]
        } else {
            &[
                "PRODUCTNDC",
                "PROPRIETARYNAME",
                "NONPROPRIETARYNAME",
                "PRODUCTTYPENAME",
            ]
        };
        for r in required {
            if !cols.contains_key(*r) {
                return Err(HtsError::InvalidRequest(format!(
                    "{name} header is missing required column '{r}'"
                )));
            }
        }
        for line in lines {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() {
                continue;
            }
            let row = FdaRow {
                cols: &cols,
                fields: line.split('\t').collect(),
            };
            let flag = row.get("NDC_EXCLUDE_FLAG").to_ascii_uppercase();
            let active = listed && matches!(flag.as_str(), "" | "N" | "Y");
            if package {
                self.add_package(&row, active);
            } else {
                let code = row.get("PRODUCTNDC").to_string();
                self.add_product(&code, Some(&row), active);
            }
        }
        if !self.invalid.is_empty() {
            self.errors.push(format!(
                "{name}: {} codes that are not an NDC left out ({})",
                self.invalid.len(),
                self.invalid
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            self.invalid.clear();
        }
        Ok(())
    }

    /// A product; `row` is `None` for a product known only from a package.
    fn add_product(&mut self, code: &str, row: Option<&FdaRow<'_>>, active: bool) {
        if let Some(&key) = self.product_keys.get(code) {
            // Already known — unless only as a package's product.
            if let (Some(row), Some(i)) = (row, self.stubs.remove(code)) {
                let keep = &self.tables.products[i];
                let (seen_active, key2) = (keep.active, keep.key);
                self.tables.products[i] = product_row(key2, code, row, seen_active);
                self.product_properties(key, row);
            }
            return;
        }
        if !is_product_code(code) {
            self.invalid.insert(code.to_string());
            return;
        }
        let key = self.tables.products.len() as i64 + 1;
        self.product_keys.insert(code.to_string(), key);
        match row {
            Some(row) => {
                self.tables
                    .products
                    .push(product_row(key, code, row, active));
                self.product_properties(key, row);
            }
            None => {
                self.stubs
                    .insert(code.to_string(), self.tables.products.len());
                self.tables.products.push(ProductRow {
                    key,
                    code: code.to_string(),
                    active,
                    ..Default::default()
                });
            }
        }
    }

    fn product_properties(&mut self, key: i64, row: &FdaRow<'_>) {
        // PRODUCTID is PRODUCTNDC_SPLID
        if let Some((_, spl)) = row.get("PRODUCTID").split_once('_') {
            let spl = spl.to_string();
            self.property(false, key, "spl_id", &spl);
        }
        self.property(
            false,
            key,
            "application_number",
            row.get("APPLICATIONNUMBER"),
        );
        // SUBSTANCENAME, ACTIVE_NUMERATOR_STRENGTH and ACTIVE_INGRED_UNIT
        // are ; separated lists, in step.
        let names: Vec<&str> = row.get("SUBSTANCENAME").split(';').map(str::trim).collect();
        let strengths: Vec<&str> = row
            .get("ACTIVE_NUMERATOR_STRENGTH")
            .split(';')
            .map(str::trim)
            .collect();
        let units: Vec<&str> = row
            .get("ACTIVE_INGRED_UNIT")
            .split(';')
            .map(str::trim)
            .collect();
        for (i, name) in names.iter().enumerate() {
            if !name.is_empty() {
                let value = [
                    *name,
                    strengths.get(i).copied().unwrap_or(""),
                    units.get(i).copied().unwrap_or(""),
                ]
                .iter()
                .filter(|v| !v.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" ");
                self.property(false, key, "active_ingredient", &value);
            }
        }
        // "GLP-1 Receptor Agonist [EPC], Glucagon-like Peptide-1 (GLP-1) Agonists [MoA]"
        let classes = row.get("PHARM_CLASSES").to_string();
        let mut rest = classes.as_str();
        while !rest.is_empty() {
            let (class, tail) = match rest.find("],") {
                Some(i) => (&rest[..=i], rest[i + 2..].trim_start()),
                None => (rest, ""),
            };
            self.property(false, key, "pharm_class", class);
            rest = tail;
        }
        self.property(false, key, "dea_schedule", row.get("DEASCHEDULE"));
        self.property(
            false,
            key,
            "listing_expiration_date",
            row.get("LISTING_RECORD_CERTIFIED_THROUGH"),
        );
        self.property(false, key, "ndc_exclude_flag", row.get("NDC_EXCLUDE_FLAG"));
    }

    fn add_package(&mut self, row: &FdaRow<'_>, active: bool) {
        let code = row.get("NDCPACKAGECODE").to_string();
        if self.package_keys.contains_key(&code) {
            return;
        }
        if !is_package_code(&code) {
            self.invalid.insert(code);
            return;
        }
        // The product is the front of the package code (FDA's PRODUCTNDC
        // agrees when it is valid).
        let own = code[..code.rfind('-').unwrap_or(0)].to_string();
        let mut product_key = self
            .product_keys
            .get(&own)
            .or_else(|| self.product_keys.get(row.get("PRODUCTNDC")))
            .copied();
        if product_key.is_none() {
            // FDA published the package but not the product: the package is
            // still a real code, so it gets a product with only its code.
            self.add_product(&own, None, active);
            product_key = self.product_keys.get(&own).copied();
        }
        let Some(product_key) = product_key else {
            return;
        };
        let key = self.tables.packages.len() as i64 + 1;
        self.package_keys.insert(code.clone(), key);
        let code11 = ndc_11_digit(&code).unwrap_or_default();
        self.tables.packages.push(PackageRow {
            key,
            product_key,
            code,
            code11,
            owns_code11: false,
            active,
            description: truncate(row.get("PACKAGEDESCRIPTION"), 255),
        });
        let start = fda_date(row.get("STARTMARKETINGDATE"));
        self.property(true, key, "marketing_start_date", &start);
        let end = fda_end_date(row.get("ENDMARKETINGDATE"));
        self.property(true, key, "marketing_end_date", &end);
        self.property(true, key, "sample", row.get("SAMPLE_PACKAGE"));
        self.property(true, key, "ndc_exclude_flag", row.get("NDC_EXCLUDE_FLAG"));
    }
}

fn product_row(key: i64, code: &str, row: &FdaRow<'_>, active: bool) -> ProductRow {
    let generics = [
        row.get("NONPROPRIETARYNAME"),
        row.get("ACTIVE_INGREDIENTS"),
        row.get("SUBSTANCENAME"),
    ]
    .into_iter()
    .find(|s| !s.is_empty())
    .unwrap_or("")
    .to_string();
    let brand = row.get("PROPRIETARYNAME");
    ProductRow {
        key,
        code: code.to_string(),
        active,
        type_name: row.get("PRODUCTTYPENAME").to_string(),
        // Unfinished drugs have no proprietary name.
        trade_name: truncate(if brand.is_empty() { &generics } else { brand }, 255),
        suffix: truncate(row.get("PROPRIETARYNAMESUFFIX"), 180),
        dose_form: row.get("DOSAGEFORMNAME").to_string(),
        route: row.get("ROUTENAME").to_string(),
        category: row.get("MARKETINGCATEGORYNAME").to_string(),
        company: row.get("LABELERNAME").to_string(),
        generics,
    }
}

/// Whether `path` is an NDC database (SQLite with an `NDCVersion` table).
fn is_ndc_database(path: &Path) -> bool {
    let mut head = [0u8; 16];
    let is_sqlite = std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"SQLite format 3\0";
    if !is_sqlite {
        return false;
    }
    #[cfg(feature = "sqlite")]
    {
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .and_then(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'NDCVersion'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
            })
            .is_ok_and(|n| n > 0)
    }
    #[cfg(not(feature = "sqlite"))]
    {
        true
    }
}

/// Read a tx.fhir.org NDC database.
#[cfg(feature = "sqlite")]
fn read_database(path: &Path) -> Result<NdcData, HtsError> {
    use rusqlite::{Connection, OpenFlags};
    let err = |e: rusqlite::Error| {
        HtsError::InvalidRequest(format!(
            "Cannot read NDC database '{}': {e}",
            path.display()
        ))
    };
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(err)?;
    let text = |r: &rusqlite::Row<'_>, i: usize| -> String {
        match r.get_ref(i) {
            Ok(rusqlite::types::ValueRef::Text(t)) | Ok(rusqlite::types::ValueRef::Blob(t)) => {
                String::from_utf8_lossy(t).into_owned()
            }
            Ok(rusqlite::types::ValueRef::Integer(n)) => n.to_string(),
            _ => String::new(),
        }
    };
    let version: String = conn
        .query_row(
            "SELECT Version FROM NDCVersion ORDER BY Version DESC LIMIT 1",
            [],
            |r| Ok(text(r, 0)),
        )
        .map_err(err)?;
    // The version is the date as YYYYMMDD; older databases have YYYY-MM-DD.
    let b = version.as_bytes();
    let version = if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
        version.replace('-', "")
    } else {
        version
    };
    let lookup = |table: &str| -> Result<HashMap<i64, String>, HtsError> {
        let mut st = conn
            .prepare(&format!("SELECT NDCKey, Name FROM {table}"))
            .map_err(err)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, text(r, 1))))
            .map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)
    };
    let types = lookup("NDCProductTypes")?;
    let orgs = lookup("NDCOrganizations")?;
    let forms = lookup("NDCDoseForms")?;
    let routes = lookup("NDCRoutes")?;
    let name = |m: &HashMap<i64, String>, k: i64| m.get(&k).cloned().unwrap_or_default();

    let mut tables = NdcTables::default();
    let mut st = conn
        .prepare(
            "SELECT NDCKey, Code, Active, Type, TradeName, Suffix, DoseForm, Route, Category, \
             Company, Generics FROM NDCProducts ORDER BY NDCKey",
        )
        .map_err(err)?;
    let mut rows = st.query([]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        tables.products.push(ProductRow {
            key: r.get(0).map_err(err)?,
            code: text(r, 1),
            active: r.get::<_, i64>(2).map_err(err)? == 1,
            type_name: name(&types, r.get(3).map_err(err)?),
            trade_name: text(r, 4),
            suffix: text(r, 5),
            dose_form: name(&forms, r.get(6).map_err(err)?),
            route: name(&routes, r.get(7).map_err(err)?),
            category: text(r, 8),
            company: name(&orgs, r.get(9).map_err(err)?),
            generics: text(r, 10),
        });
    }
    let mut last_seen = HashMap::new();
    let mut st = conn
        .prepare(
            "SELECT NDCKey, ProductKey, Code, Code11, Active, Description, LastSeen \
             FROM NDCPackages ORDER BY NDCKey",
        )
        .map_err(err)?;
    let mut rows = st.query([]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        let key: i64 = r.get(0).map_err(err)?;
        last_seen.insert(key, text(r, 6));
        tables.packages.push(PackageRow {
            key,
            product_key: r.get(1).map_err(err)?,
            code: text(r, 2),
            code11: text(r, 3),
            owns_code11: false,
            active: r.get::<_, i64>(4).map_err(err)? == 1,
            description: text(r, 5),
        });
    }
    assign_code11_owners(&mut tables.packages, &last_seen);
    let has_properties: bool = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'NDCProperties'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map_err(err)?
        > 0;
    if has_properties {
        let mut st = conn
            .prepare("SELECT IsPackage, NDCKey, Name, Value FROM NDCProperties ORDER BY rowid")
            .map_err(err)?;
        let mut rows = st.query([]).map_err(err)?;
        while let Some(r) = rows.next().map_err(err)? {
            tables.properties.push(PropertyRow {
                is_package: r.get::<_, i64>(0).map_err(err)? == 1,
                key: r.get(1).map_err(err)?,
                name: text(r, 2),
                value: text(r, 3),
            });
        }
    }
    Ok(NdcData {
        version,
        tables,
        errors: Vec::new(),
    })
}

#[cfg(not(feature = "sqlite"))]
fn read_database(path: &Path) -> Result<NdcData, HtsError> {
    Err(HtsError::InvalidRequest(format!(
        "'{}' is an NDC database; reading it needs the sqlite feature",
        path.display()
    )))
}

/// The NDC text files in `path`: a ZIP with `product.txt` (and optionally
/// `package.txt`, `Products_excluded.txt`, `Packages_excluded.txt`), or a
/// bare `product.txt`. Keys are lower-case file names.
fn read_ndc_files(path: &Path) -> Result<HashMap<String, String>, HtsError> {
    let mut out = HashMap::new();
    let is_zip = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !is_zip {
        let bytes = std::fs::read(path).map_err(|e| {
            HtsError::InvalidRequest(format!("Cannot read '{}': {e}", path.display()))
        })?;
        out.insert("product.txt".to_string(), decode_ndc_text(bytes));
        return Ok(out);
    }
    let file = std::fs::File::open(path).map_err(|e| {
        HtsError::InvalidRequest(format!("Cannot open ZIP '{}': {e}", path.display()))
    })?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| HtsError::InvalidRequest(format!("Invalid ZIP '{}': {e}", path.display())))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| HtsError::InvalidRequest(format!("Cannot read ZIP entry: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| HtsError::InvalidRequest(format!("Cannot read ZIP entry name: {e}")))?
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(
            name.as_str(),
            "product.txt" | "package.txt" | "products_excluded.txt" | "packages_excluded.txt"
        ) {
            continue;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|e| HtsError::InvalidRequest(format!("Cannot read {name} from ZIP: {e}")))?;
        out.insert(name, decode_ndc_text(bytes));
    }
    Ok(out)
}

/// The FDA NDC distribution ships `product.txt` in Windows-1252 / Latin-1, not
/// UTF-8 (drug names contain bytes such as `0xBF`), so a strict UTF-8 read
/// fails outright. Try UTF-8 first (for any re-encoded copy) and fall back to a
/// byte-wise Latin-1 → UTF-8 decode, which is lossless for every Latin-1
/// codepoint. Mirrors `icd9_cm::decode_cms_text`.
fn decode_ndc_text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().into_iter().map(char::from).collect(),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_header() -> &'static str {
        "PRODUCTID\tPRODUCTNDC\tPRODUCTTYPENAME\tPROPRIETARYNAME\tPROPRIETARYNAMESUFFIX\t\
         NONPROPRIETARYNAME\tDOSAGEFORMNAME\tROUTENAME\tSTARTMARKETINGDATE\tENDMARKETINGDATE\t\
         MARKETINGCATEGORYNAME\tAPPLICATIONNUMBER\tLABELERNAME\tSUBSTANCENAME\t\
         ACTIVE_NUMERATOR_STRENGTH\tACTIVE_INGRED_UNIT\tPHARM_CLASSES\tDEASCHEDULE\t\
         NDC_EXCLUDE_FLAG\tLISTING_RECORD_CERTIFIED_THROUGH"
    }

    fn sample_product_txt() -> String {
        format!(
            "{header}\n\
             0002-1200_aaa\t0002-1200\tHUMAN PRESCRIPTION DRUG\tProzac\t\tfluoxetine hydrochloride\tCAPSULE\tORAL\t19870101\t\tNDA\tNDA018936\tEli Lilly\tFLUOXETINE HYDROCHLORIDE\t20\tmg/1\tSerotonin Reuptake Inhibitor [EPC], Serotonin Uptake Inhibitors [MoA]\t\tN\t20271231\n\
             0002-3233_bbb\t0002-3233\tHUMAN PRESCRIPTION DRUG\tHumulin\tN\tinsulin isophane\tINJECTION\tSUBCUTANEOUS\t19821001\t\tBLA\tBLA018781\tEli Lilly\tINSULIN HUMAN; WATER\t100; 1\t[iU]/mL; mL/mL\t\t\tN\t\n\
             0067-2000_ccc\t0067-2000\tHUMAN OTC DRUG\tTylenol\t\tacetaminophen\tTABLET\tORAL\t19800101\t\tOTC monograph final\t\tJohnson & Johnson\tacetaminophen\t500\tmg/1\t\t\t\t\n\
             9999-0001_ddd\t9999-0001\tHUMAN PRESCRIPTION DRUG\tExpired Drug\t\texpired\tCAPSULE\tORAL\t20000101\t\tNDA\tNDA999999\tAcme\texpired\t10\tmg/1\t\t\tE\t\n\
             XXXX-0001_eee\tXXXX-0001\tHUMAN PRESCRIPTION DRUG\tBad\t\tbad\tCAPSULE\tORAL\t20000101\t\tNDA\t\tAcme\tbad\t\t\t\t\t\t\n",
            header = sample_header()
        )
    }

    fn pkg_header() -> &'static str {
        "PRODUCTID\tPRODUCTNDC\tNDCPACKAGECODE\tPACKAGEDESCRIPTION\tSTARTMARKETINGDATE\tENDMARKETINGDATE\tNDC_EXCLUDE_FLAG\tSAMPLE_PACKAGE"
    }

    fn read(files: &[(&str, String)]) -> NdcData {
        let mut b = FdaBuilder::default();
        for (name, listed, package) in [
            ("product.txt", true, false),
            ("package.txt", true, true),
            ("products_excluded.txt", false, false),
            ("packages_excluded.txt", false, true),
        ] {
            if let Some((_, text)) = files.iter().find(|(n, _)| *n == name) {
                b.read_file(name, text, listed, package).unwrap();
            }
        }
        let mut tables = b.tables;
        assign_code11_owners(&mut tables.packages, &HashMap::new());
        NdcData {
            version: "20250711".into(),
            tables,
            errors: b.errors,
        }
    }

    #[test]
    fn products_keep_flagged_rows_as_inactive_and_drop_bad_codes() {
        let d = read(&[("product.txt", sample_product_txt())]);
        let codes: Vec<(&str, bool)> = d
            .tables
            .products
            .iter()
            .map(|p| (p.code.as_str(), p.active))
            .collect();
        assert_eq!(
            codes,
            vec![
                ("0002-1200", true),
                ("0002-3233", true),
                ("0067-2000", true),
                ("9999-0001", false)
            ]
        );
        assert_eq!(d.errors.len(), 1, "{:?}", d.errors);
        let humulin = &d.tables.products[1];
        assert_eq!(humulin.trade_name, "Humulin");
        assert_eq!(humulin.suffix, "N");
        assert_eq!(humulin.category, "BLA");
        assert_eq!(humulin.generics, "insulin isophane");
    }

    #[test]
    fn product_properties_are_named_as_openfda_names_them() {
        let d = read(&[("product.txt", sample_product_txt())]);
        let props = |key: i64| -> Vec<(String, String)> {
            d.tables
                .properties
                .iter()
                .filter(|p| !p.is_package && p.key == key)
                .map(|p| (p.name.clone(), p.value.clone()))
                .collect()
        };
        let prozac = props(1);
        assert!(prozac.contains(&("spl_id".into(), "aaa".into())));
        assert!(prozac.contains(&("application_number".into(), "NDA018936".into())));
        assert!(prozac.contains(&(
            "active_ingredient".into(),
            "FLUOXETINE HYDROCHLORIDE 20 mg/1".into()
        )));
        assert!(prozac.contains(&(
            "pharm_class".into(),
            "Serotonin Reuptake Inhibitor [EPC]".into()
        )));
        assert!(prozac.contains(&(
            "pharm_class".into(),
            "Serotonin Uptake Inhibitors [MoA]".into()
        )));
        assert!(prozac.contains(&("listing_expiration_date".into(), "20271231".into())));
        let humulin = props(2);
        assert!(humulin.contains(&(
            "active_ingredient".into(),
            "INSULIN HUMAN 100 [iU]/mL".into()
        )));
        assert!(humulin.contains(&("active_ingredient".into(), "WATER 1 mL/mL".into())));
    }

    #[test]
    fn packages_excluded_files_stubs_and_code11_owners() {
        let package = format!(
            "{}\n0002-1200_aaa\t0002-1200\t0002-1200-30\t30 CAPSULE in 1 BOTTLE (0002-1200-30) \t19870101\t\tN\tN\n\
             49799-001_x\t49799-001\t49799-001-01\t170 L in 1 CYLINDER (49799-001-01)\t20090101\t\tN\tN\n",
            pkg_header()
        );
        let products_excluded = format!(
            "{header}\n49281-121_x\t49281-121\tVACCINE\tFluzone\t\tinfluenza vaccine\tINJECTION\tIM\t20210702\t20231206\tBLA\tBLA1\tSanofi\tflu\t\t\t\t\tD\t\n",
            header = sample_header()
        );
        let packages_excluded = format!(
            "{}\n49281-121_x\t49281-121\t49281-121-65\t10 SYRINGE, GLASS in 1 PACKAGE (49281-121-65) \t20210702\t3031206\tD\tN\n\
             49799-0001_y\t49799-0001\t49799-0001-1\t170 L in 1 CYLINDER (49799-0001-1)\t20091001\t\tI\tN\n",
            pkg_header()
        );
        let d = read(&[
            ("product.txt", sample_product_txt()),
            ("package.txt", package),
            ("products_excluded.txt", products_excluded),
            ("packages_excluded.txt", packages_excluded),
        ]);
        let pkgs: Vec<(&str, &str, bool, bool)> = d
            .tables
            .packages
            .iter()
            .map(|p| (p.code.as_str(), p.code11.as_str(), p.active, p.owns_code11))
            .collect();
        assert_eq!(
            pkgs,
            vec![
                ("0002-1200-30", "00002120030", true, true),
                ("49799-001-01", "49799000101", true, true),
                ("49281-121-65", "49281012165", false, true),
                ("49799-0001-1", "49799000101", false, false),
            ]
        );
        // 49799-001 and 49799-0001 are known only from their packages.
        let stub = d
            .tables
            .products
            .iter()
            .find(|p| p.code == "49799-001")
            .unwrap();
        assert!(stub.active && stub.trade_name.is_empty());
        let end: Vec<&str> = d
            .tables
            .properties
            .iter()
            .filter(|p| p.is_package && p.name == "marketing_end_date")
            .map(|p| p.value.as_str())
            .collect();
        assert_eq!(end, vec!["2031206"]);
    }

    #[test]
    fn code11_owner_prefers_active_then_recent_then_first() {
        let pkg = |key: i64, active: bool| PackageRow {
            key,
            code11: "51634001400".into(),
            active,
            ..Default::default()
        };
        let mut pkgs = vec![pkg(1, false), pkg(2, false)];
        let seen: HashMap<i64, String> =
            [(1, "2019-12-08".into()), (2, "2021-12-27".into())].into();
        assign_code11_owners(&mut pkgs, &seen);
        assert!(!pkgs[0].owns_code11 && pkgs[1].owns_code11);
        let mut pkgs = vec![pkg(1, false), pkg(2, true)];
        assign_code11_owners(&mut pkgs, &HashMap::new());
        assert!(pkgs[1].owns_code11);
        let mut pkgs = vec![pkg(1, true), pkg(2, true)];
        assign_code11_owners(&mut pkgs, &HashMap::new());
        assert!(pkgs[0].owns_code11 && !pkgs[1].owns_code11);
    }

    #[test]
    fn dates_from_names() {
        assert_eq!(
            date_prefix("20160609215020-ndctext.zip").as_deref(),
            Some("20160609")
        );
        assert_eq!(date_prefix("2025-07-11").as_deref(), Some("20250711"));
        assert_eq!(
            date_prefix("20251202-ndctext.zip").as_deref(),
            Some("20251202")
        );
        assert_eq!(date_prefix("ndctext.zip"), None);
        assert_eq!(date_prefix("123456789.zip"), None);
        assert_eq!(fda_date("2388-01-01"), "2018-01-01");
        assert_eq!(fda_date("12/31/2020"), "2020-12-31");
    }

    #[test]
    fn missing_required_column_is_an_error() {
        let mut b = FdaBuilder::default();
        assert!(
            b.read_file(
                "product.txt",
                "PRODUCTID\tPRODUCTNDC\n0001\t1234-5678\n",
                true,
                false
            )
            .is_err()
        );
        assert!(b.read_file("product.txt", "", true, false).is_err());
    }

    #[test]
    fn decode_ndc_text_handles_latin1_bytes() {
        let bytes = b"DRUG\t\xbfBaryta muriatica".to_vec();
        assert_eq!(decode_ndc_text(bytes), "DRUG\t\u{00BF}Baryta muriatica");
        assert_eq!(
            decode_ndc_text("Prozac® 20mg".as_bytes().to_vec()),
            "Prozac® 20mg"
        );
    }

    #[test]
    fn eleven_digit_forms_pad_the_short_segment() {
        assert_eq!(ndc_11_digit("0777-3105-02").as_deref(), Some("00777310502"));
        assert_eq!(ndc_11_digit("49281-121-65").as_deref(), Some("49281012165"));
        assert_eq!(ndc_11_digit("12345-6789-1").as_deref(), Some("12345678901"));
        assert_eq!(ndc_11_digit("0777-3105"), None);
        assert_eq!(ndc_11_digit("07773105-02"), None);
    }

    #[cfg(feature = "sqlite")]
    mod integration {
        use super::*;
        use crate::backends::SqliteTerminologyBackend;
        use std::io::Write;

        fn count(backend: &SqliteTerminologyBackend, sql: &str) -> i64 {
            backend
                .pool()
                .get()
                .unwrap()
                .query_row(sql, [], |r| r.get(0))
                .unwrap()
        }

        fn make_txt_file() -> tempfile::TempDir {
            let dir = tempfile::Builder::new().prefix("x").tempdir().unwrap();
            let sub = dir.path().join("2025-07-11");
            std::fs::create_dir(&sub).unwrap();
            let mut f = std::fs::File::create(sub.join("product.txt")).unwrap();
            f.write_all(sample_product_txt().as_bytes()).unwrap();
            dir
        }

        fn txt(dir: &tempfile::TempDir) -> std::path::PathBuf {
            dir.path().join("2025-07-11").join("product.txt")
        }

        fn make_zip_file(files: &[(&str, String)]) -> tempfile::NamedTempFile {
            let tmp = tempfile::Builder::new()
                .prefix("20251202-ndctext")
                .suffix(".zip")
                .tempfile()
                .unwrap();
            {
                let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
                for (name, text) in files {
                    zip.start_file(*name, zip::write::SimpleFileOptions::default())
                        .unwrap();
                    zip.write_all(text.as_bytes()).unwrap();
                }
                zip.finish().unwrap();
            }
            tmp
        }

        #[tokio::test]
        async fn dry_run_does_not_write() {
            let backend = SqliteTerminologyBackend::in_memory().unwrap();
            let ctx = TenantContext::system();
            let dir = make_txt_file();
            let stats = import_ndc(&backend, &ctx, &txt(&dir), 500, true)
                .await
                .unwrap();
            assert_eq!(stats.code_systems, 1);
            assert_eq!(stats.concepts, 4);
            assert_eq!(count(&backend, "SELECT COUNT(*) FROM code_systems"), 0);
        }

        #[tokio::test]
        async fn product_file_import_writes_concepts_hierarchy_and_tables() {
            let backend = SqliteTerminologyBackend::in_memory().unwrap();
            let ctx = TenantContext::system();
            let dir = make_txt_file();
            for _ in 0..2 {
                // A re-import replaces, it does not add.
                let stats = import_ndc(&backend, &ctx, &txt(&dir), 1, false)
                    .await
                    .unwrap();
                assert_eq!(stats.concepts, 4);
            }
            let version: String = backend
                .pool()
                .get()
                .unwrap()
                .query_row(
                    "SELECT version FROM code_systems WHERE url = ?1",
                    [NDC_URL],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(version, "20250711");
            // root + 2 types + 4 products
            assert_eq!(count(&backend, "SELECT COUNT(*) FROM concepts"), 7);
            assert_eq!(count(&backend, "SELECT COUNT(*) FROM concept_hierarchy"), 6);
            assert_eq!(count(&backend, "SELECT COUNT(*) FROM ndc_products"), 4);
            let display: String = backend
                .pool()
                .get()
                .unwrap()
                .query_row(
                    "SELECT display FROM concepts WHERE code = '0002-3233'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(display, "Humulin N (product)");
        }

        #[tokio::test]
        async fn missing_file_returns_error() {
            let backend = SqliteTerminologyBackend::in_memory().unwrap();
            let ctx = TenantContext::system();
            let result = import_ndc(
                &backend,
                &ctx,
                Path::new("/nonexistent/product.txt"),
                500,
                false,
            )
            .await;
            assert!(result.is_err());
        }

        /// Packages, their 11-digit forms and FDA's excluded listings
        /// (inactive) come in with the products, as concepts and in the NDC
        /// tables, which answer for the codes.
        #[tokio::test]
        async fn packages_eleven_digit_forms_and_excluded_listings() {
            use crate::ndc::{NdcAnswer, NdcQuery};
            use crate::traits::CodeSystemOperations;
            use crate::types::ValidateCodeRequest;
            let package = format!(
                "{}\n0002-1200_aaa\t0002-1200\t0002-1200-30\t30 CAPSULE in 1 BOTTLE (0002-1200-30) \t19870101\t\tN\tN\n",
                pkg_header()
            );
            let products_excluded = format!(
                "{header}\n49281-121_x\t49281-121\tVACCINE\tFluzone\t\tinfluenza vaccine\tINJECTION\tIM\t20210702\t20231206\tBLA\tBLA1\tSanofi\tflu\t\t\t\t\tD\t\n",
                header = sample_header()
            );
            let packages_excluded = format!(
                "{}\n49281-121_x\t49281-121\t49281-121-65\t10 SYRINGE, GLASS in 1 PACKAGE (49281-121-65) \t20210702\t20231206\tD\tN\n",
                pkg_header()
            );
            let tmp = make_zip_file(&[
                ("product.txt", sample_product_txt()),
                ("package.txt", package),
                ("Products_excluded.txt", products_excluded),
                ("Packages_excluded.txt", packages_excluded),
            ]);
            let backend = SqliteTerminologyBackend::in_memory().unwrap();
            let ctx = TenantContext::system();
            import_ndc(&backend, &ctx, tmp.path(), 2, false)
                .await
                .unwrap();
            for (code, active) in [
                ("0002-1200-30", true),
                ("00002120030", true),
                ("49281-121-65", false),
                ("49281012165", false),
                ("49281-121", false),
            ] {
                let r = CodeSystemOperations::validate_code(
                    &backend,
                    &ctx,
                    ValidateCodeRequest {
                        system: Some(NDC_URL.into()),
                        code: code.into(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                assert!(r.result, "{code}: {r:?}");
                assert_eq!(r.cs_version.as_deref(), Some("20251202"));
                let flagged = count(
                    &backend,
                    &format!(
                        "SELECT COUNT(*) FROM concept_properties cp JOIN concepts c ON c.id = cp.concept_id
                          WHERE c.code = '{code}' AND cp.property = 'status' AND cp.value = 'inactive'"
                    ),
                );
                assert_eq!(flagged == 0, active, "{code}");
            }
            let NdcAnswer::System(Some(sys)) = backend
                .ndc_query(&ctx, NdcQuery::System { version: None })
                .await
                .unwrap()
            else {
                panic!("no NDC tables");
            };
            assert_eq!(sys.version, "20251202");
            let NdcAnswer::Concept(Some(c)) = backend
                .ndc_query(
                    &ctx,
                    NdcQuery::Locate {
                        system_id: sys.system_id.clone(),
                        code: "49281012165".into(),
                    },
                )
                .await
                .unwrap()
            else {
                panic!("not located");
            };
            assert!(c.is_package && !c.active && c.code10 == "49281-121-65");
            assert_eq!(
                c.display(),
                "Fluzone, 10 SYRINGE, GLASS in 1 PACKAGE (49281-121-65) (package)"
            );
        }
    }
}
