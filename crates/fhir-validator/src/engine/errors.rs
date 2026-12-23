//! The validation error model and — critically — every message template.
//!
//! The upstream FHIR Schema conformance suite compares error lists with exact
//! ordered deep-equality, message strings included. All message text lives in
//! this one file so the contract is pinned in a single place; the unit tests
//! at the bottom hold the literal strings copied from the fixtures and the
//! reference validator (`fhirschema-js/src/index.js`).

use serde::Serialize;
use serde_json::Value;

/// Stable error type strings — the cross-implementation contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorKind {
    /// A data key matched no element in any schema of the cooperative set.
    UnknownElement,
    /// A singular value was given where some layer declares `array: true`.
    NotArray,
    /// An array was given where every layer says singular.
    NotSingular,
    /// Wrong JSON container type (e.g. `required` applied to a non-object).
    Type,
    /// A key listed in `required` is absent.
    Required,
    /// A key listed in `excluded` is present.
    Excluded,
    /// Array shorter than `min`.
    Min,
    /// Array longer than `max`.
    Max,
    /// A slice's matched-item count violates its `min`/`max`.
    SliceCardinality,
    /// More than one branch of a choice group present at once.
    Choice,
    /// A present choice branch is not in an allowed `choices` list.
    ChoiceExcluded,
    /// Value not deeply equal to `fixed`.
    FixedValue,
    /// Value does not partially match `pattern`.
    PatternValue,
    /// A `severity: error` FHIRPath constraint evaluated to false.
    FhirpathConstraint,
    /// A coded value failed its required-strength ValueSet binding.
    TerminologyBinding,
    /// A coding's `display` is not a display of its code (warning).
    DisplayMismatch,
    // ------------------------------------------------------------------
    // Helios extensions — not pinned by (and never triggered in) the
    // upstream conformance fixtures.
    // ------------------------------------------------------------------
    /// A primitive value failed its type-class or regex check.
    PrimitiveValue,
    /// An array item matched no slice under `rules: closed`, or an unmatched
    /// item preceded matched items under `rules: openAtEnd`.
    SliceUnmatched,
    /// Matched items violate the declared slice order (`ordered: true`).
    SliceOrder,
    /// A referenced schema (root, `base`, or complex `type`) could not be
    /// resolved. The reference validator throws here; we report and continue.
    UnknownSchema,
    /// A profile named in `meta.profile` or the caller's profile list could
    /// not be resolved.
    UnknownProfile,
    /// A known extension used outside its declared context (#615). Error
    /// severity (warning on canonical resources); context matching is
    /// conservative — only resource-root placements against resource-rooted
    /// contexts are judged.
    ExtensionContext,
    /// An extension url in an HL7 namespace that resolves to no known
    /// definition (warning severity).
    UnknownExtension,
    /// A `batch`/`transaction` entry whose `request.url` names a different
    /// resource type than the entry's `resource` (X10).
    BundleEntryMismatch,
    /// A `Reference` that is malformed, contradicts its own `type`, or names
    /// a target type the element does not allow.
    ReferenceInvalid,
    /// A `urn:uuid:`/`urn:oid:` reference inside a Bundle that no entry's
    /// `fullUrl` matches.
    ReferenceUnresolved,
    /// A JSON object with no members (FHIR JSON forbids empty elements).
    EmptyObject,
    /// A `Coding.system` in an HL7 namespace (`hl7.org`, `fhir.org`) that
    /// names no known code system (HL7 validator:
    /// Type_Specific_Checks_DT_URL_Resolve, error).
    UnknownCodeSystem,
    /// Narrative problems: an internal hyperlink (`<a href="#x">`) that
    /// resolves to nothing in the resource (HL7 validator:
    /// Type_Specific_Checks_DT_XHTML_Resolve, error).
    Narrative,
    /// Best-practice recommendations the HL7 validator warns about by
    /// default (e.g. an Observation without a performer).
    BestPractice,
    /// Two contained resources of one resource share an id.
    DuplicateId,
    /// A resource-specific rule beyond any profile: a defining canonical
    /// URL that is not absolute, an RFC 3986 Identifier value that is not a
    /// URI, CodeSystem/ValueSet authoring rules (HL7 validator
    /// `CodeSystemValidator` / `ValueSetValidator`).
    ResourceRule,
    /// A `Bundle.signature` that does not verify, or cannot be checked
    /// (HL7 validator BUNDLE_SIGNATURE_*).
    Signature,
    /// A uri / url value in an HL7 namespace that names nothing (HL7
    /// validator Type_Specific_Checks_DT_URL_Resolve).
    UrlUnresolved,
    /// An XML child element out of the order its definition gives (HL7
    /// validator Validation_VAL_Profile_OutOfOrder). Only the XML reader
    /// ([`crate::xml::read_xml`]) reports it: JSON has no element order.
    ElementOrder,
    /// A terminology check could not be performed because the terminology
    /// service was unreachable, refused the request (a misrouted or
    /// unauthorised call: `421`, `401`, `403`, no endpoint at the address)
    /// or answered with a server error. Says nothing about the data: an
    /// outage, reported with the `HFS_VALIDATION_TERMINOLOGY_FAIL` severity.
    TerminologyUnavailable,
}

