//! Primitive value validation: JSON type-class, range and regex checks.
//!
//! Runs when a primitive-type schema is a member of a node's cooperative
//! set. The type class comes from the primitive's declared `type` (falling
//! back to `name`); the regex is the FHIR spec pattern carried into the
//! packs by the converter. Upstream conformance fixtures declare primitives
//! as bare `{kind: "primitive-type"}` — no type, no regex — so neither
//! check can fire there and the exact-match contract is unaffected.
//!
//! FHIR spec regexes are implicitly anchored: they must match the whole
//! value, so patterns are compiled as `^(?:...)$`.
//!
//! # Why the shorthand classes are compiled as ASCII
//!
//! The regexes are not the authority on what a primitive may hold. FHIR says
//! so outright: "The regexes are provided to assist with tooling, but are
//! informative, not normative." The normative definition of `string` is "a
//! sequence of Unicode characters", capped at 1,048,576 characters, with prose
//! that it SHOULD NOT carry code points below 32 other than tab, CR and LF.
//!
//! Rust's `regex` makes `\s`/`\S` Unicode-aware, which put the engine at odds
//! with that normative text: U+00A0 (non-breaking space) is Unicode whitespace,
//! so it matched neither the literal `[ \r\n\t]` branch nor `\S` in the R4/R4B
//! `string`/`markdown` pattern `[ \r\n\t\S]+`, and a plainly valid FHIR string
//! was reported invalid (issue #425). `code` (`[^\s]+...`, every version) had
//! the same defect: FHIR's "no whitespace other than single spaces" means XML
//! whitespace, and U+00A0 is deliberately not in that set.
//!
//! Compiling with `unicode(false)` restores the intended reading. Because that
//! flag on the `&str` engine rejects any program that could match invalid UTF-8
//! (which `\S`/`[^\s]` can), the patterns are compiled on the `regex::bytes`
//! engine and matched against the value's UTF-8 bytes. The value always comes
//! from `Value::as_str()`, so it is always valid UTF-8.
//!
//! ## The invariant this relies on
//!
//! Byte matching with ASCII classes is only equivalent to codepoint matching
//! because of two properties, which hold across every primitive pattern shipped
//! in all four packs:
//!
//! - `\s` and `\S` are the only shorthand classes that appear. Nothing uses
//!   `.`, `\d`, `\w`, a backreference, or a lookaround.
//! - Every bounded quantifier (`id`'s `{1,64}`, `base64Binary`'s `{4}`, the
//!   date/time and uuid groups) is applied to an explicit ASCII class, where
//!   one byte is one character, so the counts cannot drift.
//!
//! Note that this is *not* strict XSD semantics, and should not be described as
//! such. XSD defines only `\s` as ASCII (`[#x20#x9#xD#xA]`); its `\d` is
//! `\p{Nd}` and its `\w` is Unicode-aware, both of which `unicode(false)`
//! narrows to ASCII. Rust's ASCII `\s` is also `[\t\n\v\f\r ]`, which is wider
//! than XSD's by VT and FF. Neither divergence is reachable through the shipped
//! patterns — that is exactly what the invariant above asserts — but a pack
//! carrying a `\d`/`\w` pattern in some future primitive would land outside it,
//! so the invariant has to be rechecked when the packs change.

use super::errors::{self, ErrorKind, Severity};
use super::walk::WalkCtx;
use crate::schema::FhirSchema;
use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

