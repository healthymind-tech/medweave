//! The language tag code system, BCP 47 (`urn:ietf:bcp:47`, RFC 5646).
//!
//! Language tags are a grammar over the IANA Language Subtag Registry, not a
//! list: any *valid* tag is a code. HTS answers for the code system without
//! stored content, from a copy of the registry compiled in
//! (`data/language-subtag-registry.txt`, the IANA file as published).
//!
//! * **Validation** ([`parse`]): the tag must be well formed (RFC 5646
//!   §2.1) and valid (§2.2.9): every language, extlang, script, region and
//!   variant subtag registered (private-use ranges such as `QM..QZ` count as
//!   registered), no repeated variant or extension singleton, at most one
//!   extlang, and an extlang or variant only after one of the prefixes the
//!   registry records for it. Grandfathered tags (`i-klingon`) are matched
//!   whole. Tags are case-insensitive (§2.1.1); [`Tag::canonical`] gives the
//!   recommended casing, so a caller can be told about a case difference.
//! * **Display** ([`display`]): the registry descriptions, as tx.fhir.org
//!   presents them: `English (United States)`, `Chinese (Script=Han
//!   (Simplified variant), Region=China)`.
//! * **Subsumption** ([`subsumes`]): a tag subsumes another when everything
//!   it states the other states identically (RFC 4647 extended filtering):
//!   `en` ⊒ `en-US` ⊒ `en-Latn-US`. Grandfathered tags relate only to
//!   themselves.
//! * **Filters** ([`Filter`]): `language|script|region = value` and
//!   `<component> exists true|false`. Only a fixed language (its regions), a
//!   fixed region (every language) or both (the scripts) can be enumerated
//!   ([`enumerate`]); every expansion is unclosed, as a variant, extension or
//!   private-use subtag can always be added.
//!
//! The behaviour follows the reference server FHIRsmith (`tx/cs/cs-lang.js`
//! and `library/i18n/languages.js`, BSD-3-Clause, Copyright (c) Health
//! Intersections Pty Ltd), whose messages the HL7 terminology test suite
//! pins. Deliberate differences, for conformance with RFC 5646: a registry
//! Prefix is matched as an ordered subsequence of the tag (so `sl-IT-rozaj`
//! still has the prefix `sl` and `sl-Latn-rozaj-biske` the prefix
//! `sl-rozaj`), a second extlang is refused (§2.2.2: the positions are
//! permanently reserved), and extension and private-use subtags are
//! canonically lower case (§2.1.1).

use std::collections::HashMap;
use std::sync::LazyLock;

use crate::types::SubsumptionOutcome;

/// The code system.
pub const SYSTEM: &str = "urn:ietf:bcp:47";

/// The value set a whole-code-system expansion is based on (and marked
/// unclosed): the common languages.
pub const LANGUAGES_VS: &str = "http://terminology.hl7.org/ValueSet/Languages";

/// `valueset-unclosed-reason` of every expansion over the code system.
pub const UNCLOSED_REASON: &str = "The code System 'urn:ietf:bcp:47' has a grammar and so has \
     infinite members. This extension is based on http://terminology.hl7.org/ValueSet/Languages";

/// Why a filter cannot be expanded (only a fixed language, region, or both
/// leave a finite list).
pub const NOT_ENUMERABLE: &str = "This filter on urn:ietf:bcp:47 cannot be expanded";

/// SNOMED CT "acceptable" — the `use` tx.fhir.org gives a code system's own
/// display when a value set displays the code differently.
pub const DISPLAY_USE_SYSTEM: &str = "http://snomed.info/sct";
pub const DISPLAY_USE_CODE: &str = "900000000000549004";

// ─── Registry ────────────────────────────────────────────────────────────────

/// One registry record (a range such as `QM..QZ` is one entry per code).
#[derive(Debug, Clone)]
struct Entry {
    code: String,
    displays: Vec<String>,
    /// `Prefix` fields, lower case (extlang, variant).
    prefixes: Vec<String>,
}

/// Entries of one subtag type, in registry order, with a case-folded index.
#[derive(Debug, Default)]
struct Table {
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
}

impl Table {
    fn add(&mut self, entry: Entry) {
        let key = entry.code.to_ascii_lowercase();
        if !self.index.contains_key(&key) {
            self.index.insert(key, self.entries.len());
            self.entries.push(entry);
        }
    }

    fn get(&self, code: &str) -> Option<&Entry> {
        self.index
            .get(&code.to_ascii_lowercase())
            .map(|&i| &self.entries[i])
    }
}

#[derive(Debug, Default)]
struct Registry {
    languages: Table,
    extlangs: Table,
    scripts: Table,
    regions: Table,
    variants: Table,
    /// Grandfathered tags, matched whole (keyed lower case).
    whole: Table,
}

