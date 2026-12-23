//! Deferred effects: validations collected during the pure synchronous walk
//! and executed afterwards.
//!
//! The structural walk ([`crate::engine`]) never performs I/O and never
//! evaluates FHIRPath. When it encounters a `constraints` or `binding`
//! keyword it records a [`Deferred`] entry; [`execute`] runs them through
//! pluggable handlers — a synchronous [`ConstraintEvaluator`] (the
//! FHIRPath-backed implementation lives behind the `fhirpath` feature) and
//! an async [`TerminologyProvider`] (HTTP `$validate-code`, in-process hts,
//! or a test stub).
//!
//! Execution semantics:
//! - constraints: deduplicated by `(path, id)` across cooperative layers;
//!   `severity: error` failures emit error issues, `warning` failures emit
//!   warning issues, `guideline` entries are skipped, ids on the suppress
//!   list are skipped. An expression that raises an error on the resource's
//!   data is reported at the constraint's own severity, like a failure; one
//!   that can never be evaluated (it does not parse, uses a function the
//!   engine lacks, or is one the core specification publishes with a
//!   defective expression) surfaces as a warning issue (never silent), so a profile
//!   the engine cannot run does not refuse every resource. An **empty**
//!   FHIRPath result counts as a pass, per
//!   FHIR invariant semantics (the reference validator treats empty as a
//!   failure — a known bug there). Constraints an evaluator did not reach
//!   within its time budget are one error issue for the resource, as is a
//!   resource that does not load into the typed model.
//! - bindings: `strength: required` is enforced; `extensible` draws a
//!   warning when [`EffectHandlers::check_extensible`] is on. The coded
//!   shape is the element's declared type when known, else inferred from
//!   the value (`code` string / Coding / CodeableConcept, mirroring the
//!   reference). Provider errors on required bindings surface as warning
//!   issues by default (fail-open); [`TerminologyFailMode`] escalates them
//!   — all of them (`Closed`), or only "ValueSet not known"
//!   (`ClosedRequired`) — to errors. Failures on extensible bindings are
//!   silent.
//! - codings: every Coding with a `system` and a `code` is checked
//!   against its code system ([`TxCheck::Coding`]): a wrong display is a
//!   [`ErrorKind::DisplayMismatch`] issue of
//!   [`EffectHandlers::display_issues`] severity — never a binding failure —
//!   an unknown code system in the HL7 namespaces is an error, and any
//!   other unknown code system a warning (the code cannot be checked).
//!   Bindings and codings of one resource are asked of the provider in a
//!   single [`TerminologyProvider::check`] call.
//!
//! Issue order: all constraint issues (deferred order), then binding and
//! coding issues (deferred order, then document order) — always after the
//! structural errors.

use crate::engine::{ErrorKind, Severity, ValidationError};
use crate::schema::Binding;
use async_trait::async_trait;
use helios_fhir::FhirVersion;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

// Message templates live with the rest of the contract in engine::errors;
// re-exported crate-internally via these thin wrappers.
use crate::engine::messages;

/// A validation obligation collected during the sync walk.
#[derive(Debug, Clone, PartialEq)]
pub enum Deferred {
    /// A FHIRPath invariant to evaluate with the node at `path` as focus.
    Constraint {
        /// Dotted conformance path of the node the constraint attaches to.
        path: String,
        /// Constraint id (e.g. `pat-1`).
        id: String,
        /// FHIRPath expression.
        expression: String,
        /// Human-readable description (used in the emitted message).
        human: Option<String>,
        /// `error` | `warning` | `guideline`.
        severity: Option<String>,
        /// See [`DeferredConstraint::own_resource`].
        own_resource: bool,
    },
    /// A terminology binding to check (filtered to `required` strength at
    /// execution time).
    Binding {
        /// Dotted conformance path of the coded node.
        path: String,
        /// The binding (ValueSet canonical + strength).
        binding: Binding,
        /// The coded value as found in the data.
        value: Value,
        /// The element's declared type, when the schema stated one.
        type_hint: Option<String>,
    },
    /// Slices of one sliced array whose membership is value-set membership
    /// (a `value`/`pattern` discriminator answered by a required binding,
    /// as TW Core slices `Condition.code.coding`). The HL7 validator decides
    /// them with `memberOf`; here the effects pass asks the terminology
    /// service, then reports items no slice takes (`rules: closed`) and the
    /// cardinality of these slices.
    SliceMembership {
        /// Dotted path of the sliced array element (no index).
        path: String,
        /// The element without indices, for the HL7 wording
        /// (`Condition.code.coding`).
        element: String,
        /// The profile the slicing came from.
        source: Option<String>,
        /// Report items that belong to none of the slices.
        closed: bool,
        /// Items no other slice matched: their index and, aligned with
        /// `slices`, the value at each slice's discriminator path (`null`
        /// when absent).
        items: Vec<(usize, Vec<Value>)>,
        /// The binding-matched slices.
        slices: Vec<SliceBinding>,
    },
}

/// One slice of [`Deferred::SliceMembership`].
#[derive(Debug, Clone, PartialEq)]
pub struct SliceBinding {
    /// Slice name.
    pub name: String,
    /// The value set membership in which puts an item into the slice.
    pub value_set: String,
    /// Discriminator path within the item (`$this`, `code`, ...).
    pub path: String,
    /// Slice minimum.
    pub min: Option<u64>,
    /// Slice maximum.
    pub max: Option<u64>,
}

/// A coded value in one of FHIR's three coded shapes.
#[derive(Debug, Clone, PartialEq)]
pub enum CodedValue {
    /// A bare `code` string (system to be inferred from the ValueSet).
    Code(String),
    /// A Coding object.
    Coding(Value),
    /// A CodeableConcept object.
    CodeableConcept(Value),
}

/// Checks coded-value membership in a ValueSet (`$validate-code`).
#[async_trait]
pub trait TerminologyProvider: Send + Sync {
    /// Forget cached answers: the terminology changed (a package install or
    /// uninstall added or removed code systems and value sets). The default
    /// caches nothing.
    fn invalidate(&self) {}

    /// `Ok(true)` = the coded value is in the ValueSet.
    async fn validate_code(
        &self,
        value_set: &str,
        coded: &CodedValue,
    ) -> Result<bool, TerminologyError>;

    /// Every check of one resource at once, answers aligned with `checks`.
    /// The validator calls this once per resource, so a remote provider can
    /// answer them in a single round trip; the default asks one by one.
    async fn validate_codes(
        &self,
        checks: &[(&str, &CodedValue)],
    ) -> Vec<Result<bool, TerminologyError>> {
        let mut out = Vec::with_capacity(checks.len());
        for (value_set, coded) in checks {
            out.push(self.validate_code(value_set, coded).await);
        }
        out
    }

    /// Every terminology question of one resource at once — value-set
    /// membership and code-system checks of individual codings — answers
    /// aligned with `checks`. One call per resource, so a remote provider
    /// can answer them all in a single round trip.
    ///
    /// The default answers [`TxCheck::InValueSet`] through
    /// [`validate_codes`](Self::validate_codes) and leaves every
    /// [`TxCheck::Coding`] unjudged ([`TxVerdict::valid`]).
    async fn check(&self, checks: &[TxCheck<'_>]) -> Vec<Result<TxVerdict, TerminologyError>> {
        let membership: Vec<(usize, (&str, &CodedValue))> = checks
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match c {
                TxCheck::InValueSet(vs, coded) => Some((i, (*vs, *coded))),
                TxCheck::Coding(_) => None,
            })
            .collect();
        let mut out: Vec<Result<TxVerdict, TerminologyError>> =
            vec![Ok(TxVerdict::valid()); checks.len()];
        if !membership.is_empty() {
            let requests: Vec<(&str, &CodedValue)> = membership.iter().map(|(_, c)| *c).collect();
            let verdicts = self.validate_codes(&requests).await;
            for ((i, _), verdict) in membership.iter().zip(verdicts) {
                out[*i] = verdict.map(TxVerdict::member);
            }
        }
        out
    }

    /// [`check`](Self::check) for a resource that declares its `language`:
    /// displays are judged against the designations in that language (the
    /// HL7 validator sends it as `displayLanguage`). The default ignores the
    /// language.
    async fn check_in_language(
        &self,
        checks: &[TxCheck<'_>],
        language: Option<&str>,
    ) -> Vec<Result<TxVerdict, TerminologyError>> {
        let _ = language;
        self.check(checks).await
    }
}

/// One terminology question asked during a validation run.
#[derive(Debug, Clone, Copy)]
pub enum TxCheck<'a> {
    /// Is the coded value in the value set (`ValueSet/$validate-code`)?
    InValueSet(&'a str, &'a CodedValue),
    /// Is this Coding right for its code system (`CodeSystem/$validate-code`):
    /// is the system known, and is the `display` one the code system
    /// defines for the code? Asked for every Coding with a `system` and
    /// `code`, bound or not, as the HL7 validator does.
    Coding(&'a Value),
}

/// The answer to one [`TxCheck`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxVerdict {
    /// [`TxCheck::InValueSet`]: the coded value is in the value set. A
    /// wrong display never makes a code invalid; it only shows up in
    /// [`TxCheck::Coding`] answers. Always `true` for coding checks.
    pub valid: bool,
    /// [`TxCheck::Coding`]: the display is wrong; the message says which
    /// displays are valid (HL7 validator wording).
    pub wrong_display: Option<String>,
    /// [`TxCheck::Coding`]: the service knows no code system with this URL.
    pub unknown_system: bool,
    /// [`TxCheck::Coding`]: the code system is known and does not define the
    /// code; the message says so (HL7 validator wording).
    pub unknown_code: Option<String>,
}

impl TxVerdict {
    /// In the value set / nothing wrong (or nothing judged).
    pub fn valid() -> Self {
        Self::member(true)
    }

    /// A membership answer.
    pub fn member(valid: bool) -> Self {
        Self {
            valid,
            wrong_display: None,
            unknown_system: false,
            unknown_code: None,
        }
    }
}

