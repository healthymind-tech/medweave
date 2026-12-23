//! Built-in code systems: public, finite external code systems that FHIR core
//! value sets bind to with **required** strength and that no FHIR package
//! carries, shipped inside HTS so they answer out of the box.
//!
//! | System | Bound by (R4 / R4B / R5) | Content | Source |
//! |---|---|---|---|
//! | `urn:iso:std:iso:4217` | `currencies`: `Money.currency`, R5 `Account.currency` | current codes, plus the withdrawn codes the reference servers still know (as `retired`) | ISO 4217 lists one and three (SIX, the maintenance agency) |
//! | `urn:iso:std:iso:3166` | `country`: R4B/R5 `SubstanceDefinition.sourceMaterial.countryOfOrigin`, and IG profiles | alpha-2, alpha-3 and numeric codes, user-assigned codes, withdrawn codes (`inactive`); version `2018` as tx.fhir.org serves it | the HL7 tx-ecosystem test suite's recording of tx.fhir.org |
//! | `https://www.iana.org/time-zones` | `timezones`: the R4/R4B `tz-code` extension, R5 `Appointment.recurrenceTemplate.timezone` | zone and link names | IANA tz database (public domain) |
//!
//! The grammar-based systems those bindings also use (UCUM, BCP 13 media
//! types, BCP 47 language tags) are judged in code instead (`ucum`,
//! `bcp13`/`mimetypes`, `bcp47`); terminologies that need a licence are never
//! built in.
//!
//! The tables live under `src/data/` and are regenerated from their sources by
//! `crates/hts/scripts/gen-builtin-systems.py`; each file's header names its
//! source and date.
//!
//! The code systems are written to the store as ordinary `content: complete`
//! CodeSystem resources (unranked provenance, so an operator's own import of
//! the same `url|version` replaces them), once per store and again whenever
//! the tables change: [`crate::bootstrap`] calls [`seed`] on every writable
//! start, before the bootstrap directory, and records the bundle's hash in the
//! `bootstrap_imports` ledger under [`LEDGER_KEY`]. Every operation then
//! treats them like any other stored code system — `$validate-code`,
//! `$lookup`, `$expand`, filters, text search, supplements — and a client
//! asking `CodeSystem?url=…` sees a `complete` code system, which is how the
//! HFS validator tells a real "not in the value set" from "cannot check".
//! Deleting one through the API sticks until the tables change.

use serde_json::{Value, json};

/// The ISO 4217 currency code system.
pub const ISO_4217: &str = "urn:iso:std:iso:4217";
/// The ISO 3166 country code system.
pub const ISO_3166: &str = "urn:iso:std:iso:3166";
/// The IANA time zone code system.
pub const IANA_TIME_ZONES: &str = "https://www.iana.org/time-zones";

/// The `bootstrap_imports` ledger key under which the seeded bundle's hash is
/// recorded (not a file name: the ledger also holds migration sentinels).
pub const LEDGER_KEY: &str = "builtin:code-systems";

const ISO_4217_TSV: &str = include_str!("data/iso4217.tsv");
const ISO_3166_TSV: &str = include_str!("data/iso3166.tsv");
const IANA_TIME_ZONES_TXT: &str = include_str!("data/iana-time-zones.txt");

const STATUS_PROPERTY_URI: &str = "http://hl7.org/fhir/concept-properties#status";

/// The `# version\t<v>` header line of a data table.
fn table_version(table: &str) -> Option<&str> {
    table
        .lines()
        .take_while(|l| l.starts_with('#'))
        .find_map(|l| l.strip_prefix("# version\t"))
        .map(str::trim)
}

/// The data rows of a table: not blank, not a `#` comment.
fn rows(table: &str) -> impl Iterator<Item = Vec<&str>> {
    table
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| l.split('\t').collect())
}

fn status_property() -> Value {
    json!({
        "code": "status",
        "uri": STATUS_PROPERTY_URI,
        "description": "The status of the code",
        "type": "code"
    })
}