static REGISTRY: LazyLock<Registry> =
    LazyLock::new(|| load(include_str!("data/language-subtag-registry.txt")));

/// Every code a registry subtag stands for: `QM..QZ` is fourteen codes
/// (only the trailing letters vary, counted in base 26, in the case of the
/// range itself); anything else is itself.
fn expand_range(subtag: &str) -> Vec<String> {
    let Some((from, to)) = subtag.split_once("..") else {
        return vec![subtag.to_string()];
    };
    if from.len() != to.len()
        || !from.bytes().all(|b| b.is_ascii_alphabetic())
        || !to.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return vec![subtag.to_string()];
    }
    let (fb, tb) = (from.as_bytes(), to.as_bytes());
    let shared = fb.iter().zip(tb).take_while(|(a, b)| a == b).count();
    let prefix = &from[..shared];
    let upper = from[shared..].bytes().any(|b| b.is_ascii_uppercase());
    let index = |s: &str| {
        s.bytes().fold(0usize, |n, b| {
            n * 26 + usize::from(b.to_ascii_lowercase() - b'a')
        })
    };
    let width = from.len() - shared;
    let (lo, hi) = (index(&from[shared..]), index(&to[shared..]));
    (lo..=hi)
        .map(|mut n| {
            let mut tail = vec![0u8; width];
            for slot in tail.iter_mut().rev() {
                let c = b'a' + (n % 26) as u8;
                *slot = if upper { c.to_ascii_uppercase() } else { c };
                n /= 26;
            }
            format!("{prefix}{}", String::from_utf8_lossy(&tail))
        })
        .collect()
}