/// Why a terminology check could not produce a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminologyErrorKind {
    /// The service could not be reached, timed out, or answered
    /// unintelligibly — the code may well be valid.
    #[default]
    Unavailable,
    /// The service does not know the ValueSet the binding names. For a
    /// `required` binding this is a defect of the deployment (the IG's
    /// terminology was never loaded), not a transient outage.
    UnknownValueSet,
    /// The ValueSet is known, but the code system of the coded value is not
    /// loaded on the service (absent, or only a `content: not-present`
    /// stub such as HGNC, HGVS or the CDC race codes in `hl7.terminology`),
    /// so the code itself cannot be checked. The HL7 validator reports this
    /// as a warning ("A definition for CodeSystem … could not be found, so
    /// the code cannot be validated"), not as an invalid code.
    UnknownCodeSystem,
}

/// A terminology-service failure (network, unknown ValueSet, ...).
#[derive(Debug, Clone)]
pub struct TerminologyError {
    message: String,
    kind: TerminologyErrorKind,
}

impl TerminologyError {
    /// A failure of kind [`TerminologyErrorKind::Unavailable`].
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: TerminologyErrorKind::Unavailable,
        }
    }

    /// A failure of kind [`TerminologyErrorKind::UnknownValueSet`].
    pub fn unknown_value_set(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: TerminologyErrorKind::UnknownValueSet,
        }
    }

    /// A failure of kind [`TerminologyErrorKind::UnknownCodeSystem`].
    pub fn unknown_code_system(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: TerminologyErrorKind::UnknownCodeSystem,
        }
    }

    pub fn kind(&self) -> TerminologyErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for TerminologyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for TerminologyError {}

/// What a terminology failure on a `required` binding becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TerminologyFailMode {
    /// Every failure is a warning: validation never blocks on terminology
    /// (the default).
    #[default]
    Open,
    /// Every failure is an error, outages included. Code-system checks of
    /// Codings (an unknown LOINC code on an example binding) the service
    /// could not answer are one error per resource as well: with the
    /// service down nothing about those codes is known.
    Closed,
    /// An unknown ValueSet ([`TerminologyErrorKind::UnknownValueSet`]) is an
    /// error — the binding could not have been satisfied by any deployment
    /// state the client controls — while an outage, or a code system the
    /// service has no content for, stays a warning.
    ClosedRequired,
}

impl TerminologyFailMode {
    /// The severity a failure of `kind` is reported with.
    pub fn severity(self, kind: TerminologyErrorKind) -> Severity {
        match (self, kind) {
            (TerminologyFailMode::Open, _) => Severity::Warning,
            (TerminologyFailMode::Closed, _) => Severity::Error,
            (TerminologyFailMode::ClosedRequired, TerminologyErrorKind::UnknownValueSet) => {
                Severity::Error
            }
            (
                TerminologyFailMode::ClosedRequired,
                TerminologyErrorKind::Unavailable | TerminologyErrorKind::UnknownCodeSystem,
            ) => Severity::Warning,
        }
    }
}

/// The outcome of evaluating one constraint.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstraintOutcome {
    Passed,
    Failed,
    /// The expression cannot be evaluated whatever the resource holds (parse
    /// error, a function the engine lacks, a single non-boolean result);
    /// surfaced as a warning issue.
    NotEvaluable(String),
    /// The expression raised an error on this resource's data (a function
    /// that needs a singleton over a repeated element, arithmetic past its
    /// range, more than one result). Surfaced at the constraint's own
    /// severity: an `error` invariant must not be passed by data it fails
    /// to evaluate on.
    EvaluationFailed(String),
    /// The resource itself could not be loaded for evaluation, so no
    /// constraint ran. Surfaced once, as an error: a resource whose
    /// invariants were never checked must not pass as valid.
    ResourceNotLoaded(String),
    /// The evaluator stopped before reaching this constraint: its time
    /// budget for the resource ran out. All such constraints are reported
    /// together as one error, for the same reason as `ResourceNotLoaded`.
    BudgetExhausted(String),
}

/// Evaluates FHIRPath invariants against a resource. Implementations parse
/// the resource once per call and evaluate every constraint against it.
pub trait ConstraintEvaluator: Send + Sync {
    /// Outcomes aligned index-for-index with `constraints`.
    fn evaluate_all(
        &self,
        resource: &Value,
        version: FhirVersion,
        constraints: &[DeferredConstraint<'_>],
    ) -> Vec<ConstraintOutcome>;

    /// As [`evaluate_all`](Self::evaluate_all), with `memberOf()` answered
    /// from `members`. An evaluator that cannot use them ignores them.
    fn evaluate_all_with_members(
        &self,
        resource: &Value,
        version: FhirVersion,
        constraints: &[DeferredConstraint<'_>],
        members: &Arc<MemberOfAnswers>,
    ) -> Vec<ConstraintOutcome> {
        let _ = members;
        self.evaluate_all(resource, version, constraints)
    }

    /// Every evaluation of one resource's invariants in one validation run:
    /// the walk's slice-candidate checks, then the deferred constraints
    /// (twice when `memberOf()` questions had to be asked first). An
    /// implementation that prepares the resource (a typed parse) does that
    /// once per session, on first use — and never when nothing is evaluated.
    /// The default evaluates each call on its own.
    fn session<'a>(
        &'a self,
        resource: &'a Value,
        version: FhirVersion,
    ) -> Box<dyn ConstraintSession + 'a> {
        Box::new(PerCallSession {
            evaluator: self,
            resource,
            version,
        })
    }

    /// The expressions a Questionnaire puts on `response`; `None` when this
    /// evaluator has none (they are then reported as not evaluated).
    fn expressions<'a>(
        &'a self,
        response: &'a Value,
        questionnaire: &'a Value,
        version: FhirVersion,
    ) -> Option<Box<dyn crate::questionnaire::Expressions + 'a>> {
        let _ = (response, questionnaire, version);
        None
    }
}

/// See [`ConstraintEvaluator::session`].
pub trait ConstraintSession: Send + Sync {
    /// Outcomes aligned index-for-index with `constraints`; `memberOf()` is
    /// answered from `members` when given.
    fn evaluate(
        &self,
        constraints: &[DeferredConstraint<'_>],
        members: Option<&Arc<MemberOfAnswers>>,
    ) -> Vec<ConstraintOutcome>;
}

/// A session that shares nothing between calls.
struct PerCallSession<'a, E: ConstraintEvaluator + ?Sized> {
    evaluator: &'a E,
    resource: &'a Value,
    version: FhirVersion,
}

impl<E: ConstraintEvaluator + ?Sized> ConstraintSession for PerCallSession<'_, E> {
    fn evaluate(
        &self,
        constraints: &[DeferredConstraint<'_>],
        members: Option<&Arc<MemberOfAnswers>>,
    ) -> Vec<ConstraintOutcome> {
        match members {
            Some(m) => self.evaluator.evaluate_all_with_members(
                self.resource,
                self.version,
                constraints,
                m,
            ),
            None => self
                .evaluator
                .evaluate_all(self.resource, self.version, constraints),
        }
    }
}

/// `memberOf()` answers for one resource's invariants, filled from the
/// [`TerminologyProvider`]. Questions not yet answered are recorded, so the
/// effects layer can ask them and evaluate again.
#[derive(Default)]
pub struct MemberOfAnswers {
    known: HashMap<(String, String), bool>,
    missed: Mutex<Vec<(String, CodedValue)>>,
    /// Answers `conformsTo()`: does this JSON conform to that profile.
    conformance: Option<Conformance>,
}

/// Whether a JSON value conforms to a profile (structural validation).
pub type Conformance = Arc<dyn Fn(&Value, &str) -> bool + Send + Sync>;

impl std::fmt::Debug for MemberOfAnswers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemberOfAnswers")
            .field("known", &self.known)
            .field("conformance", &self.conformance.is_some())
            .finish()
    }
}

impl MemberOfAnswers {
    /// `conformsTo()`: whether `value` conforms to `profile`, when the
    /// validator supplied a conformance check.
    pub fn conforms(&self, value: &Value, profile: &str) -> Option<bool> {
        self.conformance.as_ref().map(|c| c(value, profile))
    }

    /// The answer for `coded` in `value_set`, or `None` (recorded as asked).
    pub fn lookup(&self, value_set: &str, coded: CodedValue) -> Option<bool> {
        let key = (value_set.to_string(), coded_key(&coded));
        if let Some(b) = self.known.get(&key) {
            return Some(*b);
        }
        self.missed
            .lock()
            .expect("memberOf lock")
            .push((value_set.to_string(), coded));
        None
    }
}

fn coded_key(coded: &CodedValue) -> String {
    match coded {
        CodedValue::Code(c) => format!("code:{c}"),
        CodedValue::Coding(v) => format!("coding:{v}"),
        CodedValue::CodeableConcept(v) => format!("cc:{v}"),
    }
}

/// A borrowed view of one deferred constraint, handed to evaluators.
#[derive(Debug, Clone, Copy)]
pub struct DeferredConstraint<'a> {
    /// Dotted conformance path of the node the constraint attaches to
    /// (rooted at the resource type, numeric indices).
    pub path: &'a str,
    pub id: &'a str,
    pub expression: &'a str,
    /// The constraint belongs to the definition of the resource at `path`
    /// (a `dom-*` / `pat-1` invariant on a contained or entry resource), so
    /// `%resource` is that resource; otherwise it is the innermost resource
    /// *containing* the node (a profile's invariant on `Bundle.entry.resource`
    /// sees the Bundle as `%resource`).
    pub own_resource: bool,
}