/// ISO 4217 as a `content: complete` CodeSystem.
pub fn iso_4217() -> Value {
    let concepts: Vec<Value> = rows(ISO_4217_TSV)
        .map(|f| {
            let (code, minor, status, display, iso_name) = (f[0], f[1], f[2], f[3], f[4]);
            let mut c = json!({ "code": code, "display": display });
            if iso_name != display {
                c["designation"] = json!([{ "language": "en", "value": iso_name }]);
            }
            let mut props = Vec::new();
            if let Ok(n) = minor.parse::<i64>() {
                props.push(json!({ "code": "decimals", "valueInteger": n }));
            }
            if status != "active" {
                props.push(json!({ "code": "status", "valueCode": status }));
            }
            if !props.is_empty() {
                c["property"] = Value::Array(props);
            }
            c
        })
        .collect();
    let version = table_version(ISO_4217_TSV);
    json!({
        "resourceType": "CodeSystem",
        "id": "iso4217",
        "url": ISO_4217,
        "version": version,
        "name": "Iso4217Currencies",
        "title": "ISO 4217 Currency Codes",
        "status": "active",
        "experimental": false,
        "publisher": "ISO (built into HTS from the lists of SIX, the ISO 4217 maintenance agency)",
        "description": format!(
            "The three-letter alphabetic codes of ISO 4217 (list one, published {}), plus the \
             withdrawn codes the reference terminology servers still know, as retired. Built \
             into HTS.",
            version.unwrap_or("?")
        ),
        "caseSensitive": true,
        "content": "complete",
        "count": concepts.len(),
        "property": [
            {"code": "decimals", "description": "The number of digits after the decimal \
              separator (ISO 4217 minor units); absent where not applicable", "type": "integer"},
            status_property()
        ],
        "concept": concepts
    })
}

/// ISO 3166 (version 2018, as tx.fhir.org serves it) as a `content: complete`
/// CodeSystem. User-assigned codes carry the placeholder display
/// `User-assigned` ([`crate::extension_codes`] gives them their behaviour).
pub fn iso_3166() -> Value {
    let concepts: Vec<Value> = rows(ISO_3166_TSV)
        .map(|f| {
            let (code, status, display) = (f[0], f[1], f[2]);
            let mut c = json!({ "code": code, "display": display });
            if status != "active" {
                c["property"] = json!([{ "code": "status", "valueCode": status }]);
            }
            c
        })
        .collect();
    json!({
        "resourceType": "CodeSystem",
        "id": "iso3166",
        "url": ISO_3166,
        "version": table_version(ISO_3166_TSV),
        "name": "Iso3166CountryCodes",
        "title": "ISO 3166 Country Codes",
        "status": "active",
        "experimental": false,
        "publisher": "ISO (built into HTS)",
        "description": "ISO 3166-1 alpha-2, alpha-3 and numeric country codes, the \
            user-assigned codes, and withdrawn codes (inactive), as tx.fhir.org serves them. \
            Built into HTS.",
        "caseSensitive": true,
        "content": "complete",
        "count": concepts.len(),
        "property": [status_property()],
        "concept": concepts
    })
}

/// The IANA time zone names as a `content: complete` CodeSystem.
pub fn iana_time_zones() -> Value {
    let concepts: Vec<Value> = rows(IANA_TIME_ZONES_TXT)
        .map(|f| json!({ "code": f[0], "display": f[0] }))
        .collect();
    let version = table_version(IANA_TIME_ZONES_TXT);
    json!({
        "resourceType": "CodeSystem",
        "id": "iana-time-zones",
        "url": IANA_TIME_ZONES,
        "version": version,
        "name": "IanaTimeZones",
        "title": "IANA Time Zone Database",
        "status": "active",
        "experimental": false,
        "publisher": "IANA (built into HTS)",
        "description": format!(
            "The zone and link names of the IANA time zone database, release {}. Built into HTS.",
            version.unwrap_or("?")
        ),
        "caseSensitive": true,
        "content": "complete",
        "count": concepts.len(),
        "concept": concepts
    })
}

/// Every built-in code system.
pub fn code_systems() -> Vec<Value> {
    vec![iso_4217(), iso_3166(), iana_time_zones()]
}

/// The built-in code systems as a FHIR `collection` Bundle (JSON bytes).
pub fn bundle() -> Vec<u8> {
    let entry: Vec<Value> = code_systems()
        .into_iter()
        .map(|cs| json!({ "resource": cs }))
        .collect();
    serde_json::to_vec(&json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": entry
    }))
    .expect("built-in bundle serializes")
}

