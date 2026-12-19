//! The FDA National Drug Code (NDC) as a code system with its own semantics.
//!
//! The NDC importer ([`crate::import::ndc`]) stores every product and package
//! twice: as ordinary concepts (so the generic CodeSystem machinery, the
//! explorer and enumerated value sets work), and in the `ndc_*` tables of
//! [`store`], which keep what NDC means beyond a code and a display:
//!
//! * **product** codes (`0006-5084`) and **package** codes (`0006-5084-01`),
//!   in the three 10-digit configurations 4-4-2, 5-3-2 and 5-4-1;
//! * the **11-digit** (5-4-2, HIPAA) form of every package (`00006508401`).
//!   A few 11-digit codes belong to two packages (a labeler re-issued a code
//!   in another configuration: `49799-0001-1` and `49799-001-01` are both
//!   `49799000101`); the 11-digit code means the package that is active,
//!   then the one seen most recently, then the first imported. The other
//!   package keeps its 10-digit code but not the 11-digit synonym;
//! * whether a code is still listed (**inactive** otherwise: a code that was
//!   valid when a record was made stays a valid, inactive, code);
//! * the FDA marketing **category** (a package's is its product's), product
//!   type, trade name, dose form, route, labeler, generic names, and the FDA
//!   / openFDA properties, named as openFDA names them.
//!
//! [`ops`] answers `$lookup`, `ValueSet/$validate-code` and `$expand` of
//! NDC-only value sets from those tables, with the filters tx.fhir.org
//! defines for NDC:
//!
//! | filter | values |
//! |---|---|
//! | `inactive =` | `true` / `false` — whether the code is no longer listed |
//! | `kind =` | `product` / `package` |
//! | `category =`, `category in` | FDA marketing category (`NDA`, `BLA`, …) |
//! | `code-type =` | `product` / `10-digit` / `11-digit` |
//!
//! An expansion lists products, then packages (in their 10-digit form unless
//! `code-type = 11-digit` asks for the other), each in import order. The
//! version of an NDC distribution is its date, `YYYYMMDD`.

pub mod ops;
pub mod store;

/// The NDC code system.
pub const NDC_URL: &str = "http://hl7.org/fhir/sid/ndc";

/// The name tx.fhir.org reports for the NDC code system in `$lookup`.
pub const NDC_LOOKUP_NAME: &str = "NDC Codes";

/// A stored NDC distribution: the `code_systems` row its tables belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdcSystem {
    /// `code_systems.id`.
    pub system_id: String,
    /// The CodeSystem version (`20261117`).
    pub version: String,
}

/// A product or package, as found by a code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NdcConcept {
    /// The code in the form it was asked for (or listed in): a package found
    /// by its 11-digit code keeps the 11-digit code.
    pub code: String,
    /// Package (`true`) or product.
    pub is_package: bool,
    /// The import key (products and packages are numbered separately).
    pub key: i64,
    /// Still listed.
    pub active: bool,
    /// FDA marketing category (a package's is its product's).
    pub category: String,
    /// The trade name (a product's; a package's is its product's).
    pub trade_name: String,
    /// The proprietary name suffix.
    pub suffix: String,
    /// The package description (empty for a product).
    pub description: String,
    /// A package's 10-digit code (empty for a product).
    pub code10: String,
    /// A package's 11-digit code (empty for a product).
    pub code11: String,
    /// Whether the 11-digit code means this package (see the module docs).
    pub owns_code11: bool,
    /// A package's product code (empty for a product).
    pub product_code: String,
}

impl NdcConcept {
    /// The display tx.fhir.org gives: `LIPFENDRA (product)`,
    /// `LIPFENDRA, 30 TABLET, FILM COATED in 1 BOTTLE (0006-5084-01) (package)`.
    pub fn display(&self) -> String {
        if self.is_package {
            package_display(&self.trade_name, &self.suffix, &self.description)
        } else {
            product_display(&self.trade_name, &self.suffix)
        }
    }

    /// `true` when the code was asked for in its 11-digit form.
    pub fn is_code11_form(&self) -> bool {
        self.is_package && !self.code.contains('-')
    }
}

/// The display of a product: trade name and suffix, then `(product)`.
pub fn product_display(trade_name: &str, suffix: &str) -> String {
    let base = if suffix.is_empty() {
        format!("{trade_name} (product)")
    } else {
        format!("{trade_name} {suffix} (product)")
    };
    base.trim().to_string()
}