/// The handlers for one validation run.
pub struct EffectHandlers<'a> {
    pub terminology: Option<&'a dyn TerminologyProvider>,
    pub constraints: Option<&'a dyn ConstraintEvaluator>,
    /// Constraint ids to skip entirely (e.g. `dom-6`).
    pub suppress_constraints: &'a [String],
    /// How terminology-service failures on required bindings are reported.
    pub terminology_fail: TerminologyFailMode,
    /// Severity of a wrong `display` on a Coding (default warning, as HAPI
    /// and the HL7 validator's `--display-issues-are-warnings`; the HL7
    /// validator's own default is error).
    pub display_issues: Severity,
    /// Check `extensible` bindings too: a coded value from none of the
    /// value set's codes draws a warning (HL7 validator default). Off by
    /// default — only `required` bindings are enforced.
    pub check_extensible: bool,
    /// Report internal narrative hyperlinks (`<a href="#x">`) that resolve
    /// to nothing in the resource (error, as the HL7 validator does).
    pub narrative_links: bool,
    /// Resource-specific rules beyond any profile, as the HL7 validator
    /// checks them: defining canonical URLs must be absolute, RFC 3986
    /// Identifier values must be URIs, CodeSystem/ValueSet authoring rules
    /// (counts, supplements, property definitions, include systems).
    pub resource_rules: bool,
    /// The HL7 validator's best-practice warnings (an Observation without
    /// a subject or performer).
    pub best_practice: bool,
    /// Verify `Bundle.signature` (JWS) as the HL7 validator does; `None`
    /// skips signatures.
    pub signatures: Option<&'a crate::signature::SignatureOptions>,
    /// Check every QuestionnaireResponse against its Questionnaire, looked
    /// up here unless it was sent along ([`crate::questionnaire`]); `None`
    /// skips the check.
    pub questionnaires: Option<&'a dyn crate::questionnaire::QuestionnaireSource>,
    /// The SearchParameters a CapabilityStatement's `searchParam.definition`
    /// names, so its `type` can be held to theirs; `None` skips the check.
    pub search_parameters: Option<&'a dyn SearchParameterSource>,
}

/// Looks SearchParameters up by canonical URL.
pub trait SearchParameterSource: Send + Sync {
    /// The `type` (`token`, `string`, ...) of the SearchParameter `canonical`
    /// names, and its canonical as reported (`url|version`), when known.
    fn search_parameter(&self, canonical: &str) -> Option<(String, String)>;
}

impl Default for EffectHandlers<'_> {
    fn default() -> Self {
        Self {
            terminology: None,
            constraints: None,
            suppress_constraints: &[],
            terminology_fail: TerminologyFailMode::default(),
            display_issues: Severity::Warning,
            check_extensible: false,
            narrative_links: false,
            resource_rules: false,
            best_practice: false,
            signatures: None,
            questionnaires: None,
            search_parameters: None,
        }
    }
}

const ELE_1: &str = "hasValue() or (children().count() > id.count())";
const EXT_1: &str = "extension.exists() != value.exists()";

/// ele-1 / ext-1 (with their standard expressions) decided on the JSON at
/// `path`, as their FHIRPath evaluates on the typed model; `None` for any
/// other invariant. A path that names nothing passes (an empty focus).
///
/// - ele-1 `hasValue() or (children().count() > id.count())`: a primitive
///   with a value passes; otherwise the node needs a child other than `id`
///   (a primitive's children are its sidecar's extensions).
/// - ext-1 `extension.exists() != value.exists()`: exactly one of nested
///   extensions and a `value[x]` (a value carried only by its `_valueX`
///   sidecar exists too).
fn native_outcome(
    resource: &Value,
    version: FhirVersion,
    path: &str,
    id: &str,
    expression: &str,
) -> Option<ConstraintOutcome> {
    let ele1 = id == "ele-1" && expression == ELE_1;
    let ext1 = id == "ext-1" && expression == EXT_1;
    if !ele1 && !ext1 {
        return native_resource_rule(resource, path, id, expression)
            .or_else(|| native_type_rule(resource, version, path, id, expression));
    }
    // Navigate; remember the parent object and key for primitives.
    let mut segments = path.split('.');
    segments.next(); // the resource type
    let mut node = resource;
    let mut parent: Option<(&Value, &str, Option<usize>)> = None;
    for segment in segments {
        if let Ok(index) = segment.parse::<usize>() {
            let Some(item) = node.as_array().and_then(|a| a.get(index)) else {
                return Some(ConstraintOutcome::Passed);
            };
            if let Some((p, k, None)) = parent {
                parent = Some((p, k, Some(index)));
            }
            node = item;
            continue;
        }
        let Some(obj) = node.as_object() else {
            return Some(ConstraintOutcome::Passed);
        };
        // `_name` is the primitive `name` (value + sidecar).
        let name = segment.strip_prefix('_').unwrap_or(segment);
        let child = obj.get(name).or_else(|| obj.get(&format!("_{name}")));
        let Some(child) = child else {
            return Some(ConstraintOutcome::Passed);
        };
        parent = Some((node, name, None));
        node = child;
    }
    let items: Vec<(&Value, Option<&Value>)> = match (node, parent) {
        // A whole array as focus: every item.
        (Value::Array(items), Some((p, name, None))) => {
            let side = p.get(format!("_{name}")).and_then(Value::as_array);
            items
                .iter()
                .enumerate()
                .map(|(i, item)| (item, side.and_then(|s| s.get(i))))
                .collect()
        }
        (node, Some((p, name, index))) => {
            let side = p.get(format!("_{name}"));
            let side = match index {
                Some(i) => side.and_then(Value::as_array).and_then(|s| s.get(i)),
                None => side.filter(|s| s.is_object()),
            };
            // Reached through the sidecar key itself: the value may sit
            // under the plain name.
            let value = match (
                node.is_object() && side.is_some_and(|s| std::ptr::eq(s, node)),
                index,
            ) {
                (true, None) => p.get(name).unwrap_or(&Value::Null),
                (true, Some(i)) => p
                    .get(name)
                    .and_then(Value::as_array)
                    .and_then(|a| a.get(i))
                    .unwrap_or(&Value::Null),
                _ => node,
            };
            vec![(value, side)]
        }
        (node, None) => vec![(node, None)],
    };
    let passes = |value: &Value, side: Option<&Value>| -> bool {
        let non_id_member = |v: &Value| {
            v.as_object().is_some_and(|o| {
                o.iter().any(|(k, v)| {
                    k != "id"
                        && k != "fhir_comments"
                        && !v.is_null()
                        && !(v.is_array() && v.as_array().is_some_and(|a| a.is_empty()))
                })
            })
        };
        if ele1 {
            match value {
                Value::String(_) | Value::Number(_) | Value::Bool(_) => true,
                Value::Object(_) => non_id_member(value),
                // A primitive without a value: its sidecar's extensions are
                // its children. A sidecar with only an id is reported by the
                // walk itself (it is an ele-1 failure the typed model never
                // sees), so it passes here rather than twice.
                _ => side.is_none_or(|s| {
                    non_id_member(s) || s.as_object().is_some_and(|o| o.keys().all(|k| k == "id"))
                }),
            }
        } else {
            let Some(obj) = value.as_object() else {
                return true;
            };
            let has_extension = obj
                .get("extension")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            let has_value = obj.keys().any(|k| {
                let k = k.strip_prefix('_').unwrap_or(k);
                k.strip_prefix("value")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
            });
            has_extension != has_value
        }
    };
    if items.iter().all(|(v, side)| passes(v, *side)) {
        Some(ConstraintOutcome::Passed)
    } else {
        Some(ConstraintOutcome::Failed)
    }
}