/// Issue severity. Internal only — deliberately not serialized, so the
/// conformance error shape stays exactly `{type, path, message, ...extra}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Severity {
    #[default]
    Error,
    Warning,
    /// Informational note: no finding (an unknown code system on
    /// `meta.tag`/`meta.security`, which the HL7 validator reports as
    /// information). Never logged as a log-mode finding.
    Information,
}

/// One validation issue, shaped for the conformance contract.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ValidationError {
    #[serde(rename = "type")]
    pub kind: ErrorKind,
    /// Dot-joined location rooted at the resource type, numeric array
    /// indices as bare numbers: `Bundle.entry.0.resource.extra`.
    pub path: String,
    pub message: String,
    /// Structured extras carried by some kinds (`constraint` id,
    /// `binding` object).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
    /// Internal severity; REST maps it onto OperationOutcome.
    #[serde(skip)]
    pub severity: Severity,
    /// The canonical URL of the profile (or extension definition) whose
    /// rule produced the issue, when known — rendered by REST as the HL7
    /// validator's `(from <url>)`. Not part of the conformance shape.
    #[serde(skip)]
    pub source: Option<String>,
    /// The HL7 validator's wording of the issue, when it differs from the
    /// conformance-pinned `message` (slice cardinality names the slice
    /// there). REST reports it in preference to `message`.
    #[serde(skip)]
    pub hl7_message: Option<String>,
}

impl ValidationError {
    pub fn new(kind: ErrorKind, path: String, message: String) -> Self {
        Self {
            kind,
            path,
            message,
            extra: serde_json::Map::new(),
            severity: Severity::Error,
            source: None,
            hl7_message: None,
        }
    }

    pub fn with_hl7_message(mut self, message: Option<String>) -> Self {
        self.hl7_message = message;
        self
    }

    pub fn with_source(mut self, source: Option<String>) -> Self {
        self.source = source;
        self
    }

    pub fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    pub fn with_extra(mut self, key: &str, value: Value) -> Self {
        self.extra.insert(key.to_string(), value);
        self
    }
}

// ---------------------------------------------------------------------
// Message templates — the single source of truth.
//
// Templates marked [pinned] are exercised verbatim by the upstream fixtures
// and must not change. Templates marked [reference] reproduce the reference
// validator's wording for keywords no fixture exercises yet. Templates
// marked [helios] are our own.
// ---------------------------------------------------------------------

/// [pinned] `{key} is unknown`
pub(crate) fn msg_unknown_element(key: &str) -> String {
    format!("{key} is unknown")
}

/// [pinned] `{key} is not array`
pub(crate) fn msg_not_array(key: &str) -> String {
    format!("{key} is not array")
}

/// [pinned] `{key} is not singular`
pub(crate) fn msg_not_singular(key: &str) -> String {
    format!("{key} is not singular")
}

/// [pinned] `{key} is required`
pub(crate) fn msg_required(key: &str) -> String {
    format!("{key} is required")
}