/// Validate a data value against a primitive-type schema. `Null` is skipped:
/// legal as a sidecar-array gap, and shape errors are reported elsewhere.
pub(super) fn validate_primitive(ctx: &mut WalkCtx<'_>, schema: &FhirSchema, data: &Value) {
    if data.is_null() || data.is_array() {
        return;
    }
    let Some(type_name) = schema.type_.as_deref().or(schema.name.as_deref()) else {
        return; // bare fixture primitive — nothing to check against
    };

    if let Some(expected) = expected_json_class(type_name)
        && !expected.matches(data)
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            errors::msg_primitive_type(type_name, errors::json_type_name(data)),
        );
        return;
    }

    // FHIR JSON has no empty strings: a primitive without a value is
    // absent (or carried by its `_name` sidecar).
    if data.as_str() == Some("") {
        ctx.error(
            ErrorKind::PrimitiveValue,
            "value cannot be empty".to_string(),
        );
        if ctx.empty_primitive_breaks_ele1() {
            // Neither a value nor children (`url=""` in XML): ele-1 too,
            // as the HL7 validator reports it.
            ctx.error(
                ErrorKind::FhirpathConstraint,
                "Constraint failed: ele-1: 'All FHIR elements must have a @value or children'"
                    .to_string(),
            );
        }
        return;
    }

    // FHIR caps strings at 1 MB (`base64Binary` and `xhtml` excepted).
    if let Some(s) = data.as_str()
        && s.len() > MAX_STRING_BYTES
        && !matches!(type_name, "base64Binary" | "xhtml")
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            format!(
                "value is longer than permitted maximum length of 1 MB ({MAX_STRING_BYTES} bytes)"
            ),
        );
        return;
    }

    if let Some((min, max)) = integer_range(type_name)
        && let Some(value) = data
            .as_i64()
            .map(i128::from)
            .or_else(|| data.as_u64().map(i128::from))
        && !(i128::from(min)..=i128::from(max)).contains(&value)
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            errors::msg_primitive_range(type_name, value, min, max),
        );
        return;
    }

    if type_name == "integer64" {
        validate_integer64(ctx, data);
        return;
    }

    // base64Binary: whitespace is tolerated with a warning in every release
    // (R4's pattern allows it, R5's does not; the HL7 validator accepts it
    // everywhere: line-wrapped base64 from v2 and CDA documents is common),
    // and what remains must be base64.
    if type_name == "base64Binary"
        && let Some(s) = data.as_str()
    {
        let compact: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        if !is_base64(&compact) {
            ctx.error(
                ErrorKind::PrimitiveValue,
                errors::msg_primitive_regex(type_name, s),
            );
        } else if compact.len() != s.len() {
            ctx.error_with_severity(
                ErrorKind::PrimitiveValue,
                "Base64 encoded values SHOULD not contain any whitespace (per RFC 4648)"
                    .to_string(),
                Severity::Warning,
            );
        }
        return;
    }

    if let Some(pattern) = &schema.regex
        && let Some(s) = data.as_str()
        && let Some(re) = compiled(pattern)
        && !re.is_match(s.as_bytes())
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            errors::msg_primitive_regex(type_name, s),
        );
        return;
    }

    // A `urn:uuid:` names a UUID, written in lower case (the `uuid` type's
    // own pattern says so; a `uri`, `url` or `canonical` is held to it too,
    // as the HL7 validator does).
    if matches!(type_name, "uri" | "url" | "canonical")
        && let Some(uuid) = data.as_str().and_then(|s| s.strip_prefix("urn:uuid:"))
        && !is_lowercase_uuid(uuid)
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            format!("UUIDs must be valid and lowercase ({uuid})"),
        );
        return;
    }

    // A canonical names a resource by its canonical URL: absolute, or a
    // `#fragment` to a contained resource ("Library/x" is neither; the HL7
    // validator rejects it).
    if type_name == "canonical"
        && let Some(url) = data.as_str()
        && !url.starts_with('#')
        && !has_scheme(url)
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            format!(
                "Canonical URLs must be absolute URLs if they are not fragment references ({url})"
            ),
        );
        return;
    }

    if let Some(severity) = ctx.hl7_urls
        && matches!(type_name, "uri" | "url")
        && let Some(url) = data.as_str()
        && hl7_url_names_nothing(ctx, url)
        && !url_check_exempt_path(&ctx.path.render_dotted())
    {
        ctx.error_with_severity(
            ErrorKind::UrlUnresolved,
            errors::msg_url_unresolved(url),
            severity,
        );
    }

    if let Some(s) = data.as_str()
        && has_leap_second(type_name, s)
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            errors::msg_primitive_leap_second(type_name, s),
        );
    }
}