/// The Bundle and DomainResource invariants (R4 expressions) decided on
/// the JSON; their FHIRPath navigates whole entries and contained resources
/// through the typed model, which copies them (bdl-3 alone measured 1.4 ms
/// on a 9-entry document Bundle).
fn native_resource_rule(
    resource: &Value,
    path: &str,
    id: &str,
    expression: &str,
) -> Option<ConstraintOutcome> {
    type Rule = fn(&Value) -> bool;
    fn has(v: &Value, k: &str) -> bool {
        v.get(k).is_some_and(|x| match x {
            Value::Null => false,
            Value::Array(a) => !a.is_empty(),
            _ => true,
        })
    }
    fn items<'v>(v: &'v Value, k: &str) -> &'v [Value] {
        v.get(k)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    fn bundle_type(v: &Value) -> &str {
        v.get("type").and_then(Value::as_str).unwrap_or_default()
    }
    let rule: Rule = match (id, expression) {
        ("dom-2", "contained.contained.empty()") => {
            |r| items(r, "contained").iter().all(|c| !has(c, "contained"))
        }
        ("dom-4", "contained.meta.versionId.empty() and contained.meta.lastUpdated.empty()") => {
            |r| {
                items(r, "contained").iter().all(|c| {
                    c.get("meta")
                        .is_none_or(|m| !has(m, "versionId") && !has(m, "lastUpdated"))
                })
            }
        }
        ("dom-5", "contained.meta.security.empty()") => |r| {
            items(r, "contained")
                .iter()
                .all(|c| c.get("meta").is_none_or(|m| !has(m, "security")))
        },
        ("bdl-1", "total.empty() or (type = 'searchset') or (type = 'history')") => {
            |b| !has(b, "total") || matches!(bundle_type(b), "searchset" | "history")
        }
        ("bdl-2", "entry.search.empty() or (type = 'searchset')") => {
            |b| bundle_type(b) == "searchset" || items(b, "entry").iter().all(|e| !has(e, "search"))
        }
        (
            "bdl-3",
            "entry.all(request.exists() = (%resource.type = 'batch' or %resource.type = 'transaction' or %resource.type = 'history'))",
        ) => |b| {
            let wanted = matches!(bundle_type(b), "batch" | "transaction" | "history");
            items(b, "entry")
                .iter()
                .all(|e| has(e, "request") == wanted)
        },
        (
            "bdl-4",
            "entry.all(response.exists() = (%resource.type = 'batch-response' or %resource.type = 'transaction-response' or %resource.type = 'history'))",
        ) => |b| {
            let wanted = matches!(
                bundle_type(b),
                "batch-response" | "transaction-response" | "history"
            );
            items(b, "entry")
                .iter()
                .all(|e| has(e, "response") == wanted)
        },
        ("bdl-5", "resource.exists() or request.exists() or response.exists()") => {
            |e| has(e, "resource") || has(e, "request") || has(e, "response")
        }
        (
            "bdl-7",
            "(type = 'history') or entry.where(fullUrl.exists()).select(fullUrl&resource.meta.versionId).isDistinct()",
        ) => |b| {
            if bundle_type(b) == "history" {
                return true;
            }
            let mut seen = HashSet::new();
            items(b, "entry")
                .iter()
                .filter_map(|e| e.get("fullUrl").and_then(Value::as_str).map(|f| (f, e)))
                .all(|(full_url, e)| {
                    let version = e
                        .get("resource")
                        .and_then(|r| r.get("meta"))
                        .and_then(|m| m.get("versionId"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    seen.insert(format!("{full_url}{version}"))
                })
        },
        ("bdl-8", "fullUrl.contains('/_history/').not()") => |e| {
            e.get("fullUrl")
                .and_then(Value::as_str)
                .is_none_or(|f| !f.contains("/_history/"))
        },
        _ => return None,
    };
    let mut node = resource;
    for segment in path.split('.').skip(1) {
        let next = match segment.parse::<usize>() {
            Ok(index) => node.as_array().and_then(|a| a.get(index)),
            Err(_) => node.get(segment),
        };
        match next {
            Some(n) => node = n,
            None => return Some(ConstraintOutcome::Passed),
        }
    }
    // bdl-8 on an entry without fullUrl evaluates to empty (`{}.not()`),
    // which only the evaluator's empty-result policy can decide.
    if id == "bdl-8" {
        let entries: &[Value] = match node {
            Value::Array(a) => a,
            other => std::slice::from_ref(other),
        };
        if entries.iter().any(|e| e.get("fullUrl").is_none()) {
            return None;
        }
    }
    let ok = match node {
        Value::Array(nodes) => nodes.iter().all(rule),
        Value::Object(_) => rule(node),
        _ => true,
    };
    Some(if ok {
        ConstraintOutcome::Passed
    } else {
        ConstraintOutcome::Failed
    })
}

/// ref-1 and the narrative invariants txt-1 / txt-2 (R4 expressions)
/// decided without FHIRPath. ref-1 needs `%rootResource` (the resource
/// holding the Reference, or its container when that one is contained), as
/// the evaluator binds it; a Reference without `reference` has nothing to
/// resolve and passes.
fn native_type_rule(
    resource: &Value,
    version: FhirVersion,
    path: &str,
    id: &str,
    expression: &str,
) -> Option<ConstraintOutcome> {
    const REF_1: &str = "reference.startsWith('#').not() or (reference.substring(1).trace('url') in %rootResource.contained.id.trace('ids'))";
    let txt = matches!((id, expression), ("txt-1" | "txt-2", "htmlChecks()"));
    if !(txt || (id == "ref-1" && expression == REF_1)) {
        return None;
    }
    #[cfg(not(feature = "fhirpath"))]
    if txt {
        return None;
    }
    #[cfg(feature = "R6")]
    if txt && matches!(version, FhirVersion::R6) {
        return None; // R6 folds the content rule into txt-1
    }
    let _ = version;
    // Navigate, remembering the resources passed and how each was reached.
    let mut node = resource;
    let mut resources: Vec<(&Value, bool)> = vec![(resource, false)];
    let mut last_key = "";
    for segment in path.split('.').skip(1) {
        let next = match segment.parse::<usize>() {
            Ok(index) => node.as_array().and_then(|a| a.get(index)),
            Err(_) => {
                last_key = segment;
                node.get(segment)
            }
        };
        let Some(next) = next else {
            return Some(ConstraintOutcome::Passed);
        };
        node = next;
        if node.get("resourceType").and_then(Value::as_str).is_some() {
            resources.push((node, last_key == "contained"));
        }
    }
    let items: &[Value] = match node {
        Value::Array(a) => a,
        other => std::slice::from_ref(other),
    };
    if txt {
        #[cfg(feature = "fhirpath")]
        {
            let check: fn(&str) -> bool = if id == "txt-1" {
                helios_fhirpath::check_html_names
            } else {
                helios_fhirpath::check_html_content
            };
            // `htmlChecks()` on anything but one xhtml string is false.
            let ok = items.iter().all(|v| v.as_str().is_some_and(check));
            return Some(if ok {
                ConstraintOutcome::Passed
            } else {
                ConstraintOutcome::Failed
            });
        }
        #[cfg(not(feature = "fhirpath"))]
        return None;
    }
    // ref-1
    let at = resources.len() - 1;
    let root = if resources[at].1 && at > 0 {
        resources[at - 1].0
    } else {
        resources[at].0
    };
    let contained: Vec<&str> = root
        .get("contained")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("id").and_then(Value::as_str))
        .collect();
    let mut ok = true;
    for item in items {
        match item.get("reference").and_then(Value::as_str) {
            // Nothing to resolve. R4's expression evaluates to empty here,
            // and the HL7 validator guards it with `reference.exists()
            // implies`, as later releases do.
            None => {}
            // A bare `#` is the container, which only a contained resource
            // can refer to (the guard later releases of ref-1 add:
            // `reference = '#' and %rootResource != %resource`).
            Some("#") => ok &= resources[at].1 && at > 0,
            Some(r) if !r.starts_with('#') => {}
            Some(r) => ok &= contained.contains(&&r[1..]),
        }
    }
    Some(if ok {
        ConstraintOutcome::Passed
    } else {
        ConstraintOutcome::Failed
    })
}

/// Execute the deferred obligations, appending issues to `errors`.
pub async fn execute(
    resource: &Value,
    version: FhirVersion,
    deferred: &[Deferred],
    handlers: &EffectHandlers<'_>,
    errors: &mut Vec<ValidationError>,
) {
    execute_with(resource, version, deferred, handlers, None, errors).await;
}

/// [`execute`], with `conformsTo()` answered by `conformance`.
pub async fn execute_with(
    resource: &Value,
    version: FhirVersion,
    deferred: &[Deferred],
    handlers: &EffectHandlers<'_>,
    conformance: Option<Conformance>,
    errors: &mut Vec<ValidationError>,
) {
    let session = handlers.constraints.map(|e| e.session(resource, version));
    execute_in_session(
        resource,
        version,
        deferred,
        handlers,
        conformance,
        session.as_deref(),
        errors,
    )
    .await;
}

/// [`execute_with`], with the invariants evaluated in `session` — the
/// caller's, so a parse it already paid for is not repeated. `None` when
/// there is no constraint evaluator.
pub(crate) async fn execute_in_session(
    resource: &Value,
    version: FhirVersion,
    deferred: &[Deferred],
    handlers: &EffectHandlers<'_>,
    conformance: Option<Conformance>,
    session: Option<&dyn ConstraintSession>,
    errors: &mut Vec<ValidationError>,
) {
    let timing = tracing::enabled!(target: "helios_fhir_validator::timing", tracing::Level::DEBUG);
    let started = std::time::Instant::now();
    execute_constraints(
        resource,
        version,
        deferred,
        handlers,
        conformance,
        session,
        errors,
    )
    .await;
    let constraints = started.elapsed();
    execute_terminology(resource, deferred, handlers, errors).await;
    if timing {
        tracing::debug!(
            target: "helios_fhir_validator::timing",
            deferred = deferred.len(),
            constraints_us = constraints.as_micros() as u64,
            terminology_us = (started.elapsed() - constraints).as_micros() as u64,
            "validation effects"
        );
    }
}