/// Parse the registry: `%%`-separated records of `Field: value` lines, a
/// line starting with a space continuing the previous field (RFC 5646
/// §3.1.1).
fn load(source: &str) -> Registry {
    let mut reg = Registry::default();
    for record in source.split("\n%%") {
        let mut fields: Vec<(String, String)> = Vec::new();
        for line in record.lines() {
            if line.starts_with(' ') {
                if let Some(last) = fields.last_mut() {
                    let more = line.trim();
                    if !more.is_empty() {
                        last.1.push(' ');
                        last.1.push_str(more);
                    }
                }
            } else if let Some((k, v)) = line.split_once(':') {
                fields.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let all = |key: &str| -> Vec<String> {
            fields
                .iter()
                .filter(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .collect()
        };
        let Some(ty) = all("Type").into_iter().next() else {
            continue;
        };
        let displays = all("Description");
        let prefixes: Vec<String> = all("Prefix")
            .into_iter()
            .map(|p| p.to_ascii_lowercase())
            .collect();
        let table = match ty.as_str() {
            "language" => &mut reg.languages,
            "extlang" => &mut reg.extlangs,
            "script" => &mut reg.scripts,
            "region" => &mut reg.regions,
            "variant" => &mut reg.variants,
            "grandfathered" => {
                if let Some(tag) = all("Tag").into_iter().next() {
                    reg.whole.add(Entry {
                        code: tag,
                        displays,
                        prefixes: vec![],
                    });
                }
                continue;
            }
            // A redundant tag decomposes into subtags that say the same
            // (zh-Hans is zh + Hans), so it is parsed like any other.
            _ => continue,
        };
        let Some(subtag) = all("Subtag").into_iter().next() else {
            continue;
        };
        for code in expand_range(&subtag) {
            table.add(Entry {
                code,
                displays: displays.clone(),
                prefixes: prefixes.clone(),
            });
        }
    }
    reg
}

// ─── Tags ────────────────────────────────────────────────────────────────────

/// A valid language tag, its subtags in canonical case.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tag {
    /// Primary language (empty for a private-use-only tag); for a
    /// grandfathered tag, the whole tag as the registry writes it.
    pub language: String,
    pub extlangs: Vec<String>,
    pub script: Option<String>,
    pub region: Option<String>,
    pub variants: Vec<String>,
    /// Each extension as `singleton-subtag[-subtag…]`.
    pub extensions: Vec<String>,
    pub private_use: Vec<String>,
    /// A grandfathered tag, matched whole.
    pub grandfathered: bool,
}

impl Tag {
    /// The tag in the recommended case (RFC 5646 §2.1.1).
    pub fn canonical(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if !self.language.is_empty() {
            parts.push(&self.language);
        }
        parts.extend(self.extlangs.iter().map(String::as_str));
        parts.extend(self.script.as_deref());
        parts.extend(self.region.as_deref());
        parts.extend(self.variants.iter().map(String::as_str));
        parts.extend(self.extensions.iter().map(String::as_str));
        if !self.private_use.is_empty() {
            parts.push("x");
            parts.extend(self.private_use.iter().map(String::as_str));
        }
        parts.join("-")
    }

    /// Only a language and a region.
    fn is_lang_region(&self) -> bool {
        !self.language.is_empty()
            && self.region.is_some()
            && self.extlangs.is_empty()
            && self.script.is_none()
            && self.variants.is_empty()
            && self.extensions.is_empty()
            && self.private_use.is_empty()
    }

    /// The value of a component, `""` when the tag does not state it.
    fn component(&self, c: Component) -> String {
        match c {
            Component::Language => self.language.clone(),
            Component::ExtLang => self.extlangs.join("-"),
            Component::Script => self.script.clone().unwrap_or_default(),
            Component::Region => self.region.clone().unwrap_or_default(),
            Component::Variant => self.variants.join("-"),
            Component::Extension => self.extensions.join("-"),
            Component::PrivateUse => self.private_use.join("-"),
        }
    }
}

fn is_alpha(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic())
}

fn is_alnum(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_variant(s: &str) -> bool {
    is_alnum(s, 5, 8) || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit() && is_alnum(s, 4, 4))
}

fn is_singleton(s: &str) -> bool {
    s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() && !s.eq_ignore_ascii_case("x")
}

fn title_case(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut c = lower.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// Whether the registry `prefixes` of a subtag admit the tag so far: some
/// prefix's subtags appear in it, in order, starting with the language.
fn prefix_ok(prefixes: &[String], so_far: &[String]) -> bool {
    prefixes.is_empty()
        || prefixes.iter().any(|p| {
            let mut want = p.split('-');
            let Some(first) = want.next() else {
                return false;
            };
            if so_far.first().map(String::as_str) != Some(first) {
                return false;
            }
            let mut have = so_far.iter().skip(1);
            want.all(|w| have.any(|h| h == w))
        })
}

/// Parse and validate a language tag. The error is the reason it is not a
/// valid tag, worded as tx.fhir.org words it.
pub fn parse(code: &str) -> Result<Tag, String> {
    let reg = &*REGISTRY;
    if code.is_empty() {
        return Err("No code provided".into());
    }
    // Grandfathered tags first: most do not decompose (`i` is no language).
    if let Some(entry) = reg.whole.get(code) {
        return Ok(Tag {
            language: entry.code.clone(),
            grandfathered: true,
            ..Tag::default()
        });
    }
    let parts: Vec<&str> = code.split('-').collect();
    // `*` belongs to language ranges (RFC 4647), not tags.
    if parts.contains(&"*") {
        return Err(format!(
            "The wildcard '*' is not allowed in the language code {code}"
        ));
    }
    let mut tag = Tag::default();
    let mut i = 0;
    if !parts[0].eq_ignore_ascii_case("x") {
        let lang = parts[0].to_ascii_lowercase();
        if !is_alpha(&lang, 2, 8) || reg.languages.get(&lang).is_none() {
            return Err(format!(
                "The language '{}' in the code '{code}' is not valid",
                parts[0]
            ));
        }
        tag.language = lang;
        i = 1;
        // so far, lower case, for Prefix checks
        let mut so_far: Vec<String> = vec![tag.language.clone()];

        // Extended language: one at most (§2.2.2).
        while i < parts.len() && is_alpha(parts[i], 3, 3) {
            let part = parts[i];
            let Some(entry) = reg.extlangs.get(part).filter(|_| tag.extlangs.is_empty()) else {
                return Err(format!(
                    "The extLanguage '{part}' in the code '{code}' is not valid"
                ));
            };
            check_prefix(&entry.prefixes, &so_far, "extLanguage", part, code)?;
            let low = part.to_ascii_lowercase();
            so_far.push(low.clone());
            tag.extlangs.push(low);
            i += 1;
        }
        // Script.
        if i < parts.len() && is_alpha(parts[i], 4, 4) {
            let part = parts[i];
            if reg.scripts.get(part).is_none() {
                return Err(format!(
                    "The script '{part}' in the code '{code}' is not valid"
                ));
            }
            tag.script = Some(title_case(part));
            so_far.push(part.to_ascii_lowercase());
            i += 1;
        }
        // Region.
        if i < parts.len()
            && (is_alpha(parts[i], 2, 2)
                || (parts[i].len() == 3 && parts[i].bytes().all(|b| b.is_ascii_digit())))
        {
            let part = parts[i];
            if reg.regions.get(part).is_none() {
                return Err(format!(
                    "The region '{part}' in the code '{code}' is not valid"
                ));
            }
            tag.region = Some(part.to_ascii_uppercase());
            so_far.push(part.to_ascii_lowercase());
            i += 1;
        }
        // Variants: registered, not repeated, each after one of its prefixes.
        while i < parts.len() && is_variant(parts[i]) {
            let part = parts[i];
            let low = part.to_ascii_lowercase();
            if tag.variants.contains(&low) {
                return Err(format!(
                    "The variant '{part}' is repeated in the code '{code}'"
                ));
            }
            let Some(entry) = reg.variants.get(part) else {
                return Err(format!(
                    "The variant '{part}' in the code '{code}' is not valid"
                ));
            };
            check_prefix(&entry.prefixes, &so_far, "variant", part, code)?;
            so_far.push(low.clone());
            tag.variants.push(low);
            i += 1;
        }
        // Extensions: a singleton (not x), not repeated, then 2-8 alphanumerics.
        let mut singletons: Vec<String> = Vec::new();
        while i < parts.len() && is_singleton(parts[i]) {
            let singleton = parts[i];
            let low = singleton.to_ascii_lowercase();
            if singletons.contains(&low) {
                return Err(format!(
                    "The extension '{singleton}' is repeated in the code '{code}'"
                ));
            }
            singletons.push(low.clone());
            i += 1;
            let mut ext = vec![low];
            while i < parts.len() && is_alnum(parts[i], 2, 8) {
                ext.push(parts[i].to_ascii_lowercase());
                i += 1;
            }
            if ext.len() == 1 {
                return Err(format!(
                    "The extension '{singleton}' in the code '{code}' needs at least one subtag of 2 to 8 letters or digits"
                ));
            }
            tag.extensions.push(ext.join("-"));
        }
        if i >= parts.len() {
            return Ok(tag);
        }
        if !parts[i].eq_ignore_ascii_case("x") {
            return Err(format!(
                "Unable to recognise '{}' as a valid part in the language code {code}",
                parts[i]
            ));
        }
    }
    // Private use: after x, one or more subtags of 1-8 alphanumerics.
    i += 1;
    if i >= parts.len() {
        return Err(format!(
            "The private use section of the code '{code}' needs at least one subtag"
        ));
    }
    for part in &parts[i..] {
        if !is_alnum(part, 1, 8) {
            return Err(format!(
                "The private use subtag '{part}' in the code '{code}' is not 1 to 8 letters or digits"
            ));
        }
        tag.private_use.push(part.to_ascii_lowercase());
    }
    Ok(tag)
}

fn check_prefix(
    prefixes: &[String],
    so_far: &[String],
    what: &str,
    part: &str,
    code: &str,
) -> Result<(), String> {
    if prefix_ok(prefixes, so_far) {
        return Ok(());
    }
    let allowed: Vec<String> = prefixes.iter().map(|p| format!("'{p}'")).collect();
    Err(format!(
        "The {what} '{part}' in the code '{code}' may only be used with {}, not with '{}'",
        allowed.join(" or "),
        so_far.join("-")
    ))
}

// ─── Displays ────────────────────────────────────────────────────────────────

fn first_display(table: &Table, code: &str, index: usize) -> String {
    table
        .get(code)
        .and_then(|e| e.displays.get(index))
        .cloned()
        .unwrap_or_else(|| code.to_string())
}

/// The display of a tag using the `index`th description of its language.
fn present(tag: &Tag, index: usize) -> String {
    let reg = &*REGISTRY;
    if tag.grandfathered {
        // As tx.fhir.org: a grandfathered tag is displayed as itself.
        return tag.language.clone();
    }
    let mut out = if tag.language.is_empty() {
        String::new()
    } else {
        first_display(&reg.languages, &tag.language, index)
    };
    let mut parts: Vec<String> = Vec::new();
    match (&tag.script, &tag.region) {
        (None, Some(region)) if tag.variants.is_empty() => {
            parts.push(first_display(&reg.regions, region, 0));
        }
        _ => {
            if let Some(s) = &tag.script {
                parts.push(format!("Script={}", first_display(&reg.scripts, s, 0)));
            }
            if let Some(r) = &tag.region {
                parts.push(format!("Region={}", first_display(&reg.regions, r, 0)));
            }
            if !tag.variants.is_empty() {
                let v: Vec<String> = tag
                    .variants
                    .iter()
                    .map(|v| first_display(&reg.variants, v, 0))
                    .collect();
                parts.push(format!("Variant={}", v.join(", ")));
            }
        }
    }
    if !parts.is_empty() {
        out = format!("{out} ({})", parts.join(", "));
    }
    out.trim().to_string()
}

/// The display of a tag; `None` when it has none (a private-use-only tag).
pub fn display(tag: &Tag) -> Option<String> {
    Some(present(tag, 0)).filter(|d| !d.is_empty())
}

/// Every English display of a tag a caller may use: the display first, then
/// the other ways a language-region tag is written, and the forms based on
/// the language's other descriptions.
pub fn displays(tag: &Tag) -> Vec<String> {
    let reg = &*REGISTRY;
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: String| {
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    let primary = present(tag, 0);
    add(primary.clone());
    let region_display = tag
        .region
        .as_deref()
        .map(|r| first_display(&reg.regions, r, 0));
    if tag.is_lang_region() {
        let lang = first_display(&reg.languages, &tag.language, 0);
        let region = region_display.clone().unwrap_or_default();
        add(format!("{lang} (Region={region})"));
        add(format!("{lang}-{region}"));
        add(format!("{lang}-{}", region.to_uppercase()));
        add(format!("{lang} ({region})"));
    }
    if !tag.grandfathered && !tag.language.is_empty() {
        let count = reg
            .languages
            .get(&tag.language)
            .map_or(0, |e| e.displays.len());
        for i in 1..count {
            let alt = present(tag, i);
            if alt != primary {
                add(alt);
                if tag.is_lang_region() {
                    add(format!(
                        "{} ({})",
                        first_display(&reg.languages, &tag.language, i),
                        region_display.clone().unwrap_or_default()
                    ));
                }
            }
        }
    }
    out
}

// ─── Subsumption ─────────────────────────────────────────────────────────────

/// Whether everything `general` states, `specific` states identically.
fn covers(general: &Tag, specific: &Tag) -> bool {
    let unstated_or_same = |g: &Option<String>, s: &Option<String>| g.is_none() || g == s;
    general.language == specific.language
        && general
            .extlangs
            .iter()
            .enumerate()
            .all(|(i, e)| specific.extlangs.get(i) == Some(e))
        && unstated_or_same(&general.script, &specific.script)
        && unstated_or_same(&general.region, &specific.region)
        && (general.variants.is_empty() || general.variants == specific.variants)
        && (general.extensions.is_empty() || general.extensions == specific.extensions)
        && general
            .private_use
            .iter()
            .enumerate()
            .all(|(i, p)| specific.private_use.get(i) == Some(p))
}

/// How tag `a` relates to tag `b`.
pub fn subsumes(a: &Tag, b: &Tag) -> SubsumptionOutcome {
    if a.grandfathered || b.grandfathered {
        return if a.canonical().eq_ignore_ascii_case(&b.canonical()) {
            SubsumptionOutcome::Equivalent
        } else {
            SubsumptionOutcome::NotSubsumed
        };
    }
    match (covers(a, b), covers(b, a)) {
        (true, true) => SubsumptionOutcome::Equivalent,
        (true, false) => SubsumptionOutcome::Subsumes,
        (false, true) => SubsumptionOutcome::SubsumedBy,
        (false, false) => SubsumptionOutcome::NotSubsumed,
    }
}

// ─── Filters ─────────────────────────────────────────────────────────────────

/// A part of a tag a filter can be about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Component {
    Language,
    ExtLang,
    Script,
    Region,
    Variant,
    Extension,
    PrivateUse,
}

impl Component {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "language" => Self::Language,
            "ext-lang" => Self::ExtLang,
            "script" => Self::Script,
            "region" => Self::Region,
            "variant" => Self::Variant,
            "extension" => Self::Extension,
            "private-use" => Self::PrivateUse,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Language => "language",
            Self::ExtLang => "ext-lang",
            Self::Script => "script",
            Self::Region => "region",
            Self::Variant => "variant",
            Self::Extension => "extension",
            Self::PrivateUse => "private-use",
        }
    }
}