/// [reference] `excluded property {key} is present`
pub(crate) fn msg_excluded(key: &str) -> String {
    format!("excluded property {key} is present")
}

/// [reference] `expected object got {json_type}` — the `required`/`excluded`
/// wording (no comma).
pub(crate) fn msg_expected_object_no_comma(json_type: &str) -> String {
    format!("expected object got {json_type}")
}

/// [reference] `expected object, got {json_type}` — the `elements` wording
/// (with comma). Yes, the two differ only by a comma; both are contract.
pub(crate) fn msg_expected_object_comma(json_type: &str) -> String {
    format!("expected object, got {json_type}")
}

/// [helios] an extension used outside its declared context (HL7
/// validator wording).
pub(crate) fn msg_extension_context(url: &str, at: &str, contexts: &[String]) -> String {
    format!(
        "The extension {url} is not allowed to be used at this point (this element is [{at}]; allowed = {})",
        contexts
            .iter()
            .map(|c| format!("e:{c}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// [helios] an HL7-namespace extension with no known definition (HL7
/// validator wording).
pub(crate) fn msg_unknown_extension(url: &str) -> String {
    format!("The extension {url} could not be found so is not allowed here")
}

/// [reference] `expected {min} > {actual_len}`
pub(crate) fn msg_min(min: u64, actual_len: usize) -> String {
    format!("expected {min} > {actual_len}")
}

/// [reference] `expected {max} < {actual_len}`
pub(crate) fn msg_max(max: u64, actual_len: usize) -> String {
    format!("expected {max} < {actual_len}")
}

/// [pinned] `only one choice for {group} allowed, but multiple found: {a, b}`
pub(crate) fn msg_choice(group: &str, branches: &[String]) -> String {
    format!(
        "only one choice for {group} allowed, but multiple found: {}",
        branches.join(", ")
    )
}

/// [pinned] `{key} is excluded choice`
pub(crate) fn msg_choice_excluded(key: &str) -> String {
    format!("{key} is excluded choice")
}

/// [pinned] `Slice defines the following min cardinality: '{min}', actual cardinality: '{n}'`
pub(crate) fn msg_slice_min(min: u64, actual: u64) -> String {
    format!("Slice defines the following min cardinality: '{min}', actual cardinality: '{actual}'")
}

/// [pinned] `Slice defines the following max cardinality: '{max}', actual cardinality: '{n}'`
pub(crate) fn msg_slice_max(max: u64, actual: u64) -> String {
    format!("Slice defines the following max cardinality: '{max}', actual cardinality: '{actual}'")
}

/// [helios] HL7 validator wording of an element minimum violation.
pub(crate) fn hl7_min(element: &str, min: u64, found: usize) -> String {
    format!("{element}: minimum required = {min}, but only found {found}")
}

/// [helios] HL7 validator wording of an element maximum violation.
pub(crate) fn hl7_max(element: &str, max: u64, found: usize) -> String {
    format!("{element}: max allowed = {max}, but found {found}")
}

/// [helios] HL7 validator wording of a slice minimum violation.
pub(crate) fn hl7_slice_min(element: &str, slice: &str, min: u64, found: u64) -> String {
    if found == 0 {
        format!("Slice '{element}:{slice}': a matching slice is required, but not found")
    } else {
        format!("{element}:{slice}: minimum required = {min}, but only found {found}")
    }
}

/// [helios] HL7 validator wording of a slice maximum violation.
pub(crate) fn hl7_slice_max(element: &str, slice: &str, max: u64, found: u64) -> String {
    format!("{element}:{slice}: max allowed = {max}, but found {found}")
}

/// Render a value for message text: bare strings (like the reference
/// validator's template interpolation), compact JSON for everything else.
pub(crate) fn render_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// [helios] fixed-value mismatch. Matches the reference wording for scalars;
/// composites render as compact JSON (the reference coerces JS objects to
/// `[object Object]`, which no fixture pins).
pub(crate) fn msg_fixed_value(expected: &Value, actual: &Value) -> String {
    format!(
        "Expected value to be exactly equal to 'fixed' pattern '{}', but got: '{}'",
        render_value(expected),
        render_value(actual)
    )
}

/// [helios] pattern-value mismatch (same rendering rationale as fixed).
pub(crate) fn msg_pattern_value(expected: &Value, actual: &Value) -> String {
    format!(
        "Expected value to match 'pattern' '{}', but got: '{}'",
        render_value(expected),
        render_value(actual)
    )
}

/// [helios] `rules: closed` violation, at the unmatched item's path.
pub(crate) fn msg_slice_closed_unmatched() -> String {
    "item does not match any slice in closed slicing".to_string()
}

/// [helios] `rules: openAtEnd` violation, at the unmatched item's path.
pub(crate) fn msg_slice_open_at_end() -> String {
    "unmatched item must be at the end of the array (openAtEnd slicing)".to_string()
}

/// [helios] `ordered: true` violation, at the out-of-order item's path.
pub(crate) fn msg_slice_order(slice: &str) -> String {
    format!("slice '{slice}' is out of order (ordered slicing)")
}

/// [helios] a primitive value has the wrong JSON type class.
pub(crate) fn msg_primitive_type(type_name: &str, json_type: &str) -> String {
    format!("expected {type_name}, got {json_type}")
}

/// [helios] an integer-class value lies outside the type's range.
pub(crate) fn msg_primitive_range(type_name: &str, value: i128, min: i64, max: i64) -> String {
    format!("value {value} is outside the range of {type_name} ({min} to {max})")
}

/// [helios] as [`msg_primitive_range`], for a value too large to hold as a
/// number: it is quoted from the resource as written.
pub(crate) fn msg_primitive_range_text(type_name: &str, value: &str, min: i64, max: i64) -> String {
    format!("value {value} is outside the range of {type_name} ({min} to {max})")
}

/// [helios] a `dateTime`, `instant` or `time` value has a seconds field of 60.
pub(crate) fn msg_primitive_leap_second(type_name: &str, value: &str) -> String {
    format!(
        "value '{value}' is a {type_name} with a leap second (seconds of 60), which is not supported"
    )
}

/// [helios] a primitive string value failed the type's regex.
pub(crate) fn msg_primitive_regex(type_name: &str, value: &str) -> String {
    format!("value '{value}' is not a valid {type_name}")
}

/// [reference] `FHIRPath constraint {id} error: {human}` — the wording of
/// the reference validator, including its fallback when `human` is absent.
pub(crate) fn msg_fhirpath_constraint(id: &str, human: Option<&str>) -> String {
    format!(
        "FHIRPath constraint {id} error: {}",
        human.unwrap_or("property \"human\" is not provided")
    )
}

/// [reference] terminology-binding failure wording.
pub(crate) fn msg_terminology_binding(value: &Value, value_set: &str) -> String {
    format!(
        "Provided coded value '{}' does not pass validation against the following valueset: '{value_set}'",
        render_value(value)
    )
}

/// [helios] a coding's display is not one of its code's displays (HL7
/// validator wording).
pub(crate) fn msg_wrong_display(
    display: &str,
    system: &str,
    code: &str,
    valid: &[String],
) -> String {
    let valid = match valid {
        [one] => format!("'{one}'"),
        many => format!(
            "one of {} choices: {}",
            many.len(),
            many.iter()
                .map(|v| format!("'{v}'"))
                .collect::<Vec<_>>()
                .join(" or ")
        ),
    };
    format!("Wrong Display Name '{display}' for {system}#{code}. Valid display is {valid}")
}

/// [helios] no coding of the value is in an `extensible` binding's value
/// set (HL7 validator wording: Terminology_TX_NoValid_2_CC /
/// Terminology_TX_NoValid_13 / Terminology_TX_Confirm_5).
pub(crate) fn msg_extensible_binding(
    coded: &crate::effects::CodedValue,
    value_set: &str,
) -> String {
    use crate::effects::CodedValue;
    let token = |c: &Value| {
        format!(
            "{}#{}",
            c.get("system").and_then(Value::as_str).unwrap_or_default(),
            c.get("code").and_then(Value::as_str).unwrap_or_default()
        )
    };
    match coded {
        CodedValue::CodeableConcept(cc) => {
            let codes: Vec<String> = cc
                .get("coding")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(token)
                .collect();
            format!(
                "None of the codings provided are in the value set '{value_set}', and a coding should come from this value set unless it has no suitable code (note that the validator cannot judge what is suitable) (codes = {})",
                codes.join(", ")
            )
        }
        CodedValue::Coding(c) => format!(
            "The Coding provided ({}) was not found in the value set '{value_set}', and a code should come from this value set unless it has no suitable code (note that the validator cannot judge what is suitable)",
            token(c)
        ),
        CodedValue::Code(code) => format!(
            "The code provided ({code}) is not in the value set '{value_set}', and a code should come from this value set unless it has no suitable code (the validator cannot judge what is suitable)"
        ),
    }
}

/// [helios] a uri in an HL7 namespace that names nothing known (HL7
/// validator wording).
/// A required-bound primitive present only as id/extension.
pub(crate) fn msg_no_code_required(value_set: &str) -> String {
    format!("No code provided, and a code is required from the value set '{value_set}'")
}

/// A Coding's code system is known, its stated version is not.
pub(crate) fn msg_unknown_code_system_version(system: &str, version: &str) -> String {
    format!(
        "A definition for CodeSystem '{system}' version '{version}' could not be found, so the code cannot be validated"
    )
}

pub(crate) fn msg_url_unresolved(url: &str) -> String {
    format!("No definition could be found for URL value '{url}'")
}

/// HL7 validator UNKNOWN_CODESYSTEM / UNKNOWN_CODESYSTEM_VERSION (warning):
/// a Coding whose code system the terminology service does not have.
pub(crate) fn msg_code_system_unknown(system: &str, version: Option<&str>) -> String {
    match version {
        Some(v) => format!(
            "A definition for CodeSystem '{system}' version '{v}' could not be found, so the code cannot be validated"
        ),
        None => format!(
            "A definition for CodeSystem '{system}' could not be found, so the code cannot be validated"
        ),
    }
}

/// [helios] an internal narrative hyperlink with no target (HL7 validator
/// wording).
pub(crate) fn msg_narrative_link(href: &str, at: &str, text: &str) -> String {
    format!("Hyperlink '{href}' at '{at}' for '{text}' does not resolve")
}

/// [helios] HL7 validator best-practice recommendations for Observation.
pub(crate) fn msg_observation_performer() -> String {
    "Best Practice Recommendation: In general, all observations should have a performer".into()
}

/// [helios] see [`msg_observation_performer`].
pub(crate) fn msg_observation_subject() -> String {
    "Best Practice Recommendation: In general, all observations should have a subject".into()
}

/// [helios] the terminology service could not be reached / errored.
pub(crate) fn msg_terminology_unavailable(value_set: &str, detail: &str) -> String {
    format!("terminology validation against '{value_set}' could not be performed: {detail}")
}

/// [helios] code-system checks of `count` coded values could not be
/// performed because the terminology service could not be reached /
/// errored (reported under `HFS_VALIDATION_TERMINOLOGY_FAIL=closed`).
pub(crate) fn msg_terminology_codes_unavailable(count: usize, detail: &str) -> String {
    let codes = if count == 1 {
        "1 coded value".to_string()
    } else {
        format!("{count} coded values")
    };
    format!(
        "terminology validation of {codes} could not be performed, the terminology server is unavailable: {detail}"
    )
}

/// [helios] constraint evaluation itself failed (parse error, non-boolean
/// result, evaluation error).
pub(crate) fn msg_constraint_not_evaluable(id: &str, detail: &str) -> String {
    format!("FHIRPath constraint {id} could not be evaluated: {detail}")
}

/// [helios] the resource could not be loaded for constraint evaluation, so
/// none of its FHIRPath constraints ran.
pub(crate) fn msg_constraints_not_run(detail: &str) -> String {
    format!("FHIRPath constraints were not evaluated: {detail}")
}

/// [helios] the evaluator ran out of its time budget for the resource
/// before reaching `count` of its `total` FHIRPath constraints.
pub(crate) fn msg_constraints_not_reached(count: usize, total: usize, detail: &str) -> String {
    format!("{count} of {total} FHIRPath constraints were not evaluated: {detail}")
}

/// [helios] the base profile of a constraint profile is not installed; the
/// profile's own snapshot is used.
pub(crate) fn msg_unknown_base_profile(base: &str, profile: &str) -> String {
    format!(
        "The base profile '{base}' of '{profile}' could not be found; the resource was validated against the snapshot of '{profile}' only"
    )
}

/// [helios] a schema reference could not be resolved (reference validator
/// throws `could not resolve ["…"]`; we report and continue).
pub(crate) fn msg_unknown_schema(reference: &str) -> String {
    format!("could not resolve schema '{reference}'")
}

/// A resource profile of another resource type (HL7:
/// `VALIDATION_VAL_PROFILE_WRONGTYPE`).
pub(crate) fn msg_profile_wrong_type(expected: &str, actual: &str, profile: &str) -> String {
    format!(
        "Specified profile type was '{expected}' in profile '{profile}', but found type '{actual}'"
    )
}

/// [helios] a chain of schema references is longer than the walk follows.
pub(crate) fn msg_schema_chain_too_deep(reference: &str, limit: usize) -> String {
    format!(
        "schema '{reference}' is reached through more than {limit} chained base, type or \
         contentReference links and was not applied"
    )
}

/// [helios] a profile reference could not be resolved.
pub(crate) fn msg_unknown_profile(reference: &str) -> String {
    format!("Profile reference '{reference}' has not been checked because it could not be found")
}

/// [helios] a profile the caller asked to validate against could not be
/// resolved.
pub(crate) fn msg_unknown_requested_profile(reference: &str) -> String {
    format!(
        "Profile '{reference}' was requested for validation but could not be found; the resource was not checked against it"
    )
}

/// [helios] `Reference.reference` is not a reference (HL7 validator
/// wording).
pub(crate) fn msg_reference_malformed(reference: &str) -> String {
    format!("The reference '{reference}' is not a valid reference")
}

/// [helios] the literal reference and `Reference.type` disagree.
pub(crate) fn msg_reference_type_mismatch(
    reference: &str,
    literal: &str,
    declared: &str,
) -> String {
    format!(
        "The reference '{reference}' refers to a {literal}, but Reference.type says '{declared}'"
    )
}

/// [helios] the target type is not allowed (HL7 validator wording).
pub(crate) fn msg_reference_target_type(found: &str, allowed: &[String]) -> String {
    format!(
        "Invalid Resource target type. Found {found}, but expected one of ({})",
        allowed.join(", ")
    )
}

/// [helios] a Bundle-internal URN reference no entry provides (HL7
/// validator wording).
pub(crate) fn msg_reference_urn_unresolved(reference: &str) -> String {
    format!("URN reference is not locally contained within the bundle {reference}")
}

/// [helios] a resource id outside the `id` pattern (HL7 validator
/// wording).
pub(crate) fn msg_resource_id(id: &str) -> String {
    format!("Invalid Resource id: Invalid Characters ('{id}')")
}

/// [helios] a modifier extension with no known definition (HL7 validator
/// wording).
pub(crate) fn msg_unknown_modifier_extension(url: &str) -> String {
    format!("The extension {url} could not be found so is not allowed here")
}

/// [helios] an empty JSON object (HL7 validator wording).
pub(crate) fn msg_empty_object() -> String {
    "Object must have some content".to_string()
}

/// The reference validator's JSON type vocabulary (`getType`).
pub(crate) fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Bool(_) => "boolean",
        Value::Null => "null",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Literal strings copied from the upstream fixtures — the [pinned] set.
    #[test]
    fn pinned_messages_match_fixture_literals() {
        assert_eq!(msg_unknown_element("unknown"), "unknown is unknown");
        assert_eq!(msg_not_array("multielement"), "multielement is not array");
        assert_eq!(msg_not_singular("status"), "status is not singular");
        assert_eq!(
            msg_required("anotherRequiredElement"),
            "anotherRequiredElement is required"
        );
        assert_eq!(
            msg_choice("choice", &["choiceString".into(), "choiceInteger".into()]),
            "only one choice for choice allowed, but multiple found: choiceString, choiceInteger"
        );
        assert_eq!(
            msg_choice_excluded("choiceInteger"),
            "choiceInteger is excluded choice"
        );
        assert_eq!(
            msg_slice_min(1, 0),
            "Slice defines the following min cardinality: '1', actual cardinality: '0'"
        );
        assert_eq!(
            msg_slice_max(1, 2),
            "Slice defines the following max cardinality: '1', actual cardinality: '2'"
        );
    }

    /// Literal strings copied from fhirschema-js/src/index.js — the
    /// [reference] set (no fixture exercises them yet).
    #[test]
    fn reference_messages_match_source_literals() {
        assert_eq!(
            msg_expected_object_no_comma("string"),
            "expected object got string"
        );
        assert_eq!(
            msg_expected_object_comma("string"),
            "expected object, got string"
        );
        assert_eq!(
            msg_excluded("gender"),
            "excluded property gender is present"
        );
        assert_eq!(msg_min(1, 0), "expected 1 > 0");
        assert_eq!(msg_max(2, 3), "expected 2 < 3");
    }

    /// Helios-owned wording, pinned here and by the extended fixtures.
    #[test]
    fn helios_messages_match_extended_fixture_literals() {
        assert_eq!(
            msg_fixed_value(&json!("male"), &json!("female")),
            "Expected value to be exactly equal to 'fixed' pattern 'male', but got: 'female'"
        );
        assert_eq!(
            msg_pattern_value(&json!({"system": "http://x"}), &json!({"text": "M"})),
            "Expected value to match 'pattern' '{\"system\":\"http://x\"}', but got: '{\"text\":\"M\"}'"
        );
        assert_eq!(
            msg_slice_closed_unmatched(),
            "item does not match any slice in closed slicing"
        );
        assert_eq!(
            msg_slice_open_at_end(),
            "unmatched item must be at the end of the array (openAtEnd slicing)"
        );
        assert_eq!(
            msg_slice_order("home"),
            "slice 'home' is out of order (ordered slicing)"
        );
        assert_eq!(
            serde_json::to_value(ErrorKind::SliceUnmatched).unwrap(),
            json!("slice-unmatched")
        );
        assert_eq!(
            serde_json::to_value(ErrorKind::SliceOrder).unwrap(),
            json!("slice-order")
        );
    }

    #[test]
    fn serializes_to_conformance_shape() {
        let err = ValidationError::new(
            ErrorKind::UnknownElement,
            "Patient.unknown".into(),
            msg_unknown_element("unknown"),
        );
        assert_eq!(
            serde_json::to_value(&err).unwrap(),
            json!({
                "type": "unknown-element",
                "path": "Patient.unknown",
                "message": "unknown is unknown"
            })
        );
    }

    #[test]
    fn kebab_case_kind_strings() {
        for (kind, s) in [
            (ErrorKind::UnknownElement, "unknown-element"),
            (ErrorKind::NotArray, "not-array"),
            (ErrorKind::NotSingular, "not-singular"),
            (ErrorKind::Type, "type"),
            (ErrorKind::SliceCardinality, "slice-cardinality"),
            (ErrorKind::ChoiceExcluded, "choice-excluded"),
            (ErrorKind::FixedValue, "fixed-value"),
            (ErrorKind::PatternValue, "pattern-value"),
            (ErrorKind::FhirpathConstraint, "fhirpath-constraint"),
            (ErrorKind::TerminologyBinding, "terminology-binding"),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(s));
        }
    }

    #[test]
    fn extra_fields_flatten() {
        let err = ValidationError::new(
            ErrorKind::FhirpathConstraint,
            "Patient".into(),
            "FHIRPath constraint pat-1 error: must have a name".into(),
        )
        .with_extra("constraint", json!("pat-1"));
        let v = serde_json::to_value(&err).unwrap();
        assert_eq!(v["constraint"], json!("pat-1"));
        assert!(v.get("severity").is_none(), "severity must not serialize");
    }
}