/// `integer64` is a signed 64-bit value. FHIR JSON carries it as a string
/// (`[0]|[-+]?[1-9][0-9]*`); a JSON number is tolerated as well, because the
/// typed model reads both forms and writes the number form, so a resource that
/// went through it (an XML body, for one) arrives that way. Either form must
/// fit an `i64`: the typed model cannot hold more.
fn validate_integer64(ctx: &mut WalkCtx<'_>, data: &Value) {
    const TYPE: &str = "integer64";
    let (min, max) = (i64::MIN, i64::MAX);
    match data {
        Value::String(s) => {
            let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
            let well_formed = s == "0"
                || (!digits.is_empty()
                    && !digits.starts_with('0')
                    && digits.bytes().all(|b| b.is_ascii_digit()));
            if !well_formed {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    errors::msg_primitive_regex(TYPE, s),
                );
            } else if s.parse::<i64>().is_err() {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    errors::msg_primitive_range_text(TYPE, s, min, max),
                );
            }
        }
        // The class check let through an integer-class number only.
        _ => {
            if data.as_i64().is_none() {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    errors::msg_primitive_range_text(TYPE, &data.to_string(), min, max),
                );
            }
        }
    }
}

/// Whether a `dateTime`, `instant` or `time` value has a seconds field of 60.
///
/// The spec regexes admit a leap second, and so does the regex check above,
/// but the typed model refuses one. A resource carrying it cannot be parsed
/// for FHIRPath evaluation, so it is reported here, at the value, rather than
/// as an unparseable resource.
fn has_leap_second(type_name: &str, value: &str) -> bool {
    let time = match type_name {
        "time" => value,
        "dateTime" | "instant" => match value.split_once('T') {
            Some((_, time)) => time,
            None => return false,
        },
        _ => return false,
    };
    // hh:mm:ss — the seconds are the two characters after the second colon.
    time.split(':')
        .nth(2)
        .is_some_and(|seconds| seconds.starts_with("60"))
}