/// A `compose.include.filter` over the code system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    /// `language|script|region = value` (value in registry case).
    Equals(Component, String),
    /// `<component> exists true|false`.
    Exists(Component, bool),
}

/// Why a filter is not acceptable: `(issue code, tx-issue-type, text)`.
pub type FilterError = (&'static str, &'static str, String);

impl Filter {
    /// Read a filter (`property`, `op`, `value`).
    pub fn parse(property: &str, op: &str, value: &str) -> Result<Filter, FilterError> {
        let not_understood = || {
            (
                "not-supported",
                "vs-invalid",
                format!("The filter \"{property} {op} {value}\" is not understood or supported"),
            )
        };
        let component = Component::parse(property).ok_or_else(not_understood)?;
        match op {
            "=" => {
                let reg = &*REGISTRY;
                let table = match component {
                    Component::Language => &reg.languages,
                    Component::Script => &reg.scripts,
                    Component::Region => &reg.regions,
                    _ => return Err(not_understood()),
                };
                let entry = table.get(value).ok_or_else(|| {
                    (
                        "invalid",
                        "vs-invalid",
                        format!(
                            "The value for a filter based on property '{property}' must be a valid code from the system '{SYSTEM}', and '{value}' is not (not a registered {property} subtag)"
                        ),
                    )
                })?;
                Ok(Filter::Equals(component, entry.code.clone()))
            }
            "exists" => match value {
                "true" => Ok(Filter::Exists(component, true)),
                "false" => Ok(Filter::Exists(component, false)),
                _ => Err((
                    "invalid",
                    "vs-invalid",
                    format!(
                        "The value for a filter based on property '{property}' must be either 'true' or 'false', not '{value}'"
                    ),
                )),
            },
            _ => Err(not_understood()),
        }
    }