async fn execute_constraints(
    resource: &Value,
    version: FhirVersion,
    deferred: &[Deferred],
    handlers: &EffectHandlers<'_>,
    conformance: Option<Conformance>,
    session: Option<&dyn ConstraintSession>,
    errors: &mut Vec<ValidationError>,
) {
    let Some(evaluator) = session else {
        return;
    };

    // Select, filter, and dedup — preserving deferred order.
    let mut seen: HashSet<(String, String)> = HashSet::new();
    #[allow(clippy::type_complexity)]
    let mut selected: Vec<(&str, &str, &str, Option<&str>, Severity, bool)> = Vec::new();
    for d in deferred {
        let Deferred::Constraint {
            path,
            id,
            expression,
            human,
            severity,
            own_resource,
        } = d
        else {
            continue;
        };
        let issue_severity = match severity.as_deref() {
            None | Some("error") => Severity::Error,
            Some("warning") => Severity::Warning,
            _ => continue, // guideline and unknown severities: not evaluated
        };
        if handlers.suppress_constraints.iter().any(|s| s == id) {
            continue;
        }
        if !seen.insert((path.clone(), id.clone())) {
            continue; // same constraint from several cooperative layers
        }
        selected.push((
            path,
            id,
            expression,
            human.as_deref(),
            issue_severity,
            *own_resource,
        ));
    }
    if selected.is_empty() {
        return;
    }

    // ele-1 and ext-1 sit on almost every element; they are decided on the
    // JSON directly (same semantics as their FHIRPath, see `native_outcome`),
    // which keeps them off the FHIRPath engine — on a document Bundle they
    // are most of the invariants evaluated.
    let native: Vec<Option<ConstraintOutcome>> = selected
        .iter()
        .map(|(path, id, expression, ..)| native_outcome(resource, version, path, id, expression))
        .collect();
    let refs: Vec<DeferredConstraint<'_>> = selected
        .iter()
        .zip(&native)
        .filter(|(_, n)| n.is_none())
        .map(
            |((path, id, expression, _, _, own_resource), _)| DeferredConstraint {
                path,
                id,
                expression,
                own_resource: *own_resource,
            },
        )
        .collect();
    let wants_conformance =
        conformance.is_some() && refs.iter().any(|c| c.expression.contains("conformsTo("));
    let evaluated = if refs.is_empty() {
        Vec::new()
    } else if let Some(tx) = handlers.terminology
        && refs.iter().any(|c| c.expression.contains("memberOf("))
    {
        // Two passes: the first records the memberOf() questions, the
        // provider answers them, the second evaluates with the answers.
        let first = Arc::new(MemberOfAnswers {
            conformance: conformance.clone(),
            ..Default::default()
        });
        let outcomes = crate::engine::on_large_stack(|| evaluator.evaluate(&refs, Some(&first)));
        let asked = std::mem::take(&mut *first.missed.lock().expect("memberOf lock"));
        if asked.is_empty() {
            outcomes
        } else {
            let checks: Vec<(&str, &CodedValue)> =
                asked.iter().map(|(vs, c)| (vs.as_str(), c)).collect();
            let answers = tx.validate_codes(&checks).await;
            let mut known = HashMap::new();
            for ((vs, coded), answer) in asked.iter().zip(answers) {
                if let Ok(b) = answer {
                    known.insert((vs.clone(), coded_key(coded)), b);
                }
            }
            let second = Arc::new(MemberOfAnswers {
                known,
                missed: Mutex::default(),
                conformance,
            });
            crate::engine::on_large_stack(|| evaluator.evaluate(&refs, Some(&second)))
        }
    } else if wants_conformance {
        let answers = Arc::new(MemberOfAnswers {
            conformance,
            ..Default::default()
        });
        crate::engine::on_large_stack(|| evaluator.evaluate(&refs, Some(&answers)))
    } else {
        crate::engine::on_large_stack(|| evaluator.evaluate(&refs, None))
    };
    debug_assert_eq!(evaluated.len(), refs.len(), "evaluator must align outcomes");
    // A resource that does not parse into the typed model leaves every
    // FHIRPath invariant unloaded; the natively decided ones follow, so the
    // report collapses to one error for the resource.
    let parse_failure = match evaluated.first() {
        Some(ConstraintOutcome::ResourceNotLoaded(first)) => Some(first.clone()),
        _ => None,
    };
    let mut evaluated = evaluated.into_iter();
    let outcomes: Vec<ConstraintOutcome> = native
        .into_iter()
        .map(|n| match (n, &parse_failure) {
            (Some(_), Some(detail)) => ConstraintOutcome::ResourceNotLoaded(detail.clone()),
            (Some(outcome), None) => outcome,
            (None, _) => evaluated.next().unwrap_or(ConstraintOutcome::Passed),
        })
        .collect();

    // The resource could not be loaded: one error for the resource in place
    // of a warning per constraint. Failing closed here does not depend on the
    // structural walk having reported whatever the evaluator tripped over.
    if let Some(detail) = outcomes.iter().find_map(|o| match o {
        ConstraintOutcome::ResourceNotLoaded(detail) => Some(detail),
        _ => None,
    }) {
        let root = selected[0].0.split('.').next().unwrap_or_default();
        errors.push(ValidationError::new(
            ErrorKind::FhirpathConstraint,
            root.to_string(),
            messages::constraints_not_run(detail),
        ));
        return;
    }

    // Constraints the evaluator did not reach: one error for the resource
    // after the issues of those it did, in place of an issue per constraint
    // (a resource large enough to run out the budget has a lot of them).
    let total = outcomes.len();
    let mut not_reached: Option<(usize, String)> = None;

    for ((path, id, _, human, severity, _), outcome) in selected.iter().zip(outcomes) {
        match outcome {
            ConstraintOutcome::ResourceNotLoaded(_) => {}
            ConstraintOutcome::BudgetExhausted(detail) => match &mut not_reached {
                Some((count, _)) => *count += 1,
                None => not_reached = Some((1, detail)),
            },
            ConstraintOutcome::Passed => {}
            ConstraintOutcome::Failed
                if *id == "dom-3" && contained_all_referenced(resource, path) => {}
            ConstraintOutcome::Failed => {
                errors.push(
                    ValidationError::new(
                        ErrorKind::FhirpathConstraint,
                        path.to_string(),
                        messages::fhirpath_constraint(id, *human),
                    )
                    .with_severity(*severity)
                    .with_extra("constraint", Value::String(id.to_string())),
                );
            }
            ConstraintOutcome::EvaluationFailed(detail) => {
                errors.push(
                    ValidationError::new(
                        ErrorKind::FhirpathConstraint,
                        path.to_string(),
                        messages::constraint_not_evaluable(id, &detail),
                    )
                    .with_severity(*severity)
                    .with_extra("constraint", Value::String(id.to_string())),
                );
            }
            ConstraintOutcome::NotEvaluable(detail) => {
                errors.push(
                    ValidationError::new(
                        ErrorKind::FhirpathConstraint,
                        path.to_string(),
                        messages::constraint_not_evaluable(id, &detail),
                    )
                    .with_severity(Severity::Warning)
                    .with_extra("constraint", Value::String(id.to_string())),
                );
            }
        }
    }

    if let Some((count, detail)) = not_reached {
        let root = selected[0].0.split('.').next().unwrap_or_default();
        errors.push(ValidationError::new(
            ErrorKind::FhirpathConstraint,
            root.to_string(),
            messages::constraints_not_reached(count, total, &detail),
        ));
    }
}