/// Whether `s` is base64 as the HL7 validator judges a base64Binary: the
/// RFC 4648 alphabet and `=`, in groups of four. Misplaced padding is left
/// to the decoding checks (an Attachment's data is decoded and reported
/// there), as in the HL7 validator, which reports it once.
fn is_base64(s: &str) -> bool {
    s.len().is_multiple_of(4)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// Whether `url` starts with a URI scheme (`http:`, `urn:`, `mailto:` ...).
fn has_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `8-4-4-4-12` lower-case hex digits.
fn is_lowercase_uuid(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A uri in the HL7 FHIR namespace that the HL7 validator cannot resolve
/// whatever packages are loaded (`StandAloneValidatorFetcher.resolveURL`:
/// no path segment names a resource type, so there is no base URL to look a
/// package up by, and an `http://hl7.org/fhir…` url without one is not
/// found). Known non-definition namespaces are exempt as there: `sid/`
/// identifier systems, the spec's mapping URIs, FHIRPath type URLs, and the
/// legacy `v2/` / `v3/` code system URLs.
fn hl7_url_names_nothing(ctx: &WalkCtx<'_>, url: &str) -> bool {
    if !url.starts_with("http://hl7.org/fhir") {
        return false;
    }
    let url = url.split('|').next().unwrap_or(url);
    const KNOWN: &[&str] = &[
        "http://hl7.org/fhir/auditevent",
        "http://hl7.org/fhir/composition",
        "http://hl7.org/fhir/consent",
        "http://hl7.org/fhir/documentreference",
        "http://hl7.org/fhir/fivews",
        "http://hl7.org/fhir/interface",
        "http://hl7.org/fhir/logical",
        "http://hl7.org/fhir/object-implementation",
        "http://hl7.org/fhir/provenance",
        "http://hl7.org/fhir/rr",
        "http://hl7.org/fhir/w5",
        "http://hl7.org/fhir/workflow",
    ];
    if KNOWN.contains(&url)
        || url.starts_with("http://hl7.org/fhirpath/System.")
        || url.starts_with("http://hl7.org/fhir/sid/")
        || url.starts_with("http://hl7.org/fhir/v2/")
        || url.starts_with("http://hl7.org/fhir/v3/")
    {
        return false;
    }
    // `findBaseUrl`: the base is everything before the first segment that
    // names a resource type. Without one, the url names nothing.
    let resolver = ctx.resolver();
    let segments: Vec<&str> = url.split('/').collect();
    let Some(index) = segments
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(i, segment)| {
            (segment.starts_with(|c: char| c.is_ascii_uppercase())
                && resolver
                    .resolve(segment)
                    .is_some_and(|s| crate::editor::is_resource(&s)))
            .then_some(i)
        })
    else {
        // No base. Canonical resources of the core spec and of packages
        // live one or two segments below `…/fhir` (`…/fhir/concept-properties`,
        // a CodeSystem; a package canonical `…/fhir/us/core`), and the HL7
        // validator resolves those through its loaded packages, which this
        // walk cannot see — so only a deeper url is judged: no package
        // defines anything there.
        let bare = url.split(['#', '?']).next().unwrap_or(url);
        let depth = bare
            .strip_prefix("http://hl7.org/fhir")
            .map(|rest| rest.split('/').filter(|s| !s.is_empty()).count());
        return depth.is_some_and(|d| d > 2);
    };
    // With a base, the HL7 validator looks a package up by it and fails
    // when no package has that canonical. A package canonical is
    // `http://hl7.org/fhir` (core), `…/fhir/<code>`, `…/fhir/<realm>/<code>`
    // or a version url `…/fhir/<n.n>`; a deeper base is no package.
    let base = segments[..index].join("/");
    let below_fhir = base
        .strip_prefix("http://hl7.org/fhir")
        .map(|rest| rest.split('/').filter(|s| !s.is_empty()).count());
    below_fhir.is_some_and(|depth| depth > 2)
}

/// Elements whose uri is checked elsewhere or is a definition, not a
/// reference: `system` (code systems are resolved by the terminology pass;
/// identifier and quantity systems are namespaces), extension urls, a
/// resource's own canonical `url`, `fullUrl`, and `meta.source` (a hint in
/// the HL7 validator).
fn url_check_exempt_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split('.').collect();
    let n = segments.len();
    let last = segments[n - 1];
    let parent = if n >= 2 { segments[n - 2] } else { "" };
    let grandparent = if n >= 3 { segments[n - 3] } else { "" };
    match last {
        "system" | "fullUrl" | "implicitRules" => true,
        "source" => parent == "meta",
        "url" => {
            n == 2
                || parent == "resource"
                || (parent.bytes().all(|b| b.is_ascii_digit())
                    && matches!(grandparent, "extension" | "modifierExtension" | "contained"))
        }
        _ => false,
    }
}

/// The HL7 validator's limit on a string value (FHIR: 1,048,576).
const MAX_STRING_BYTES: usize = 1024 * 1024;

/// The JSON type class a FHIR primitive requires.
#[derive(Clone, Copy)]
enum JsonClass {
    Boolean,
    Integer,
    /// `integer64`: a JSON string, or an integer-class JSON number.
    Integer64,
    Number,
    String,
}