/// SHA-256 (hex) of `data`: the ledger signature of a bundle.
pub fn signature(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Write the built-in code systems to the store unless the ledger shows this
/// exact bundle was already written. Called by the bootstrap sync (see the
/// module docs); a failure is logged by the caller and does not stop the
/// server.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub async fn seed(
    tracker: &crate::bootstrap::BootstrapTracker<'_>,
    backend: &dyn crate::import::BundleImportBackend,
) -> anyhow::Result<bool> {
    let data = bundle();
    let hash = signature(&data);
    if tracker
        .imported_hash(LEDGER_KEY)
        .await?
        .is_some_and(|h| h == hash)
    {
        return Ok(false);
    }
    let ctx = helios_persistence::tenant::TenantContext::system();
    let stats = backend
        .import_bundle(&ctx, &data)
        .await
        .map_err(|e| anyhow::anyhow!("built-in code systems: {e}"))?;
    if !stats.errors.is_empty() {
        anyhow::bail!(
            "built-in code systems: {} import error(s), first: {}",
            stats.errors.len(),
            stats.errors[0]
        );
    }
    tracker
        .record(LEDGER_KEY, &hash, data.len() as i64, None, "")
        .await?;
    tracing::info!(
        code_systems = stats.code_systems,
        concepts = stats.concepts,
        "built-in code systems written (ISO 4217, ISO 3166, IANA time zones)"
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn concept<'a>(cs: &'a Value, code: &str) -> Option<&'a Value> {
        cs["concept"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["code"] == code)
    }

    #[test]
    fn tables_have_versions_and_no_malformed_rows() {
        assert_eq!(table_version(ISO_4217_TSV), Some("2026-09-17"));
        assert_eq!(table_version(ISO_3166_TSV), Some("2018"));
        assert!(table_version(IANA_TIME_ZONES_TXT).is_some());
        assert!(rows(ISO_4217_TSV).all(|f| f.len() == 5));
        assert!(rows(ISO_3166_TSV).all(|f| f.len() == 3));
        assert!(rows(IANA_TIME_ZONES_TXT).all(|f| f.len() == 1));
    }

    #[test]
    fn iso_4217_has_current_and_retired_codes() {
        let cs = iso_4217();
        assert_eq!(cs["content"], "complete");
        let usd = concept(&cs, "USD").unwrap();
        assert_eq!(usd["display"], "United States dollar");
        assert_eq!(usd["designation"][0]["value"], "US Dollar");
        assert_eq!(usd["property"][0]["valueInteger"], 2);
        assert_eq!(concept(&cs, "TWD").unwrap()["display"], "New Taiwan dollar");
        assert_eq!(
            concept(&cs, "JPY").unwrap()["property"][0]["valueInteger"],
            0
        );
        // Withdrawn (list three) but still known: retired.
        let hrk = concept(&cs, "HRK").unwrap();
        assert_eq!(hrk["property"][0]["valueCode"], "retired");
        // "No currency" is a real code; a made-up one is not.
        assert!(concept(&cs, "XXX").is_some());
        assert!(concept(&cs, "XXX-bogus").is_none());
        // Long-gone codes are not resurrected.
        assert!(concept(&cs, "DEM").is_none());
        let codes = cs["concept"].as_array().unwrap();
        assert_eq!(cs["count"], codes.len());
        assert!(codes.len() > 170, "{}", codes.len());
    }

    #[test]
    fn iso_3166_matches_the_reference_server() {
        let cs = iso_3166();
        assert_eq!(cs["version"], "2018");
        assert_eq!(cs["concept"].as_array().unwrap().len(), 815);
        assert_eq!(
            concept(&cs, "TW").unwrap()["display"],
            "Taiwan, Province of China"
        );
        assert_eq!(
            concept(&cs, "TWN").unwrap()["display"],
            "Taiwan, Province of China"
        );
        assert!(concept(&cs, "158").is_some());
        assert_eq!(concept(&cs, "XY").unwrap()["display"], "User-assigned");
        assert_eq!(
            concept(&cs, "AN").unwrap()["property"][0]["valueCode"],
            "inactive"
        );
    }

    #[test]
    fn time_zones_include_zones_and_links() {
        let cs = iana_time_zones();
        assert!(concept(&cs, "Asia/Taipei").is_some());
        assert!(concept(&cs, "UTC").is_some());
        // A backward-compatible link name.
        assert!(concept(&cs, "US/Eastern").is_some());
        assert!(concept(&cs, "Mars/Olympus_Mons").is_none());
    }

    #[test]
    fn bundle_parses_and_signature_is_stable() {
        let data = bundle();
        let parsed = crate::import::bundle_parser::parse_bundle(&data).unwrap();
        assert_eq!(parsed.code_systems.len(), 3);
        assert_eq!(signature(&data), signature(&bundle()));
        assert_eq!(signature(&data).len(), 64);
    }
}