/// What one terminology question in [`execute_terminology`] was asked for.
enum Asked<'a> {
    /// A `required` or (with [`EffectHandlers::check_extensible`])
    /// `extensible` binding on the node at `path`.
    Binding {
        path: &'a String,
        binding: &'a Binding,
        value: &'a Value,
        coded: CodedValue,
    },
    /// A Coding at `path` (dotted, numeric indices).
    Coding { path: String, coding: &'a Value },
    /// A code a ValueSet's `compose` lists (`include.concept`): only that
    /// its code system defines it is checked.
    Listed { path: String, coding: &'a Value },
    /// A ConceptMap source/target code ([`crate::terminology::MapCode`],
    /// by position): does the group's code system define it?
    MapCode { index: usize, coding: &'a Value },
    /// Is item `item` of slicing `slicing` ([`Deferred::SliceMembership`],
    /// by position in `deferred`) in the value set of slice `slice`?
    SliceMember {
        slicing: usize,
        item: usize,
        slice: usize,
        coded: CodedValue,
    },
}

/// Bindings and per-coding code-system checks, asked of the provider in
/// one call (one round trip for a remote provider).
async fn execute_terminology(
    resource: &Value,
    deferred: &[Deferred],
    handlers: &EffectHandlers<'_>,
    errors: &mut Vec<ValidationError>,
) {
    let Some(provider) = handlers.terminology else {
        return;
    };

    // Every value set bound at each path, across the cooperative layers.
    let mut bound: std::collections::HashMap<&str, Vec<(&str, Option<&str>)>> =
        std::collections::HashMap::new();
    for d in deferred {
        if let Deferred::Binding { path, binding, .. } = d {
            let vs = binding.value_set.split('|').next().unwrap_or_default();
            let entry = bound.entry(path.as_str()).or_default();
            if !entry
                .iter()
                .any(|(v, s)| *v == vs && *s == binding.strength.as_deref())
            {
                entry.push((vs, binding.strength.as_deref()));
            }
        }
    }
    let mut extensible_seen: HashSet<(&str, &str)> = HashSet::new();

    let listed = crate::terminology::listed_concepts(
        resource,
        resource
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let map_codes = crate::terminology::concept_map_codes(
        resource,
        resource
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let mut asked: Vec<Asked<'_>> = Vec::new();
    for d in deferred {
        let Deferred::Binding {
            path,
            binding,
            value,
            type_hint,
        } = d
        else {
            continue;
        };
        match binding.strength.as_deref() {
            Some("required") => {}
            Some("extensible") if handlers.check_extensible => {}
            _ => continue,
        }
        let Some(coded) = coded_value(value, type_hint.as_deref()) else {
            continue; // shape not coded (e.g. null gap) — structural checks own it
        };
        if restated_later(
            binding,
            bound.get(path.as_str()).map(Vec::as_slice).unwrap_or(&[]),
        ) {
            continue;
        }
        // CapabilityStatement.format is "xml | json | ttl | mime type": the
        // short forms are no BCP-13 codes but the spec allows them.
        if is_capability_format_shorthand(path, &binding.value_set, &coded) {
            continue;
        }
        if binding.strength.as_deref() == Some("extensible") {
            let vs = binding.value_set.split('|').next().unwrap_or_default();
            // A text-only concept satisfies an extensible binding; a bare
            // `code` (Address.state & co.) is not judged — its system is
            // implied and often external (USPS), so a negative answer is
            // mostly the service not knowing the system.
            if !has_code(&coded) || matches!(coded, CodedValue::Code(_)) {
                continue;
            }
            if !extensible_seen.insert((path.as_str(), vs)) {
                continue; // same set from several layers (`|4.0.1` or not)
            }
            if overridden(
                vs,
                bound.get(path.as_str()).map(Vec::as_slice).unwrap_or(&[]),
            ) {
                continue;
            }
        }
        asked.push(Asked::Binding {
            path,
            binding,
            value,
            coded,
        });
    }
    // Slice membership by value set. Several layers (a profile and the
    // profile it constrains) restate one slicing; ask each array once.
    let mut slicings: Vec<&Deferred> = Vec::new();
    for d in deferred {
        let Deferred::SliceMembership { path, slices, .. } = d else {
            continue;
        };
        let duplicate = slicings.iter().any(|seen| {
            matches!(seen, Deferred::SliceMembership { path: p, slices: s, .. } if p == path && s == slices)
        });
        if !duplicate {
            slicings.push(d);
        }
    }
    for (slicing, d) in slicings.iter().enumerate() {
        let Deferred::SliceMembership { items, .. } = d else {
            continue;
        };
        for (item, (_, values)) in items.iter().enumerate() {
            for (slice, value) in values.iter().enumerate() {
                if value.is_null() {
                    continue;
                }
                let Some(coded) = coded_value(value, None) else {
                    continue;
                };
                asked.push(Asked::SliceMember {
                    slicing,
                    item,
                    slice,
                    coded,
                });
            }
        }
    }
    let root = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    for (path, coding) in crate::terminology::codings(resource, root) {
        // `system|version` is no code-system URL (the version belongs in
        // Coding.version); in the HL7 namespaces it can never resolve.
        if let Some(system) = coding.get("system").and_then(Value::as_str)
            && system.contains('|')
            && crate::terminology::must_resolve(system)
        {
            errors.push(ValidationError::new(
                ErrorKind::UnknownCodeSystem,
                format!("{path}.system"),
                messages::url_unresolved(system),
            ));
            continue;
        }
        // Only what can produce an issue is asked: a display to judge, an
        // HL7-namespace system that must resolve, or a code its code system
        // must define.
        let has_display = coding.get("display").is_some_and(Value::is_string);
        let system = coding.get("system").and_then(Value::as_str);
        let hl7 = system.is_some_and(crate::terminology::must_resolve);
        let has_code = system.is_some() && coding.get("code").is_some_and(Value::is_string);
        if !has_display && !hl7 && !has_code {
            continue;
        }
        asked.push(Asked::Coding { path, coding });
    }
    // A Quantity's coded unit is held to its code system like a Coding's
    // code (the HL7 validator: "Unknown code 'tbl' in the CodeSystem
    // 'http://unitsofmeasure.org'").
    for (path, quantity) in crate::terminology::quantities(resource, root) {
        asked.push(Asked::Coding {
            path,
            coding: quantity,
        });
    }
    for (path, coding) in &listed {
        asked.push(Asked::Listed {
            path: path.clone(),
            coding,
        });
    }
    for (index, map_code) in map_codes.iter().enumerate() {
        if let Some(coding) = &map_code.coding {
            asked.push(Asked::MapCode { index, coding });
        }
    }
    if asked.is_empty() && slicings.is_empty() && map_codes.is_empty() {
        return;
    }
    let requests: Vec<TxCheck<'_>> = asked
        .iter()
        .map(|a| match a {
            Asked::Binding { binding, coded, .. } => {
                TxCheck::InValueSet(binding.value_set.as_str(), coded)
            }
            Asked::Coding { coding, .. }
            | Asked::Listed { coding, .. }
            | Asked::MapCode { coding, .. } => TxCheck::Coding(coding),
            Asked::SliceMember {
                slicing,
                slice,
                coded,
                ..
            } => {
                let Deferred::SliceMembership { slices, .. } = slicings[*slicing] else {
                    unreachable!("slicings holds slice memberships only")
                };
                TxCheck::InValueSet(slices[*slice].value_set.as_str(), coded)
            }
        })
        .collect();
    let language = resource.get("language").and_then(Value::as_str);
    let verdicts = if requests.is_empty() {
        Vec::new()
    } else {
        provider.check_in_language(&requests, language).await
    };
    debug_assert_eq!(verdicts.len(), asked.len(), "provider must align verdicts");

    // Membership answers per slicing: [item][slice] = Some(member) or None
    // (absent value, or the service could not judge).
    let mut membership: Vec<Vec<Vec<Option<bool>>>> = slicings
        .iter()
        .map(|d| match d {
            Deferred::SliceMembership { items, slices, .. } => {
                vec![vec![None; slices.len()]; items.len()]
            }
            _ => Vec::new(),
        })
        .collect();
    let mut undecided: Vec<bool> = vec![false; slicings.len()];
    for (asked, verdict) in asked.iter().zip(&verdicts) {
        if let Asked::SliceMember {
            slicing,
            item,
            slice,
            ..
        } = asked
        {
            match verdict {
                Ok(v) => membership[*slicing][*item][*slice] = Some(v.valid),
                Err(_) => undecided[*slicing] = true,
            }
        }
    }
    for (index, d) in slicings.iter().enumerate() {
        slice_membership_issues(d, &membership[index], undecided[index], errors);
    }

    // A versioned Coding whose system|version the service does not know:
    // ask again without the version to tell an unknown version of a known
    // code system (a warning, as the HL7 validator reports it) from a
    // system nobody defines.
    let versioned_unknown: Vec<(usize, Value)> = asked
        .iter()
        .zip(&verdicts)
        .enumerate()
        .filter_map(|(i, (a, v))| match (a, v) {
            (Asked::Coding { coding, .. }, Ok(v))
                if v.unknown_system && coding.get("version").is_some() =>
            {
                let mut bare = (*coding).clone();
                bare.as_object_mut()?.remove("version");
                bare.as_object_mut()?.remove("display");
                Some((i, bare))
            }
            _ => None,
        })
        .collect();
    let mut unknown_version: HashSet<usize> = HashSet::new();
    if !versioned_unknown.is_empty() {
        let again: Vec<TxCheck<'_>> = versioned_unknown
            .iter()
            .map(|(_, c)| TxCheck::Coding(c))
            .collect();
        for ((i, _), verdict) in versioned_unknown.iter().zip(provider.check(&again).await) {
            if verdict.is_ok_and(|v| !v.unknown_system) {
                unknown_version.insert(*i);
            }
        }
    }

    let mut map_code_invalid = vec![false; map_codes.len()];
    // Code-system checks (Codings, listed and ConceptMap codes) the service
    // could not answer: `(path, reason)`. Silently skipped unless the
    // failure policy is `closed`, where they are one error (below).
    let mut code_outages: Vec<(String, String)> = Vec::new();
    // A required binding already reported an outage as an error.
    let mut outage_reported = false;
    for (index, (asked, verdict)) in asked.iter().zip(verdicts).enumerate() {
        match asked {
            Asked::Binding {
                path,
                binding,
                value,
                coded,
            } => {
                let required = binding.strength.as_deref() == Some("required");
                match verdict {
                    Ok(v) if v.valid => {}
                    Ok(_) if required => {
                        // A bare `code` from none of the value set's systems:
                        // the HL7 validator first reports that no system can
                        // be determined for it, then the binding failure.
                        if let CodedValue::Code(code) = coded {
                            errors.push(ValidationError::new(
                                ErrorKind::TerminologyBinding,
                                (*path).clone(),
                                format!(
                                    "The System URI could not be determined for the code '{code}' in the ValueSet '{}'",
                                    binding.value_set
                                ),
                            ));
                        }
                        errors.push(
                            ValidationError::new(
                                ErrorKind::TerminologyBinding,
                                (*path).clone(),
                                messages::terminology_binding(value, &binding.value_set),
                            )
                            .with_extra(
                                "binding",
                                serde_json::to_value(binding).expect("binding serializes"),
                            ),
                        );
                    }
                    Ok(_) => {
                        errors.push(
                            ValidationError::new(
                                ErrorKind::TerminologyBinding,
                                (*path).clone(),
                                messages::extensible_binding(coded, &binding.value_set),
                            )
                            .with_severity(Severity::Warning),
                        );
                    }
                    Err(e) if required => {
                        let severity = handlers.terminology_fail.severity(e.kind());
                        // An outage says nothing about the data: its own
                        // kind (OperationOutcome `exception`), so clients
                        // and operators can tell it from an invalid code.
                        let kind = if e.kind() == TerminologyErrorKind::Unavailable {
                            outage_reported |= severity == Severity::Error;
                            ErrorKind::TerminologyUnavailable
                        } else {
                            ErrorKind::TerminologyBinding
                        };
                        errors.push(
                            ValidationError::new(
                                kind,
                                (*path).clone(),
                                messages::terminology_unavailable(&binding.value_set, e.message()),
                            )
                            .with_severity(severity),
                        );
                    }
                    // An extensible binding the service cannot judge says
                    // nothing about the data.
                    Err(_) => {}
                }
            }
            Asked::SliceMember { .. } => {} // judged above
            Asked::MapCode { index, coding } => {
                if let Err(e) = &verdict
                    && e.kind() != TerminologyErrorKind::UnknownCodeSystem
                {
                    code_outages.push((map_codes[*index].path.clone(), e.message().to_string()));
                }
                if let Ok(TxVerdict {
                    unknown_code: Some(message),
                    unknown_system: false,
                    ..
                }) = &verdict
                    && reportable_unknown_code(coding)
                {
                    map_code_invalid[*index] = true;
                    let map_code = &map_codes[*index];
                    let system = coding
                        .get("system")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    // The code system's own version, as the service named it.
                    let version = coding
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            message
                                .split_once("' version '")
                                .and_then(|(_, rest)| rest.split_once('\''))
                                .map(|(v, _)| v.to_string())
                        });
                    let canonical = match version {
                        Some(v) => format!("{system}|{v}"),
                        None => system.to_string(),
                    };
                    errors.push(ValidationError::new(
                        ErrorKind::TerminologyBinding,
                        map_code.path.clone(),
                        format!(
                            "The {} code '{}' is not valid in the code system {canonical}",
                            map_code.side, map_code.code
                        ),
                    ));
                }
            }
            Asked::Listed { path, coding } => {
                if let Err(e) = &verdict
                    && e.kind() != TerminologyErrorKind::UnknownCodeSystem
                {
                    code_outages.push((path.clone(), e.message().to_string()));
                }
                if let Ok(TxVerdict {
                    unknown_code: Some(message),
                    unknown_system: false,
                    ..
                }) = &verdict
                    && reportable_unknown_code(coding)
                {
                    // Worded and placed as the HL7 validator reports it.
                    let text = |k: &str| coding.get(k).and_then(Value::as_str).unwrap_or_default();
                    errors.push(ValidationError::new(
                        ErrorKind::TerminologyBinding,
                        path.clone(),
                        format!(
                            "The code '{}' is not valid in the system {} ({message})",
                            text("code"),
                            text("system")
                        ),
                    ));
                }
            }
            Asked::Coding { path, coding } => {
                let verdict = match verdict {
                    Ok(v) => v,
                    // A system the service holds no content for (absent, or
                    // a `content: not-present` stub such as HGNC).
                    Err(e) if e.kind() == TerminologyErrorKind::UnknownCodeSystem => TxVerdict {
                        valid: true,
                        wrong_display: None,
                        unknown_system: true,
                        ..TxVerdict::valid()
                    },
                    Err(e) => {
                        code_outages.push((path.clone(), e.message().to_string()));
                        continue;
                    }
                };
                // A Quantity's unit system nobody here defines is not worth a
                // note on every Quantity (UCUM without a terminology server).
                let quantity = ["value", "unit", "comparator"]
                    .iter()
                    .any(|k| coding.get(*k).is_some());
                if quantity && verdict.unknown_system && verdict.unknown_code.is_none() {
                    continue;
                }
                if let Some(message) = verdict.wrong_display {
                    errors.push(
                        ValidationError::new(
                            ErrorKind::DisplayMismatch,
                            format!("{path}.display"),
                            message,
                        )
                        .with_severity(handlers.display_issues),
                    );
                }
                if let Some(message) = &verdict.unknown_code
                    && !unknown_version.contains(&index)
                    && reportable_unknown_code(coding)
                {
                    errors.push(ValidationError::new(
                        ErrorKind::TerminologyBinding,
                        format!("{path}.code"),
                        message.clone(),
                    ));
                }
                if unknown_version.contains(&index)
                    && let Some(system) = coding.get("system").and_then(Value::as_str)
                {
                    let version = coding
                        .get("version")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    errors.push(
                        ValidationError::new(
                            ErrorKind::UnknownCodeSystem,
                            format!("{path}.version"),
                            messages::unknown_code_system_version(system, version),
                        )
                        .with_severity(Severity::Warning),
                    );
                } else if verdict.unknown_system
                    && let Some(system) = coding.get("system").and_then(Value::as_str)
                {
                    if crate::terminology::must_resolve(system) {
                        // The HL7 validator resolves every uri in the HL7
                        // namespaces and rejects one nobody defines
                        // (Type_Specific_Checks_DT_URL_Resolve).
                        errors.push(ValidationError::new(
                            ErrorKind::UnknownCodeSystem,
                            format!("{path}.system"),
                            messages::url_unresolved(system),
                        ));
                    } else {
                        // Elsewhere the code just cannot be checked
                        // (UNKNOWN_CODESYSTEM): a warning, whatever the
                        // binding strength — the HL7 validator warns the
                        // same on required, extensible, preferred, example
                        // and unbound Codings. On meta.tag / meta.security
                        // (local tag systems are normal there) it is
                        // information.
                        let on_meta_label =
                            path.contains(".meta.tag.") || path.contains(".meta.security.");
                        errors.push(
                            ValidationError::new(
                                ErrorKind::UnknownCodeSystem,
                                format!("{path}.system"),
                                messages::code_system_unknown(
                                    system,
                                    coding.get("version").and_then(Value::as_str),
                                ),
                            )
                            .with_severity(if on_meta_label {
                                Severity::Information
                            } else {
                                Severity::Warning
                            }),
                        );
                    }
                }
            }
        }
    }

    // `closed`: code-system checks the service could not answer are an
    // error too — otherwise an unknown LOINC code is stored whenever the
    // terminology server is down or refuses HFS (a `421` from its Host
    // allow-list). One issue per resource, at the first unchecked coding,
    // unless a required binding already reported the outage.
    if handlers.terminology_fail == TerminologyFailMode::Closed
        && !outage_reported
        && let Some((path, reason)) = code_outages.first()
    {
        errors.push(ValidationError::new(
            ErrorKind::TerminologyUnavailable,
            path.clone(),
            messages::terminology_codes_unavailable(code_outages.len(), reason),
        ));
    }

    // ConceptMap codes the code system defines (or one not judged): each
    // must be in the map's source / target value set too. Asked as a bare
    // code, as the HL7 validator checks it (whatever system the group
    // names).
    let in_scope: Vec<(usize, CodedValue)> = map_codes
        .iter()
        .enumerate()
        .filter(|(i, m)| !map_code_invalid[*i] && m.value_set.is_some())
        .map(|(i, m)| (i, CodedValue::Code(m.code.clone())))
        .collect();
    if in_scope.is_empty() {
        return;
    }
    let requests: Vec<TxCheck<'_>> = in_scope
        .iter()
        .map(|(i, coded)| {
            TxCheck::InValueSet(
                map_codes[*i].value_set.as_deref().unwrap_or_default(),
                coded,
            )
        })
        .collect();
    for ((i, _), verdict) in in_scope.iter().zip(provider.check(&requests).await) {
        if matches!(verdict, Ok(TxVerdict { valid: false, .. })) {
            let map_code = &map_codes[*i];
            errors.push(ValidationError::new(
                ErrorKind::TerminologyBinding,
                map_code.path.clone(),
                format!(
                    "The {} code '{}' is not valid in the value set {}",
                    map_code.side,
                    map_code.code,
                    map_code.value_set.as_deref().unwrap_or_default()
                ),
            ));
        }
    }
}

/// Issues of one [`Deferred::SliceMembership`] once the terminology service
/// answered: an item in none of the value sets breaks `rules: closed`, and
/// the slices' cardinality counts the items in each value set. When the
/// service could not judge some item, only what the answers prove is
/// reported (a maximum already exceeded); a missing item may be the one a
/// minimum needs, or one of the slices.
fn slice_membership_issues(
    deferred: &Deferred,
    membership: &[Vec<Option<bool>>],
    undecided: bool,
    errors: &mut Vec<ValidationError>,
) {
    let Deferred::SliceMembership {
        path,
        element,
        source,
        closed,
        items,
        slices,
    } = deferred
    else {
        return;
    };
    if *closed {
        for ((index, _), answers) in items.iter().zip(membership) {
            // Every slice answered, and none took the item.
            if answers.iter().all(|a| *a == Some(false)) {
                errors.push(
                    ValidationError::new(
                        ErrorKind::SliceUnmatched,
                        format!("{path}.{index}"),
                        crate::engine::messages::slice_closed_unmatched(),
                    )
                    .with_source(source.clone()),
                );
            }
        }
    }
    for (position, slice) in slices.iter().enumerate() {
        let found = membership
            .iter()
            .filter(|answers| answers[position] == Some(true))
            .count() as u64;
        if let Some(min) = slice.min
            && min > 0
            && found < min
            && !undecided
        {
            errors.push(
                ValidationError::new(
                    ErrorKind::SliceCardinality,
                    path.clone(),
                    crate::engine::messages::slice_min(min, found),
                )
                .with_source(source.clone())
                .with_hl7_message(Some(crate::engine::messages::hl7_slice_min(
                    element,
                    &slice.name,
                    min,
                    found,
                ))),
            );
        }
        if let Some(max) = slice.max
            && found > max
        {
            errors.push(
                ValidationError::new(
                    ErrorKind::SliceCardinality,
                    path.clone(),
                    crate::engine::messages::slice_max(max, found),
                )
                .with_source(source.clone())
                .with_hl7_message(Some(crate::engine::messages::hl7_slice_max(
                    element,
                    &slice.name,
                    max,
                    found,
                ))),
            );
        }
    }
}

/// Whether a more derived layer binds the same element to the same value set
/// with another strength: its binding is the one that applies. The base
/// `vitalsigns` profile binds `Observation.component.value[x]` to
/// `ucum-vitals-common` as required, US Core's snapshot restates it as
/// extensible (so `L/min` for an oxygen flow rate passes); the HL7 validator
/// judges only the snapshot of the profile in use. Layers come base first.
fn restated_later(binding: &Binding, bindings: &[(&str, Option<&str>)]) -> bool {
    let vs = binding.value_set.split('|').next().unwrap_or_default();
    let strength = binding.strength.as_deref();
    bindings
        .iter()
        .position(|(v, s)| *v == vs && *s == strength)
        .is_some_and(|pos| {
            bindings[pos + 1..]
                .iter()
                .any(|(v, s)| *v == vs && *s != strength)
        })
}

/// `CapabilityStatement.format` (and `patchFormat`'s base) values `xml`,
/// `json`, `ttl`, which the element definition allows besides mime types.
fn is_capability_format_shorthand(path: &str, value_set: &str, coded: &CodedValue) -> bool {
    let element = path.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    // Only the core `mimetypes` binding: a profile that binds `format` to a
    // narrower value set (application/fhir+json only) still rejects `xml`
    // (official test case `capstmt-format-profile`).
    let mimetypes = value_set.split('|').next() == Some("http://hl7.org/fhir/ValueSet/mimetypes");
    element.ends_with("CapabilityStatement.format")
        && mimetypes
        && matches!(coded, CodedValue::Code(c) if matches!(c.as_str(), "xml" | "json" | "ttl"))
}

/// dom-3 as the HL7 validator judges it: a contained resource is
/// referenced when `#id` appears anywhere in its container — in an element
/// (reference, canonical, uri) or in a narrative (`<img src="#id">`,
/// `<a href="#id">`), which the FHIRPath expression cannot see. Used to
/// overrule a FHIRPath dom-3 failure when every contained id is so
/// referenced.
fn contained_all_referenced(resource: &Value, path: &str) -> bool {
    let mut node = resource;
    for segment in path.split('.').skip(1) {
        node = match node {
            Value::Array(items) => match segment.parse::<usize>().ok().and_then(|i| items.get(i)) {
                Some(v) => v,
                None => return false,
            },
            Value::Object(map) => match map.get(segment) {
                Some(v) => v,
                None => return false,
            },
            _ => return false,
        };
    }
    let Some(contained) = node.get("contained").and_then(Value::as_array) else {
        return false;
    };
    // `#id` as a whole value, or as a narrative attribute value.
    fn mentions(value: &Value, target: &str) -> bool {
        match value {
            Value::String(s) => {
                s == target
                    || s.contains(&format!("=\"{target}\""))
                    || s.contains(&format!("='{target}'"))
            }
            Value::Array(items) => items.iter().any(|v| mentions(v, target)),
            Value::Object(map) => map.iter().any(|(_, v)| mentions(v, target)),
            _ => false,
        }
    }
    // FHIRPath's dom-3 looks through `%resource.descendants()`, so another
    // contained resource referring to it counts too (a contained Medication
    // naming its contained Substance).
    contained.iter().all(|c| {
        c.get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| {
                let target = format!("#{id}");
                node.as_object().is_some_and(|map| {
                    map.iter().any(|(k, v)| {
                        if k == "contained" {
                            v.as_array().is_some_and(|others| {
                                others
                                    .iter()
                                    .any(|o| !std::ptr::eq(o, c) && mentions(o, &target))
                            })
                        } else {
                            mentions(v, &target)
                        }
                    })
                })
            })
            // or the contained resource refers back to its container (`#`)
            || mentions(c, "#")
    })
}

/// Whether a code the terminology service does not find in its code system
/// is wrong for every reader. SNOMED CT is the exception: a service holds
/// one or a few editions (and may omit inactive concepts), so a well-formed
/// concept id it does not know may well exist in another edition or
/// release — only malformed ids (not digits, bad length, bad Verhoeff check
/// digit) are reported. Post-coordinated expressions are not judged.
fn reportable_unknown_code(coding: &Value) -> bool {
    if coding.get("system").and_then(Value::as_str) != Some("http://snomed.info/sct") {
        return true;
    }
    let Some(code) = coding.get("code").and_then(Value::as_str) else {
        return false;
    };
    if !code.chars().all(|c| c.is_ascii_digit()) {
        return !code.contains([':', '=', '+', '{', '|']);
    }
    !(6..=18).contains(&code.len()) || !verhoeff_valid(code)
}

/// The Verhoeff check SNOMED CT identifiers carry in their last digit.
fn verhoeff_valid(digits: &str) -> bool {
    const D: [[u8; 10]; 10] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
        [1, 2, 3, 4, 0, 6, 7, 8, 9, 5],
        [2, 3, 4, 0, 1, 7, 8, 9, 5, 6],
        [3, 4, 0, 1, 2, 8, 9, 5, 6, 7],
        [4, 0, 1, 2, 3, 9, 5, 6, 7, 8],
        [5, 9, 8, 7, 6, 0, 4, 3, 2, 1],
        [6, 5, 9, 8, 7, 1, 0, 4, 3, 2],
        [7, 6, 5, 9, 8, 2, 1, 0, 4, 3],
        [8, 7, 6, 5, 9, 3, 2, 1, 0, 4],
        [9, 8, 7, 6, 5, 4, 3, 2, 1, 0],
    ];
    const P: [[u8; 10]; 8] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
        [1, 5, 7, 6, 2, 8, 3, 0, 9, 4],
        [5, 8, 0, 3, 7, 9, 6, 1, 4, 2],
        [8, 9, 1, 6, 0, 4, 3, 5, 2, 7],
        [9, 4, 5, 3, 1, 2, 6, 8, 7, 0],
        [4, 2, 8, 6, 5, 7, 3, 9, 0, 1],
        [2, 7, 9, 3, 8, 0, 6, 4, 1, 5],
        [7, 0, 4, 6, 9, 1, 3, 2, 5, 8],
    ];
    let mut c = 0u8;
    for (i, ch) in digits.bytes().rev().enumerate() {
        c = D[c as usize][P[i % 8][(ch - b'0') as usize] as usize];
    }
    c == 0
}