impl JsonClass {
    fn matches(self, v: &Value) -> bool {
        match self {
            JsonClass::Boolean => v.is_boolean(),
            JsonClass::Integer => v.as_number().is_some_and(|n| n.is_i64() || n.is_u64()),
            JsonClass::Integer64 => v.is_string() || JsonClass::Integer.matches(v),
            JsonClass::Number => v.is_number(),
            JsonClass::String => v.is_string(),
        }
    }
}

/// The range of the 32-bit integer primitives: `integer` is a signed 32-bit
/// value, `positiveInt` 1 to its maximum and `unsignedInt` 0 to it. A value
/// past it is invalid FHIR, and the typed model, which stores these as `i32`,
/// cannot hold it.
fn integer_range(type_name: &str) -> Option<(i64, i64)> {
    let max = i64::from(i32::MAX);
    Some(match type_name {
        "integer" => (i64::from(i32::MIN), max),
        "positiveInt" => (1, max),
        "unsignedInt" => (0, max),
        _ => return None,
    })
}

fn expected_json_class(type_name: &str) -> Option<JsonClass> {
    Some(match type_name {
        "boolean" => JsonClass::Boolean,
        "integer" | "positiveInt" | "unsignedInt" => JsonClass::Integer,
        "integer64" => JsonClass::Integer64,
        "decimal" => JsonClass::Number,
        // Everything else — string, uri, code, dateTime, base64Binary, ... —
        // is a JSON string. Unknown primitive names get no class check.
        "string" | "uri" | "url" | "canonical" | "oid" | "uuid" | "id" | "code" | "markdown"
        | "base64Binary" | "instant" | "date" | "dateTime" | "time" | "xhtml" => JsonClass::String,
        _ => return None,
    })
}

/// Longest pattern, in bytes, the bounded cache will compile. The longest
/// pattern in the core packs is about 200 bytes.
const MAX_PATTERN_LEN: usize = 1024;

/// How many patterns the bounded cache holds before it evicts the least
/// recently used one.
const MAX_CACHED_PATTERNS: usize = 128;

/// Ceiling on one compiled program in the bounded cache. A pattern that
/// compiles to more is skipped, like an invalid one.
const COMPILED_SIZE_LIMIT: usize = 256 * 1024;

/// Ceiling on the lazy-DFA cache each bounded-cache regex may grow while
/// matching.
const DFA_SIZE_LIMIT: usize = 256 * 1024;

type Compiled = Option<Arc<Regex>>;

/// Patterns are compiled on the byte engine with `unicode(false)`, so `\s`/`\S`
/// are ASCII; see the module docs for why, and for the invariant over the
/// shipped patterns that makes byte matching equivalent. Every pattern is
/// compiled under the same flag set, so the pattern text alone is a total
/// cache key.
fn anchored(pattern: &str) -> RegexBuilder {
    let mut builder = RegexBuilder::new(&format!("^(?:{pattern})$"));
    builder.unicode(false);
    builder
}

/// Compile a pattern the core packs ship, under the `regex` crate's default
/// limits.
fn compile_core(pattern: &str) -> Compiled {
    anchored(pattern).build().ok().map(Arc::new)
}

/// Compile a pattern of unknown origin: refused when it is longer than
/// [`MAX_PATTERN_LEN`] or compiles to more than [`COMPILED_SIZE_LIMIT`].
fn compile_bounded(pattern: &str) -> Compiled {
    if pattern.len() > MAX_PATTERN_LEN {
        return None;
    }
    anchored(pattern)
        .size_limit(COMPILED_SIZE_LIMIT)
        .dfa_size_limit(DFA_SIZE_LIMIT)
        .build()
        .ok()
        .map(Arc::new)
}

/// The core packs' patterns, compiled once and kept for the life of the
/// process. Only [`pin_core_pattern`] writes here, so the set is as large as
/// the embedded packs make it and no larger.
fn pinned() -> &'static RwLock<HashMap<String, Compiled>> {
    static PINNED: OnceLock<RwLock<HashMap<String, Compiled>>> = OnceLock::new();
    PINNED.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Compile a core-pack pattern and keep it outside the bounded cache. Called