/// The display of a package: trade name and suffix, the package
/// description, then `(package)`; runs of white space are one space.
pub fn package_display(trade_name: &str, suffix: &str, description: &str) -> String {
    let mut s = trade_name.to_string();
    if !suffix.is_empty() {
        s.push(' ');
        s.push_str(suffix);
    }
    if !description.is_empty() {
        s.push_str(", ");
        s.push_str(description);
    }
    s.push_str(" (package)");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a product or package carries beyond [`NdcConcept`], for `$lookup`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NdcDetails {
    pub type_name: String,
    pub dose_form: String,
    pub route: String,
    pub company: String,
    pub generics: String,
    /// The FDA / openFDA properties: `(is_package, name, value)`, a package's
    /// own first, then its product's, each in import order.
    pub properties: Vec<(bool, String, String)>,
}

/// Which form of a package code a filter selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageForm {
    /// The hyphenated 10-digit code.
    TenDigit,
    /// The 11-digit code (each listed once, as the package it means).
    ElevenDigit,
}

/// The NDC filters of one value set include (or exclude), combined: every
/// condition must hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterSpec {
    /// Products are selected.
    pub products: bool,
    /// Packages are selected.
    pub packages: bool,
    /// The form packages are written in (and must be asked for in).
    pub form: Option<PackageForm>,
    /// Only active (`Some(true)`) or only inactive codes.
    pub active: Option<bool>,
    /// Each list: the category must be one of these.
    pub categories: Vec<Vec<String>>,
    /// Text filter (`$expand` `filter`): every word, lower case, must occur
    /// in the display or begin the code.
    pub words: Vec<String>,
}

impl Default for FilterSpec {
    fn default() -> Self {
        FilterSpec {
            products: true,
            packages: true,
            form: None,
            active: None,
            categories: Vec::new(),
            words: Vec::new(),
        }
    }
}

impl FilterSpec {
    /// The whole code system: every product and package.
    pub fn all() -> Self {
        Self::default()
    }

    /// Add the compose filter `property op value`; `false` when NDC does not
    /// define it (the spec is then unusable).
    pub fn add(&mut self, property: &str, op: &str, value: &str) -> bool {
        match property {
            "inactive" => {
                if op != "=" {
                    return false;
                }
                let active = match value {
                    "true" => false,
                    "false" => true,
                    _ => return false,
                };
                if self.active.is_some_and(|a| a != active) {
                    // inactive = true and inactive = false: nothing.
                    self.products = false;
                    self.packages = false;
                }
                self.active = Some(active);
                true
            }
            "kind" => {
                if op != "=" {
                    return false;
                }
                match value {
                    "product" => self.packages = false,
                    "package" => self.products = false,
                    _ => return false,
                }
                true
            }
            "category" => {
                let values: Vec<String> = match op {
                    "=" => vec![value.to_string()],
                    "in" => value.split(',').map(|s| s.trim().to_string()).collect(),
                    _ => return false,
                };
                if values.is_empty() || values.iter().any(String::is_empty) {
                    return false;
                }
                self.categories.push(values);
                true
            }
            "code-type" => {
                if op != "=" {
                    return false;
                }
                let form = match value {
                    "product" => {
                        self.packages = false;
                        return true;
                    }
                    "10-digit" => PackageForm::TenDigit,
                    "11-digit" => PackageForm::ElevenDigit,
                    _ => return false,
                };
                self.products = false;
                if self.form.is_some_and(|f| f != form) {
                    // A package is written in one form or the other.
                    self.packages = false;
                }
                self.form = Some(form);
                true
            }
            _ => false,
        }
    }

    /// Whether a located concept is selected (the text filter aside).
    pub fn check(&self, c: &NdcConcept) -> bool {
        if c.is_package {
            if !self.packages {
                return false;
            }
            match self.form {
                Some(PackageForm::TenDigit) if c.is_code11_form() => return false,
                Some(PackageForm::ElevenDigit) if !c.is_code11_form() => return false,
                _ => {}
            }
        } else if !self.products {
            return false;
        }
        if self.active.is_some_and(|a| a != c.active) {
            return false;
        }
        self.categories
            .iter()
            .all(|list| list.contains(&c.category))
    }
}

/// A read of the `ndc_*` tables (see [`store`]).
#[derive(Debug, Clone)]
pub enum NdcQuery {
    /// The stored distribution of `version` (the newest when `None`).
    System { version: Option<String> },
    /// The product or package a code names.
    Locate { system_id: String, code: String },
    /// The details of a located concept.
    Details {
        system_id: String,
        concept: NdcConcept,
    },
    /// How many codes a filter selects.
    Count { system_id: String, spec: FilterSpec },
    /// One page of the codes a filter selects: products, then packages.
    Page {
        system_id: String,
        spec: FilterSpec,
        offset: u64,
        count: u64,
    },
}