/// Whether an `extensible` binding to `vs` is superseded by another
/// binding on the same element: a profile that rebinds an element (TW Core
/// `identifier.type` to its own value set) replaces the base binding, as
/// the HL7 validator judges only the most specific one. A required binding
/// elsewhere on the element, or a non-core (IG) value set next to a core
/// one, wins; among several IG value sets the last layer's is checked.
fn overridden(vs: &str, bindings: &[(&str, Option<&str>)]) -> bool {
    let core = |v: &str| {
        v.starts_with("http://hl7.org/fhir/ValueSet/")
            || v.starts_with("http://terminology.hl7.org/ValueSet/")
    };
    let others: Vec<&(&str, Option<&str>)> = bindings.iter().filter(|(v, _)| *v != vs).collect();
    if others.iter().any(|(_, s)| *s == Some("required")) {
        return true;
    }
    if core(vs) {
        return others.iter().any(|(v, _)| !core(v));
    }
    // vs is an IG set: superseded only by a later IG set.
    let pos = bindings.iter().position(|(v, _)| *v == vs).unwrap_or(0);
    bindings[pos + 1..]
        .iter()
        .any(|(v, _)| *v != vs && !core(v))
}

/// Whether the coded value carries any code at all.
fn has_code(coded: &CodedValue) -> bool {
    match coded {
        CodedValue::Code(c) => !c.is_empty(),
        CodedValue::Coding(c) => c.get("code").and_then(Value::as_str).is_some(),
        CodedValue::CodeableConcept(cc) => {
            cc.get("coding")
                .and_then(Value::as_array)
                .is_some_and(|cs| {
                    cs.iter()
                        .any(|c| c.get("code").and_then(Value::as_str).is_some())
                })
        }
    }
}