/// while an embedded pack is loaded.
pub(crate) fn pin_core_pattern(pattern: &str) {
    pinned()
        .write()
        .expect("pinned regex lock")
        .entry(pattern.to_string())
        .or_insert_with(|| compile_core(pattern));
}

struct CacheEntry {
    regex: Compiled,
    last_used: AtomicU64,
}

/// A least-recently-used cache of compiled patterns with a fixed capacity.
///
/// Holds every pattern that is not a pinned core one, which includes the
/// patterns of StructureDefinitions a tenant stored. A pattern that does not
/// compile is held as a miss, so it is not recompiled on every value.
struct PatternCache {
    capacity: usize,
    clock: AtomicU64,
    entries: RwLock<HashMap<String, CacheEntry>>,
}

impl PatternCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            clock: AtomicU64::new(0),
            entries: RwLock::new(HashMap::new()),
        }
    }

    fn get_or_compile(&self, pattern: &str) -> Compiled {
        if pattern.len() > MAX_PATTERN_LEN {
            return None;
        }
        let now = self.clock.fetch_add(1, Ordering::Relaxed);
        if let Some(entry) = self.entries.read().expect("regex cache lock").get(pattern) {
            entry.last_used.store(now, Ordering::Relaxed);
            return entry.regex.clone();
        }

        let regex = compile_bounded(pattern);
        let mut entries = self.entries.write().expect("regex cache lock");
        if entries.len() >= self.capacity && !entries.contains_key(pattern) {
            let oldest = entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used.load(Ordering::Relaxed))
                .map(|(key, _)| key.clone());
            if let Some(key) = oldest {
                entries.remove(&key);
            }
        }
        entries.insert(
            pattern.to_string(),
            CacheEntry {
                regex: regex.clone(),
                last_used: AtomicU64::new(now),
            },
        );
        regex
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.read().expect("regex cache lock").len()
    }

    #[cfg(test)]
    fn contains(&self, pattern: &str) -> bool {
        self.entries
            .read()
            .expect("regex cache lock")
            .contains_key(pattern)
    }
}