/// The answer to an [`NdcQuery`].
#[derive(Debug, Clone)]
pub enum NdcAnswer {
    /// The backend keeps no NDC tables.
    NoStore,
    System(Option<NdcSystem>),
    Concept(Option<NdcConcept>),
    Details(Option<NdcDetails>),
    Count(u64),
    Page(Vec<NdcConcept>),
}

/// One product row for [`store`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProductRow {
    pub key: i64,
    pub code: String,
    pub active: bool,
    pub type_name: String,
    pub trade_name: String,
    pub suffix: String,
    pub dose_form: String,
    pub route: String,
    pub category: String,
    pub company: String,
    pub generics: String,
}

/// One package row for [`store`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageRow {
    pub key: i64,
    pub product_key: i64,
    pub code: String,
    pub code11: String,
    pub owns_code11: bool,
    pub active: bool,
    pub description: String,
}

/// One FDA / openFDA property of a product or package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyRow {
    pub is_package: bool,
    pub key: i64,
    pub name: String,
    pub value: String,
}

/// The NDC tables of one distribution, as the importer hands them to the
/// backend (`BundleImportBackend::import_ndc_tables`).
#[derive(Debug, Clone, Default)]
pub struct NdcTables {
    pub products: Vec<ProductRow>,
    pub packages: Vec<PackageRow>,
    pub properties: Vec<PropertyRow>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(code: &str, active: bool, category: &str) -> NdcConcept {
        NdcConcept {
            code: code.into(),
            is_package: true,
            key: 1,
            active,
            category: category.into(),
            trade_name: "X".into(),
            suffix: String::new(),
            description: String::new(),
            code10: String::new(),
            code11: String::new(),
            owns_code11: true,
            product_code: String::new(),
        }
    }

    #[test]
    fn displays_follow_tx_fhir_org() {
        assert_eq!(product_display("LIPFENDRA", ""), "LIPFENDRA (product)");
        assert_eq!(
            product_display("Humalog", "Mix75/25"),
            "Humalog Mix75/25 (product)"
        );
        assert_eq!(
            package_display(
                "LIPFENDRA",
                "",
                "30 TABLET, FILM COATED in 1 BOTTLE (0006-5084-01)"
            ),
            "LIPFENDRA, 30 TABLET, FILM COATED in 1 BOTTLE (0006-5084-01) (package)"
        );
        assert_eq!(
            package_display("A", "B", "  1  VIAL "),
            "A B, 1 VIAL (package)"
        );
    }

    #[test]
    fn filters_combine() {
        let mut spec = FilterSpec::all();
        assert!(spec.add("kind", "=", "package"));
        assert!(spec.add("category", "=", "BLA"));
        assert!(spec.add("inactive", "=", "false"));
        assert!(spec.check(&pkg("0002-0213-01", true, "BLA")));
        assert!(spec.check(&pkg("00002021301", true, "BLA")));
        assert!(!spec.check(&pkg("0002-0213-01", false, "BLA")));
        assert!(!spec.check(&pkg("0002-0213-01", true, "NDA")));
        let mut product = pkg("0002-0213", true, "BLA");
        product.is_package = false;
        assert!(!spec.check(&product));
    }

    #[test]
    fn code_type_forms() {
        let mut ten = FilterSpec::all();
        assert!(ten.add("code-type", "=", "10-digit"));
        assert!(ten.check(&pkg("0006-5084-01", true, "NDA")));
        assert!(!ten.check(&pkg("00006508401", true, "NDA")));
        let mut both = ten.clone();
        assert!(both.add("code-type", "=", "11-digit"));
        assert!(!both.packages && !both.products);
    }

    #[test]
    fn unknown_filters_are_refused() {
        let mut spec = FilterSpec::all();
        assert!(!spec.add("inactive", "in", "true"));
        assert!(!spec.add("kind", "=", "box"));
        assert!(!spec.add("category", "in", "NDA,,BLA"));
        assert!(!spec.add("concept", "is-a", "0006-5084"));
        assert!(spec.add("category", "in", "NDA, BLA"));
        assert_eq!(
            spec.categories,
            vec![vec!["NDA".to_string(), "BLA".to_string()]]
        );
    }
}