/// Determine the coded shape: the element's declared type wins, inference
/// from the value is the fallback (mirroring the reference validator).
pub(crate) fn coded_value(value: &Value, type_hint: Option<&str>) -> Option<CodedValue> {
    match type_hint {
        Some("code") | Some("string") | Some("uri") | Some("canonical") => {
            value.as_str().map(|s| CodedValue::Code(s.to_string()))
        }
        Some("Coding") => value.is_object().then(|| CodedValue::Coding(value.clone())),
        Some("CodeableConcept") => value
            .is_object()
            .then(|| CodedValue::CodeableConcept(value.clone())),
        Some("Quantity") => {
            // Quantity binds via its system+code pair — treated as a Coding.
            value.is_object().then(|| CodedValue::Coding(value.clone()))
        }
        // Another declared type (Expression, Reference, …) is no coded value:
        // a binding on a choice (`value[x]` of SDC 3.0.0's
        // itemExtractionContext: code | Expression, bound to resource-types)
        // applies to its coded branch only.
        Some(other) if other.starts_with(|c: char| c.is_ascii_uppercase()) => None,
        _ => match value {
            Value::String(s) => Some(CodedValue::Code(s.clone())),
            Value::Object(o) if o.contains_key("coding") || o.contains_key("text") => {
                Some(CodedValue::CodeableConcept(value.clone()))
            }
            Value::Object(o) if o.contains_key("code") || o.contains_key("system") => {
                Some(CodedValue::Coding(value.clone()))
            }
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn snomed_unknown_codes_worth_reporting() {
        for valid in [
            "276885007",
            "38266002",
            "22298006",
            "731000124108",
            "56248011000036107",
        ] {
            assert!(super::verhoeff_valid(valid), "{valid}");
        }
        assert!(!super::verhoeff_valid("276885008"));
        let sct =
            |code: &str| serde_json::json!({"system": "http://snomed.info/sct", "code": code});
        // bad check digit, junk: reported
        assert!(super::reportable_unknown_code(&sct("276885008")));
        assert!(super::reportable_unknown_code(&sct("276885007x")));
        // well-formed ids (any namespace) and expressions: an edition or
        // release question
        assert!(!super::reportable_unknown_code(&sct("276885007")));
        assert!(!super::reportable_unknown_code(&sct("56248011000036107")));
        assert!(!super::reportable_unknown_code(&sct("731000124108")));
        assert!(!super::reportable_unknown_code(&sct(
            "249943000:363698007=72098002"
        )));
        // other systems: always
        assert!(super::reportable_unknown_code(
            &serde_json::json!({"system": "http://loinc.org", "code": "99999-9"})
        ));
    }

    use super::*;

    /// A binding on a choice applies to its coded branches only: SDC 3.0.0's
    /// itemExtractionContext (`value[x]`: code | Expression, bound to
    /// resource-types) judged the Expression as a Coding.
    #[test]
    fn only_coded_shapes_are_coded_values() {
        let expression = serde_json::json!({"language": "application/x-fhir-query", "expression": "Patient?_id=1"});
        assert!(coded_value(&expression, Some("Expression")).is_none());
        assert!(coded_value(&expression, None).is_none());
        let coding = serde_json::json!({"system": "http://x", "code": "a"});
        assert!(matches!(
            coded_value(&coding, None),
            Some(CodedValue::Coding(_))
        ));
        assert!(matches!(
            coded_value(&serde_json::json!("Patient"), Some("code")),
            Some(CodedValue::Code(_))
        ));
        assert!(matches!(
            coded_value(&serde_json::json!({"text": "t"}), None),
            Some(CodedValue::CodeableConcept(_))
        ));
    }

    #[test]
    fn an_ig_rebinding_supersedes_the_core_extensible_binding() {
        let core = "http://hl7.org/fhir/ValueSet/identifier-type";
        let tw = "https://twcore.mohw.gov.tw/ig/twcore/ValueSet/identifier-type-tw";
        let ext = Some("extensible");
        // TW Core rebinds Identifier.type: the core set is not checked, TW's is.
        let both = [(core, ext), (tw, ext)];
        assert!(overridden(core, &both));
        assert!(!overridden(tw, &both));
        // Alone, the core binding is checked.
        assert!(!overridden(core, &[(core, ext)]));
        // A required binding on the element supersedes an extensible one.
        let req = [(tw, Some("required")), (core, ext)];
        assert!(overridden(core, &req));
        // Profile on profile: the later IG set wins.
        let ig2 = "https://example.org/ValueSet/narrower";
        let chain = [(core, ext), (tw, ext), (ig2, ext)];
        assert!(overridden(tw, &chain));
        assert!(!overridden(ig2, &chain));
    }

    #[test]
    fn a_derived_layer_restating_a_binding_decides_its_strength() {
        let ucum = "http://hl7.org/fhir/ValueSet/ucum-vitals-common";
        let b = |strength: &str| Binding {
            value_set: format!("{ucum}|4.0.1"),
            strength: Some(strength.to_string()),
        };
        // vitalsigns (required) then US Core (extensible): extensible applies.
        let layers = [(ucum, Some("required")), (ucum, Some("extensible"))];
        assert!(restated_later(&b("required"), &layers));
        assert!(!restated_later(&b("extensible"), &layers));
        // The other way round, required applies.
        let layers = [(ucum, Some("extensible")), (ucum, Some("required"))];
        assert!(restated_later(&b("extensible"), &layers));
        assert!(!restated_later(&b("required"), &layers));
        // Alone, or next to another value set, a binding stands.
        assert!(!restated_later(&b("required"), &[(ucum, Some("required"))]));
        let other = [
            (ucum, Some("required")),
            ("http://x/vs", Some("extensible")),
        ];
        assert!(!restated_later(&b("required"), &other));
    }

    #[test]
    fn unknown_code_system_blocks_only_when_fully_closed() {
        let kind = TerminologyError::unknown_code_system("no content").kind();
        assert_eq!(kind, TerminologyErrorKind::UnknownCodeSystem);
        assert_eq!(TerminologyFailMode::Open.severity(kind), Severity::Warning);
        assert_eq!(
            TerminologyFailMode::ClosedRequired.severity(kind),
            Severity::Warning
        );
        assert_eq!(TerminologyFailMode::Closed.severity(kind), Severity::Error);
        assert_eq!(
            TerminologyFailMode::ClosedRequired.severity(TerminologyErrorKind::UnknownValueSet),
            Severity::Error
        );
    }
}