    /// Whether a tag passes the filter.
    pub fn matches(&self, tag: &Tag) -> bool {
        match self {
            Filter::Equals(c, v) => tag.component(*c).eq_ignore_ascii_case(v),
            Filter::Exists(c, present) => !tag.component(*c).is_empty() == *present,
        }
    }

    /// Why `code` did not pass.
    pub fn describe(&self, code: &str) -> String {
        match self {
            Filter::Equals(c, v) => format!(
                "The language code {code} does not have a {} of '{v}'",
                c.name()
            ),
            Filter::Exists(c, true) => format!(
                "The language code {code} does not contain a {}, and it is required",
                c.name()
            ),
            Filter::Exists(c, false) => format!(
                "The language code {code} contains a {}, and it is not allowed",
                c.name()
            ),
        }
    }
}

/// The filters of one include a tag fails, described (empty: it passes).
pub fn failed_filters(filters: &[Filter], tag: &Tag, code: &str) -> Vec<String> {
    filters
        .iter()
        .filter(|f| !f.matches(tag))
        .map(|f| f.describe(code))
        .collect()
}

/// The finite list of codes the filters of one include select, in registry
/// order; `Err(())` when they do not fix a language, a region, or both
/// (and nothing else by equality).
pub fn enumerate(filters: &[Filter]) -> Result<Vec<String>, ()> {
    let reg = &*REGISTRY;
    let fixed = |c: Component| {
        filters.iter().find_map(|f| match f {
            Filter::Equals(fc, v) if *fc == c => Some(v.clone()),
            _ => None,
        })
    };
    let (lang, region, script) = (
        fixed(Component::Language),
        fixed(Component::Region),
        fixed(Component::Script),
    );
    let codes: Vec<String> = match (lang, region, script) {
        (Some(l), None, None) => std::iter::once(l.clone())
            .chain(
                reg.regions
                    .entries
                    .iter()
                    .map(|r| format!("{l}-{}", r.code)),
            )
            .collect(),
        (None, Some(r), None) => reg
            .languages
            .entries
            .iter()
            .map(|l| format!("{}-{r}", l.code))
            .collect(),
        (Some(l), Some(r), None) => std::iter::once(format!("{l}-{r}"))
            .chain(
                reg.scripts
                    .entries
                    .iter()
                    .map(|s| format!("{l}-{}-{r}", s.code)),
            )
            .collect(),
        _ => return Err(()),
    };
    // Every other filter (`exists`, a repeated `=`) narrows the list.
    Ok(codes
        .into_iter()
        .filter(|c| parse(c).is_ok_and(|t| filters.iter().all(|f| f.matches(&t))))
        .collect())
}