/// The compiled form of a primitive's value pattern, or `None` when the
/// pattern is skipped: it does not compile, is longer than
/// [`MAX_PATTERN_LEN`], or compiles to more than [`COMPILED_SIZE_LIMIT`]. A
/// skipped pattern must not fail validation.
///
/// Core-pack patterns are served from the pinned set. Everything else goes
/// through one process-wide [`PatternCache`] of [`MAX_CACHED_PATTERNS`]
/// entries, so the memory it holds is capped at roughly that many compiled
/// programs of [`COMPILED_SIZE_LIMIT`] each, however many distinct patterns
/// are seen.
fn compiled(pattern: &str) -> Compiled {
    if let Some(hit) = pinned().read().expect("pinned regex lock").get(pattern) {
        return hit.clone();
    }
    static CACHE: OnceLock<PatternCache> = OnceLock::new();
    CACHE
        .get_or_init(|| PatternCache::new(MAX_CACHED_PATTERNS))
        .get_or_compile(pattern)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Convenience: does the compiled, anchored pattern match the whole value?
    /// Mirrors the engine, which matches the value's UTF-8 bytes.
    fn matches(pattern: &str, value: &str) -> bool {
        compiled(pattern).unwrap().is_match(value.as_bytes())
    }

    #[test]
    fn anchoring_is_whole_value() {
        let re = compiled("[0-9]+").unwrap();
        assert!(re.is_match(b"123"));
        assert!(!re.is_match(b"a123"));
        assert!(!re.is_match(b"123b"));
    }

    #[test]
    fn invalid_pattern_is_skipped() {
        assert!(compiled("([unclosed").is_none());
    }

    // Rust's `regex` makes `\s`/`\S` Unicode-aware by default, which wrongly
    // rejected values containing U+00A0 (non-breaking space) — a valid FHIR
    // string under the normative "a sequence of Unicode characters" definition.
    // #425. The engine now compiles the shorthand classes as ASCII; these pin
    // that behaviour on the patterns the packs actually ship.

    /// The R4/R4B `string`/`markdown` pattern. `\S` must be ASCII, so U+00A0 is
    /// a non-whitespace codepoint and a valid string. This is the exact case
    /// from the issue (`...Program\u{a0}`).
    #[test]
    fn string_markdown_r4_accepts_non_breaking_space() {
        let p = r"[ \r\n\t\S]+";
        assert!(matches(p, "Acquired Brain Injury (ABI) Program\u{a0}"));
        assert!(matches(p, "a\u{a0}b"));
        assert!(matches(p, "\u{a0}")); // U+00A0 on its own is a valid string
        assert!(matches(p, "a b")); // an ordinary space is still allowed
        assert!(matches(p, "a\tb"));
        assert!(!matches(p, "")); // but empty is not a valid string
    }

    /// The R5/R6 `string`/`markdown` pattern (`[\s\S]` = any codepoint) was
    /// never affected; behaviour must be unchanged either way.
    #[test]
    fn string_markdown_r5_unchanged() {
        let p = r"^[\s\S]+$";
        assert!(matches(p, "anything\u{a0}"));
        assert!(matches(p, "plain"));
        assert!(!matches(p, ""));
    }

    /// `code` (all versions) also used `[^\s]`, which under Unicode excluded
    /// U+00A0. With ASCII semantics U+00A0 is content, so a token containing it
    /// is one token; real ASCII whitespace still delimits/rejects as before.
    #[test]
    fn code_treats_non_breaking_space_as_content() {
        for p in [r"[^\s]+(\s[^\s]+)*", r"[^\s]+( [^\s]+)*"] {
            assert!(matches(p, "a\u{a0}b"), "U+00A0 is content in {p}");
            assert!(matches(p, "abc"));
            assert!(matches(p, "ab cd")); // space-separated tokens are valid
            assert!(!matches(p, " abc")); // leading real space is not
            assert!(!matches(p, "abc ")); // trailing real space is not
        }
    }

    /// `uri`/`url`/`canonical` is `\S*`: a real space is rejected, U+00A0 is
    /// accepted (not ASCII whitespace), and empty is allowed by `*`. The regex
    /// was never RFC 3986 enforcement — it admits any space-free string — so
    /// the widening here costs nothing that was being caught.
    #[test]
    fn uri_star_s_semantics() {
        let p = r"\S*";
        assert!(matches(p, "http://example.org/a\u{a0}b"));
        assert!(!matches(p, "a b"));
        assert!(matches(p, ""));
    }

    /// The fix must NOT blanket-accept non-ASCII: patterns built from explicit
    /// ASCII classes still reject a stray U+00A0. Guards against over-permissive
    /// byte matching.
    #[test]
    fn explicit_ascii_patterns_still_reject_non_breaking_space() {
        // date (R4): U+00A0 is not part of any date class.
        let date = r"([0-9]([0-9]([0-9][1-9]|[1-9]0)|[1-9]00)|[1-9]000)(-(0[1-9]|1[0-2])(-(0[1-9]|[1-2][0-9]|3[0-1]))?)?";
        assert!(matches(date, "2013-06-08"));
        assert!(!matches(date, "2013-06-08\u{a0}"));
        // id: `[A-Za-z0-9\-\.]{1,64}` — U+00A0 is not allowed.
        let id = r"[A-Za-z0-9\-\.]{1,64}";
        assert!(matches(id, "abc-1.2"));
        assert!(!matches(id, "abc\u{a0}"));
    }

    /// `base64Binary` (R4/R4B) uses a `{4}` quantifier over an ASCII class; byte
    /// counting equals char counting here, so grouping is unaffected.
    #[test]
    fn base64_quantifier_unaffected() {
        let p = r"(\s*([0-9a-zA-Z\+/=]){4}\s*)+";
        assert!(matches(p, "AAAA"));
        assert!(matches(p, "aGVsbG8="));
        assert!(!matches(p, "AA")); // not a multiple of 4
    }

    #[test]
    fn bounded_cache_never_exceeds_its_capacity() {
        let cache = PatternCache::new(4);
        for i in 0..50 {
            let pattern = format!("tenant-{i}-[0-9]+");
            assert!(cache.get_or_compile(&pattern).is_some());
            assert!(cache.len() <= 4);
        }
        assert_eq!(cache.len(), 4);
        assert!(cache.contains("tenant-49-[0-9]+"));
        assert!(!cache.contains("tenant-0-[0-9]+"));
    }

    #[test]
    fn bounded_cache_evicts_the_least_recently_used_pattern() {
        let cache = PatternCache::new(2);
        cache.get_or_compile("a+");
        cache.get_or_compile("b+");
        cache.get_or_compile("a+");
        cache.get_or_compile("c+");
        assert!(cache.contains("a+"));
        assert!(!cache.contains("b+"));
        assert!(cache.contains("c+"));

        let again = cache.get_or_compile("b+").unwrap();
        assert!(again.is_match(b"bbb"));
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn bounded_cache_holds_invalid_patterns_within_the_same_capacity() {
        let cache = PatternCache::new(3);
        for i in 0..20 {
            assert!(cache.get_or_compile(&format!("([unclosed-{i}")).is_none());
        }
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn overlong_pattern_is_skipped_and_not_cached() {
        let cache = PatternCache::new(4);
        let at_limit = "a".repeat(MAX_PATTERN_LEN);
        let over_limit = "a".repeat(MAX_PATTERN_LEN + 1);
        assert!(cache.get_or_compile(&at_limit).is_some());
        assert!(cache.get_or_compile(&over_limit).is_none());
        assert!(cache.contains(&at_limit));
        assert!(!cache.contains(&over_limit));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn pattern_compiling_past_the_size_limit_is_skipped() {
        let cache = PatternCache::new(4);
        let huge = "[a-z]{100000}";
        assert!(cache.get_or_compile(huge).is_none());
        assert!(compiled(huge).is_none());
    }

    #[test]
    fn pinned_pattern_is_served_without_entering_the_bounded_cache() {
        let pattern = "pinned-only-[0-9]{3}";
        pin_core_pattern(pattern);
        let first = compiled(pattern).unwrap();
        let second = compiled(pattern).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(first.is_match(b"pinned-only-123"));
        assert!(
            pinned()
                .read()
                .expect("pinned regex lock")
                .contains_key(pattern)
        );
    }

    /// Loading a core pack pins its patterns, and each of them also fits the
    /// limits of the bounded cache, which is where the same pattern lands
    /// when a registry is built from StructureDefinitions rather than from an
    /// embedded pack.
    #[cfg(feature = "R4")]
    #[test]
    fn core_pack_patterns_are_pinned_and_fit_the_bounded_limits() {
        let _registry = crate::packs::core_registry(helios_fhir::FhirVersion::R4);
        let patterns: Vec<(String, bool)> = pinned()
            .read()
            .expect("pinned regex lock")
            .iter()
            .map(|(pattern, regex)| (pattern.clone(), regex.is_some()))
            .collect();

        assert!(
            patterns
                .iter()
                .any(|(pattern, _)| pattern == r"[A-Za-z0-9\-\.]{1,64}"),
            "the R4 `id` pattern is pinned"
        );
        for (pattern, compiles) in &patterns {
            assert!(*compiles, "core pattern compiles: {pattern}");
            assert!(
                compile_bounded(pattern).is_some(),
                "core pattern fits the bounded limits: {pattern}"
            );
        }
    }
}