// ─── $lookup ─────────────────────────────────────────────────────────────────

/// `CodeSystem/$lookup` of a tag: its display, and the other English ways
/// of writing it as designations.
pub fn lookup(code: &str) -> Result<serde_json::Value, crate::error::HtsError> {
    use serde_json::json;
    let tag = parse(code).map_err(|reason| {
        crate::error::HtsError::coded(
            "code-invalid",
            "invalid-code",
            format!("Unknown code '{code}' in the CodeSystem '{SYSTEM}': {reason}"),
            Some("code"),
        )
    })?;
    let mut parameter = vec![json!({"name": "name", "valueString": "IETF Lang (BCP 47)"})];
    if let Some(d) = display(&tag) {
        parameter.push(json!({"name": "display", "valueString": d}));
    }
    parameter.push(json!({"name": "system", "valueUri": SYSTEM}));
    parameter.push(json!({"name": "code", "valueCode": tag.canonical()}));
    for d in displays(&tag).into_iter().skip(1) {
        parameter.push(json!({"name": "designation", "part": [
            {"name": "language", "valueCode": "en"},
            {"name": "use", "valueCoding": {"system": DISPLAY_USE_SYSTEM, "code": DISPLAY_USE_CODE}},
            {"name": "value", "valueString": d}]}));
    }
    Ok(json!({"resourceType": "Parameters", "parameter": parameter}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(code: &str) -> String {
        parse(code).unwrap_err()
    }

    fn is_valid(code: &str) -> bool {
        parse(code).is_ok()
    }

    fn disp(code: &str) -> Option<String> {
        display(&parse(code).unwrap())
    }

    #[test]
    fn registry_counts_and_ranges() {
        let reg = &*REGISTRY;
        // 305 region records, two of them ranges (QM..QZ, XA..XZ)
        assert_eq!(reg.regions.entries.len(), 305 - 2 + 14 + 26);
        // 225 script records, one range (Qaaa..Qabx: 50)
        assert_eq!(reg.scripts.entries.len(), 225 - 1 + 50);
        assert!(reg.languages.get("qaa").is_some() && reg.languages.get("qtz").is_some());
        assert_eq!(expand_range("QM..QZ").len(), 14);
        assert_eq!(expand_range("Qaaa..Qabx")[1], "Qaab");
        assert_eq!(expand_range("en"), vec!["en"]);
        // folded continuation lines
        assert_eq!(
            reg.languages.get("ia").unwrap().displays[0],
            "Interlingua (International Auxiliary Language Association)"
        );
    }

    #[test]
    fn valid_tags_and_displays() {
        assert_eq!(disp("en").as_deref(), Some("English"));
        assert_eq!(disp("en-US").as_deref(), Some("English (United States)"));
        assert_eq!(
            disp("zh-Hans").as_deref(),
            Some("Chinese (Script=Han (Simplified variant))")
        );
        assert_eq!(
            disp("zh-Hans-CN").as_deref(),
            Some("Chinese (Script=Han (Simplified variant), Region=China)")
        );
        assert_eq!(disp("en-QM").as_deref(), Some("English (Private use)"));
        assert_eq!(disp("i-klingon").as_deref(), Some("i-klingon"));
        assert_eq!(disp("x-foo"), None);
        assert_eq!(disp("fr-x-1").as_deref(), Some("French"));
        assert_eq!(
            disp("de-DE-u-co-phonebk").as_deref(),
            Some("German (Germany)")
        );
        assert_eq!(disp("en-a-bbb-x-a-ccc").as_deref(), Some("English"));
        assert_eq!(disp("en-a-bbb-b-ccc-ddd").as_deref(), Some("English"));
        assert_eq!(
            disp("sl-rozaj-biske").as_deref(),
            Some("Slovenian (Variant=Resian, The San Giorgio dialect of Resian)")
        );
        assert_eq!(
            disp("sl-rozaj-biske-1994").as_deref(),
            Some(
                "Slovenian (Variant=Resian, The San Giorgio dialect of Resian, Standardized Resian orthography)"
            )
        );
        assert_eq!(
            disp("en-Latn-US").as_deref(),
            Some("English (Script=Latin, Region=United States)")
        );
        assert!(is_valid("zh-yue") && is_valid("de-CH-1901") && is_valid("en-001"));
        // a Prefix met with a region in between (RFC 5646 §3.1.8)
        assert!(is_valid("sl-IT-rozaj-biske"));
    }

    #[test]
    fn canonical_case() {
        assert_eq!(parse("ZH-hans-cn").unwrap().canonical(), "zh-Hans-CN");
        assert_eq!(parse("EN").unwrap().canonical(), "en");
        assert_eq!(parse("en-us").unwrap().canonical(), "en-US");
        assert_eq!(parse("I-KLINGON").unwrap().canonical(), "i-klingon");
        assert_eq!(parse("en-A-BBB-X-Q").unwrap().canonical(), "en-a-bbb-x-q");
    }

    #[test]
    fn invalid_tags_say_why() {
        assert_eq!(err("zz"), "The language 'zz' in the code 'zz' is not valid");
        assert_eq!(
            err("en-AB"),
            "The region 'AB' in the code 'en-AB' is not valid"
        );
        assert_eq!(
            err("en-Abcd"),
            "The script 'Abcd' in the code 'en-Abcd' is not valid"
        );
        assert_eq!(
            err("en-cmn"),
            "The extLanguage 'cmn' in the code 'en-cmn' may only be used with 'zh', not with 'en'"
        );
        assert_eq!(
            err("en-1901"),
            "The variant '1901' in the code 'en-1901' may only be used with 'de', not with 'en'"
        );
        let ext = |c: &str| {
            format!(
                "The extension 'a' in the code '{c}' needs at least one subtag of 2 to 8 letters or digits"
            )
        };
        assert_eq!(err("en-a"), ext("en-a"));
        assert_eq!(err("en-a-b"), ext("en-a-b"));
        assert_eq!(err("en-a-abcdefghi"), ext("en-a-abcdefghi"));
        assert_eq!(err("tlh-a-b-foo"), ext("tlh-a-b-foo"));
        assert_eq!(
            err("en-a-bbb-a-ccc"),
            "The extension 'a' is repeated in the code 'en-a-bbb-a-ccc'"
        );
        assert_eq!(
            err("fr-x"),
            "The private use section of the code 'fr-x' needs at least one subtag"
        );
        assert_eq!(
            err("fr-x-abcdefghi"),
            "The private use subtag 'abcdefghi' in the code 'fr-x-abcdefghi' is not 1 to 8 letters or digits"
        );
        assert_eq!(
            err("en-*"),
            "The wildcard '*' is not allowed in the language code en-*"
        );
        assert_eq!(
            err("sl-rozaj-rozaj"),
            "The variant 'rozaj' is repeated in the code 'sl-rozaj-rozaj'"
        );
        assert_eq!(
            err("de-1901-1901"),
            "The variant '1901' is repeated in the code 'de-1901-1901'"
        );
        assert!(parse("en-abcdef").is_err());
        assert!(parse("zh-cmn-yue").is_err());
        assert!(parse("en--US").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn subsumption() {
        let s = |a: &str, b: &str| subsumes(&parse(a).unwrap(), &parse(b).unwrap()).as_str();
        assert_eq!(s("en", "en-US"), "subsumes");
        assert_eq!(s("en-US", "en"), "subsumed-by");
        assert_eq!(s("en-US", "en-US"), "equivalent");
        assert_eq!(s("zh", "zh-Hans-CN"), "subsumes");
        assert_eq!(s("en-US", "en-Latn-US"), "subsumes");
        assert_eq!(s("de", "de-1901"), "subsumes");
        assert_eq!(s("en-US", "en-GB"), "not-subsumed");
        assert_eq!(s("zh-Hant", "zh-Hans-CN"), "not-subsumed");
        assert_eq!(s("en-Latn", "en-US"), "not-subsumed");
        assert_eq!(s("en", "fr"), "not-subsumed");
        assert_eq!(s("EN", "en-us"), "subsumes");
        assert_eq!(s("zh", "zh-min-nan"), "not-subsumed");
        assert_eq!(s("i-klingon", "I-Klingon"), "equivalent");
    }

    #[test]
    fn filters_and_enumeration() {
        let f = |p: &str, o: &str, v: &str| Filter::parse(p, o, v).unwrap();
        let lang = f("language", "=", "en");
        let region = f("region", "=", "us");
        assert_eq!(region, Filter::Equals(Component::Region, "US".into()));
        let tag = parse("en-GB").unwrap();
        assert!(lang.matches(&tag) && !region.matches(&tag));
        assert_eq!(
            failed_filters(&[lang.clone(), region.clone()], &tag, "en-GB"),
            vec!["The language code en-GB does not have a region of 'US'"]
        );
        assert!(Filter::parse("variant", "=", "1901").is_err());
        assert!(Filter::parse("language", "=", "zz").is_err());
        assert!(Filter::parse("language", "in", "en").is_err());
        assert!(Filter::parse("region", "exists", "maybe").is_err());
        assert!(f("region", "exists", "false").matches(&parse("en").unwrap()));

        let regions = enumerate(std::slice::from_ref(&lang)).unwrap();
        assert_eq!(regions.len(), 344);
        assert_eq!(&regions[..3], ["en", "en-AA", "en-AC"]);
        let scripts = enumerate(&[lang.clone(), region.clone()]).unwrap();
        assert_eq!(scripts.len(), 275);
        assert_eq!(scripts[0], "en-US");
        assert_eq!(
            enumerate(std::slice::from_ref(&region)).unwrap().len(),
            8787
        );
        assert!(enumerate(&[f("script", "=", "Latn")]).is_err());
        assert!(enumerate(&[]).is_err());
        // a predicate narrows an enumeration
        assert_eq!(
            enumerate(&[lang, f("region", "exists", "false")]).unwrap(),
            vec!["en"]
        );
    }

    #[test]
    fn alternative_displays() {
        let d = displays(&parse("en-US").unwrap());
        assert_eq!(d[0], "English (United States)");
        assert!(d.contains(&"English (Region=United States)".to_string()));
        let d = displays(&parse("ady").unwrap());
        assert_eq!(d, vec!["Adyghe", "Adygei"]);
    }

    #[test]
    fn lookup_describes_a_tag() {
        let v = lookup("en-us").unwrap();
        assert_eq!(v["parameter"][1]["valueString"], "English (United States)");
        assert_eq!(v["parameter"][3]["valueCode"], "en-US");
        assert!(lookup("zz").is_err());
    }
}
