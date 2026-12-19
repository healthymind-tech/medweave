//! FHIRPath-backed [`ConstraintEvaluator`] (feature `fhirpath`).
//!
//! Per resource: the raw JSON is parsed **once** into the typed
//! `helios_fhir` model (the `crates/sof` pattern) — helios-fhirpath
//! evaluates against typed resources, not raw JSON. Each constraint is then
//! evaluated as one combined expression: for a constraint attached below
//! the root, the validator path is rendered as a relative FHIRPath, and the
//! invariant runs per node inside `.all(...)`, coerced with `allTrue()`:
//!
//! ```text
//! path Patient.contact.0, expr "name.exists() or telecom.exists()"
//!   → contact[0].all((name.exists() or telecom.exists()).allTrue())
//! ```
//!
//! `all()` gives the per-node focus and passes an absent node. `allTrue()`
//! turns a node's empty result into a pass, as FHIR invariant semantics
//! require for every node, not only the root: `all()` alone wants each
//! criterion to be `true`, so ref-1 on a logical, identifier-only reference
//! (`{} or {}`) was reported as a violation. (`select(...).allTrue()` has the
//! same semantics but measured twice as slow in helios-fhirpath.)
//! Root-attached constraints evaluate as-is.
//!
//! Result coercion (FHIRPath 5.1.1 / FHIR invariant semantics): empty →
//! pass; a single boolean → itself; anything else → not evaluable
//! (surfaced as a warning issue by the effects layer). Note the JS
//! reference validator fails on empty — a known bug there, upstream
//! fixtures don't pin it.
//!
//! Parsed expression ASTs are memoized per evaluator instance — core
//! invariants repeat across every resource of a type.
//!
//! Environment variables (FHIR invariant semantics): `%context` is the node
//! the invariant is evaluated on; `%resource` the resource that node belongs
//! to — the node itself for a resource definition's own invariants on a
//! contained or entry resource, else the innermost resource containing it;
//! `%rootResource` the container of `%resource` when that is a contained
//! resource, else `%resource`. helios-fhirpath resolves all three to the root
//! resource unless bound, so they are bound whenever they differ from it.
//!
//! An evaluator may carry a time budget for one resource's constraints
//! ([`FhirPathConstraintEvaluator::with_time_budget`]); constraints it does
//! not reach are reported as not evaluated, never as passed. A resource that
//! does not load into the typed model is [`ConstraintOutcome::ResourceNotLoaded`]
//! (one error for the resource, upstream #3221): invariants that never ran
//! must not pass.

use crate::effects::{
    CodedValue, ConstraintEvaluator, ConstraintOutcome, ConstraintSession, DeferredConstraint,
    MemberOfAnswers,
};
use helios_fhir::{FhirResource, FhirVersion};
use helios_fhirpath::parser::{Expression, Invocation, Term};
use helios_fhirpath::{EvaluationContext, EvaluationError, EvaluationResult};
use serde::Deserialize;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Evaluates invariants with helios-fhirpath. Cheap to construct; hold one
/// per service for the lifetime of the process to benefit from the AST
/// cache.
#[derive(Default)]
pub struct FhirPathConstraintEvaluator {
    /// Parse cache, keyed by the invariant's own (effective) expression —
    /// never by the node path, so `ele-1` on the 600th element of a
    /// snapshot reuses the AST parsed for the first one. Least recently used
    /// and bounded by count and key bytes (upstream #3336).
    asts: Mutex<AstCache>,
    /// Treat an empty result as a failed invariant, as the HL7 Java
    /// validator's `evaluateToBoolean` does (default: empty passes, the
    /// FHIRPath boolean coercion).
    empty_fails: bool,
    /// Typed parses done so far (see [`Self::typed_parses`]).
    parses: AtomicUsize,
    /// See [`FhirPathConstraintEvaluator::with_time_budget`].
    time_budget: Option<Duration>,
}

type Ast = Arc<Expression>;

/// The most invariant ASTs the cache keeps. Past it the least recently used
/// entry makes room for a new one, so stored tenant profiles with ever more
/// distinct invariants can neither grow the cache without bound nor keep the
/// core invariants out of it.
const MAX_CACHED_ASTS: usize = 4096;

/// The longest expression, in bytes, whose AST is cached. A longer one is
/// parsed for each evaluation. The longest invariant in the core packs is
/// about 1 KiB.
const MAX_CACHED_EXPRESSION_BYTES: usize = 8 * 1024;

/// The most expression text, in bytes, the cache keeps across all entries.
/// The core packs of all four FHIR versions together carry under 64 KiB.
const MAX_CACHED_TOTAL_BYTES: usize = 1024 * 1024;

/// Least-recently-used cache of parsed invariants, bounded by entry count
/// ([`MAX_CACHED_ASTS`]) and by the summed length of its keys
/// ([`MAX_CACHED_TOTAL_BYTES`]).
struct AstCache {
    entries: lru::LruCache<String, Ast>,
    /// Summed byte length of the keys in `entries`.
    bytes: usize,
}

impl Default for AstCache {
    fn default() -> Self {
        Self {
            entries: lru::LruCache::new(
                NonZeroUsize::new(MAX_CACHED_ASTS).expect("MAX_CACHED_ASTS is not zero"),
            ),
            bytes: 0,
        }
    }
}

impl AstCache {
    /// The cached AST for `expression`, marking it most recently used.
    fn get(&mut self, expression: &str) -> Option<Ast> {
        self.entries.get(expression).cloned()
    }

    /// Keep `ast` for `expression`, evicting least recently used entries
    /// until both bounds hold. An expression longer than
    /// [`MAX_CACHED_EXPRESSION_BYTES`] is not kept.
    fn insert(&mut self, expression: &str, ast: Ast) {
        if expression.len() > MAX_CACHED_EXPRESSION_BYTES {
            return;
        }
        self.bytes += expression.len();
        if let Some((displaced, _)) = self.entries.push(expression.to_string(), ast) {
            self.bytes -= displaced.len();
        }
        while self.bytes > MAX_CACHED_TOTAL_BYTES {
            match self.entries.pop_lru() {
                Some((evicted, _)) => self.bytes -= evicted.len(),
                None => break,
            }
        }
    }
}

impl FhirPathConstraintEvaluator {
    pub fn new() -> Self {
        Self::default()
    }

    /// See [`Self::empty_fails`](FhirPathConstraintEvaluator).
    pub fn with_empty_fails(mut self, empty_fails: bool) -> Self {
        self.empty_fails = empty_fails;
        self
    }

    /// Bound the time one resource's constraints may take (`None`, the
    /// default, is no bound). The clock starts when an evaluation pass is
    /// handed the resource and is read before each constraint: once it is
    /// past `budget` the remaining constraints are not evaluated and come
    /// back as [`ConstraintOutcome::BudgetExhausted`]. A constraint that has
    /// started runs to its end, so the bound is on how many are evaluated
    /// and not on a single expensive expression.
    pub fn with_time_budget(mut self, budget: Option<Duration>) -> Self {
        self.time_budget = budget;
        self
    }

    /// Number of distinct expressions parsed so far (cache size).
    pub fn cached_expressions(&self) -> usize {
        self.cache().entries.len()
    }

    /// Number of resources parsed into the typed model so far: one per
    /// resource whose invariants reached the FHIRPath engine, none for a
    /// resource without such invariants.
    pub fn typed_parses(&self) -> usize {
        self.parses.load(Ordering::Relaxed)
    }

    /// The parsed AST for `expression`, parsed at most once per process.
    fn ast(&self, expression: &str) -> Result<Ast, String> {
        if let Some(ast) = self.cache().get(expression) {
            return Ok(ast);
        }
        // Parsed without the lock, so misses on different threads parse
        // concurrently.
        let ast = Arc::new(helios_fhirpath::parse_expression(expression)?);
        self.cache().insert(expression, Arc::clone(&ast));
        Ok(ast)
    }

    /// The AST cache. A poisoned lock is recovered: the cache is only ever
    /// touched through [`AstCache`]'s methods, which do not leave it half
    /// updated.
    fn cache(&self) -> MutexGuard<'_, AstCache> {
        self.asts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ConstraintEvaluator for FhirPathConstraintEvaluator {
    fn evaluate_all(
        &self,
        resource: &Value,
        version: FhirVersion,
        constraints: &[DeferredConstraint<'_>],
    ) -> Vec<ConstraintOutcome> {
        self.evaluate(resource, version, constraints, None)
    }

    fn evaluate_all_with_members(
        &self,
        resource: &Value,
        version: FhirVersion,
        constraints: &[DeferredConstraint<'_>],
        members: &Arc<MemberOfAnswers>,
    ) -> Vec<ConstraintOutcome> {
        self.evaluate(resource, version, constraints, Some(members))
    }

    fn session<'a>(
        &'a self,
        resource: &'a Value,
        version: FhirVersion,
    ) -> Box<dyn ConstraintSession + 'a> {
        Box::new(TypedSession::new(self, resource, version))
    }

    fn expressions<'a>(
        &'a self,
        response: &'a Value,
        questionnaire: &'a Value,
        version: FhirVersion,
    ) -> Option<Box<dyn crate::questionnaire::Expressions + 'a>> {
        Some(Box::new(ResponseExpressions {
            evaluator: self,
            response,
            questionnaire,
            version,
            contexts: OnceLock::new(),
        }))
    }
}

/// The expressions of one Questionnaire over one response to it. Both are
/// parsed into the typed model on first use only.
struct ResponseExpressions<'a> {
    evaluator: &'a FhirPathConstraintEvaluator,
    response: &'a Value,
    questionnaire: &'a Value,
    version: FhirVersion,
    /// The contexts of the response and the Questionnaire.
    contexts: OnceLock<Result<(EvaluationContext, EvaluationContext), String>>,
}

/// Variables every evaluation has.
const SYSTEM_VARIABLES: [&str; 7] = [
    "sct",
    "loinc",
    "ucum",
    "resource",
    "rootResource",
    "context",
    "us-zip",
];

/// The `%name`s `expression` uses outside its string literals, without the
/// quoted ones (`%\`vs-...\``) and those it defines itself.
fn external_names(expression: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = expression.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' | '`' | '"' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == c {
                        break;
                    }
                }
            }
            '%' => {
                let mut name = String::new();
                while let Some(n) = chars.next_if(|n| n.is_alphanumeric() || *n == '_' || *n == '-')
                {
                    name.push(n);
                }
                // `-` only belongs to `%us-zip`.
                if name != "us-zip"
                    && let Some((before, _)) = name.split_once('-')
                {
                    name = before.to_string();
                }
                if !name.is_empty() && !names.contains(&name) {
                    names.push(name);
                }
            }
            _ => {}
        }
    }
    names.retain(|n| !expression.contains(&format!("defineVariable('{n}'")));
    names
}

impl ResponseExpressions<'_> {
    fn node(&self, path: &str, context: &EvaluationContext) -> Result<EvaluationResult, String> {
        match path.split_once('.') {
            Some((_, relative)) => NodeCache::default()
                .focus(relative, context)
                .cloned()
                .map_err(|e| e.to_string()),
            None => Ok(context
                .this
                .as_deref()
                .cloned()
                .unwrap_or(EvaluationResult::Empty)),
        }
    }
}

impl crate::questionnaire::Expressions for ResponseExpressions<'_> {
    fn evaluate(
        &self,
        focus: &str,
        item: Option<&str>,
        variables: &[(String, String)],
        expression: &str,
    ) -> Result<bool, String> {
        let contexts = self.contexts.get_or_init(|| {
            let context = |resource| {
                parse_typed(resource, self.version).map(|typed| EvaluationContext::new(vec![typed]))
            };
            Ok((context(self.response)?, context(self.questionnaire)?))
        });
        let (response, questionnaire) = contexts.as_ref().map_err(Clone::clone)?;
        let mut context = response.clone();
        let mut known: Vec<&str> = SYSTEM_VARIABLES.to_vec();
        context.set_variable_result("%questionnaire", self.node("Questionnaire", questionnaire)?);
        known.push("questionnaire");
        if let Some(item) = item {
            context.set_variable_result("%qitem", self.node(item, questionnaire)?);
            known.push("qitem");
        }
        let missing = |expression: &str, known: &[&str]| {
            let names: Vec<String> = external_names(expression)
                .into_iter()
                .filter(|n| !known.contains(&n.as_str()))
                .map(|n| format!("%{n}"))
                .collect();
            (!names.is_empty()).then(|| {
                format!(
                    "it refers to {}, which {} not available when validating a QuestionnaireResponse on its own",
                    names.join(", "),
                    if names.len() == 1 { "is" } else { "are" },
                )
            })
        };
        // In order: a variable may use the ones before it. One that cannot be
        // evaluated is not available to what uses it.
        for (name, code) in variables {
            let value = match missing(code, &known) {
                Some(_) => None,
                None => self.evaluator.ast(code).ok().and_then(|ast| {
                    helios_fhirpath::evaluator::evaluate(&ast, &context, None).ok()
                }),
            };
            match value {
                Some(value) => {
                    // The evaluator keeps external constants under `%name`.
                    context.set_variable_result(&format!("%{name}"), value);
                    known.push(name);
                }
                None => known.retain(|k| k != name),
            }
        }
        if let Some(why) = missing(expression, &known) {
            return Err(why);
        }
        // The response itself is the context's own root, as for a
        // resource's invariants (`evaluate_at`).
        let focus = match focus.contains('.') {
            true => Some(self.node(focus, response)?),
            false => None,
        };
        let ast = self.evaluator.ast(expression)?;
        let result = helios_fhirpath::evaluator::evaluate(&ast, &context, focus.as_ref())
            .map_err(|e| e.to_string())?;
        // As the HL7 validator's `evaluateToBoolean`: nothing is false, one
        // value that is no boolean is true.
        Ok(match result {
            EvaluationResult::Empty => false,
            EvaluationResult::Boolean(b, ..) => b,
            EvaluationResult::Collection { items, .. } => match items.as_slice() {
                [] => false,
                [EvaluationResult::Boolean(b, ..)] => *b,
                _ => true,
            },
            _ => true,
        })
    }
}

/// One resource's evaluations: the typed parse (and its conversion into the
/// evaluator's value model) is done once, on the first evaluation that has
/// constraints, and shared by the later ones. Before, the walk's
/// slice-candidate checks and each pass over the deferred constraints
/// deserialized the resource again.
struct TypedSession<'a> {
    evaluator: &'a FhirPathConstraintEvaluator,
    resource: &'a Value,
    version: FhirVersion,
    /// The context every evaluation starts from (no memo, no `memberOf()`
    /// answers), or why the resource does not parse.
    base: OnceLock<Result<EvaluationContext, String>>,
    /// The resource's JSON as the `conformsTo()` resolver holds it.
    raw: OnceLock<Arc<Value>>,
}

impl<'a> TypedSession<'a> {
    fn new(
        evaluator: &'a FhirPathConstraintEvaluator,
        resource: &'a Value,
        version: FhirVersion,
    ) -> Self {
        Self {
            evaluator,
            resource,
            version,
            base: OnceLock::new(),
            raw: OnceLock::new(),
        }
    }
}

impl ConstraintSession for TypedSession<'_> {
    fn evaluate(
        &self,
        constraints: &[DeferredConstraint<'_>],
        members: Option<&Arc<MemberOfAnswers>>,
    ) -> Vec<ConstraintOutcome> {
        if constraints.is_empty() {
            return Vec::new();
        }
        let base = self.base.get_or_init(|| {
            self.evaluator.parses.fetch_add(1, Ordering::Relaxed);
            parse_typed(self.resource, self.version)
                .map(|typed| EvaluationContext::new(vec![typed]))
        });
        let base = match base {
            Ok(base) => base,
            Err(e) => {
                // No constraint can run. The structural walk usually has an
                // error for whatever the typed model refused, but that is not
                // relied on: the effects layer reports this as an error of
                // its own (fail closed, upstream #3221).
                let detail = format!("resource does not parse into the typed model: {e}");
                return constraints
                    .iter()
                    .map(|_| ConstraintOutcome::ResourceNotLoaded(detail.clone()))
                    .collect();
            }
        };
        // A clone shares the parsed resource and its converted root (`Arc`s);
        // the terminology cache and call budget stay per evaluation.
        let mut context = base.clone();
        context.set_terminology_session(Arc::default());
        if let Some(m) = members {
            let raw = self.raw.get_or_init(|| Arc::new(self.resource.clone()));
            context.member_of = Some(Arc::new(Members(Arc::clone(m), Arc::clone(raw))));
        }
        self.evaluator
            .evaluate_in(self.resource, context, constraints)
    }
}

/// `memberOf()` and `conformsTo()` answered from [`MemberOfAnswers`]; the
/// resource's JSON locates a `conformsTo()` focus.
struct Members(Arc<MemberOfAnswers>, Arc<Value>);

impl helios_fhirpath::MemberOfResolver for Members {
    fn member_of(&self, coded: &EvaluationResult, value_set: &str) -> Option<bool> {
        self.0.lookup(value_set, coded_value(coded)?)
    }

    fn conforms_to(&self, focus: &EvaluationResult, profile: &str) -> Option<bool> {
        let json = resource_json(&self.1, focus)?;
        self.0.conforms(json, profile)
    }
}

/// The JSON of a resource focus: the resource with that type and id in
/// `raw` (the root itself when it matches and has no id).
fn resource_json<'v>(raw: &'v Value, focus: &EvaluationResult) -> Option<&'v Value> {
    let EvaluationResult::Object { map, type_info } = focus else {
        return None;
    };
    let text = |e: &EvaluationResult| match e {
        EvaluationResult::String(s, _, _) => Some(s.clone()),
        _ => None,
    };
    let rt = map
        .get("resourceType")
        .and_then(text)
        .or_else(|| type_info.as_ref().map(|t| t.name.clone()))?;
    let id = map.get("id").and_then(text);
    fn find<'v>(v: &'v Value, rt: &str, id: Option<&str>) -> Option<&'v Value> {
        match v {
            Value::Object(o) => {
                if o.get("resourceType").and_then(Value::as_str) == Some(rt)
                    && o.get("id").and_then(Value::as_str) == id
                {
                    return Some(v);
                }
                o.values().find_map(|c| find(c, rt, id))
            }
            Value::Array(a) => a.iter().find_map(|c| find(c, rt, id)),
            _ => None,
        }
    }
    find(raw, &rt, id.as_deref())
}

/// A FHIRPath code, Coding or CodeableConcept as a [`CodedValue`].
fn coded_value(item: &EvaluationResult) -> Option<CodedValue> {
    fn text(e: &EvaluationResult) -> Option<String> {
        match e {
            EvaluationResult::String(s, _, _) => Some(s.clone()),
            EvaluationResult::Collection { items, .. } if items.len() == 1 => text(&items[0]),
            _ => None,
        }
    }
    fn coding(map: &HashMap<String, EvaluationResult>) -> Value {
        let mut out = serde_json::Map::new();
        for key in ["system", "version", "code", "display"] {
            if let Some(t) = map.get(key).and_then(text) {
                out.insert(key.to_string(), Value::String(t));
            }
        }
        Value::Object(out)
    }
    match item {
        EvaluationResult::Collection { items, .. } if items.len() == 1 => coded_value(&items[0]),
        EvaluationResult::String(s, _, _) => Some(CodedValue::Code(s.clone())),
        EvaluationResult::Object { map, .. } => {
            if let Some(codings) = map.get("coding") {
                let list: Vec<Value> = match codings {
                    EvaluationResult::Collection { items, .. } => items
                        .iter()
                        .filter_map(|i| match i {
                            EvaluationResult::Object { map, .. } => Some(coding(map)),
                            _ => None,
                        })
                        .collect(),
                    EvaluationResult::Object { map, .. } => vec![coding(map)],
                    _ => Vec::new(),
                };
                let mut cc = serde_json::Map::new();
                cc.insert("coding".into(), Value::Array(list));
                if let Some(t) = map.get("text").and_then(text) {
                    cc.insert("text".into(), Value::String(t));
                }
                Some(CodedValue::CodeableConcept(Value::Object(cc)))
            } else if map.contains_key("code") {
                Some(CodedValue::Coding(coding(map)))
            } else if map.contains_key("text") {
                Some(CodedValue::CodeableConcept(
                    serde_json::json!({"text": map.get("text").and_then(text)}),
                ))
            } else {
                None
            }
        }
        _ => None,
    }
}

impl FhirPathConstraintEvaluator {
    fn evaluate(
        &self,
        resource: &Value,
        version: FhirVersion,
        constraints: &[DeferredConstraint<'_>],
        members: Option<&Arc<MemberOfAnswers>>,
    ) -> Vec<ConstraintOutcome> {
        TypedSession::new(self, resource, version).evaluate(constraints, members)
    }

    /// Evaluate `constraints` against `context` (one resource's, see
    /// [`TypedSession`]); the root memo lives for this call only.
    fn evaluate_in(
        &self,
        resource: &Value,
        mut context: EvaluationContext,
        constraints: &[DeferredConstraint<'_>],
    ) -> Vec<ConstraintOutcome> {
        // The root memo is keyed by AST address, so every AST evaluated in
        // this context is held in `held` until the context is dropped: the
        // cache may evict (and free) an entry meanwhile.
        context.enable_root_memo();
        let mut held: Vec<Ast> = Vec::with_capacity(constraints.len());
        let mut nodes = NodeCache::default();
        let started = Instant::now();

        let mut outcomes = Vec::with_capacity(constraints.len());
        for (done, c) in constraints.iter().enumerate() {
            if let Some(budget) = self.time_budget
                && started.elapsed() >= budget
            {
                let detail = format!(
                    "the time budget for one resource's constraints ({} ms) ran out",
                    budget.as_millis()
                );
                outcomes.extend(
                    constraints[done..]
                        .iter()
                        .map(|_| ConstraintOutcome::BudgetExhausted(detail.clone())),
                );
                break;
            }
            let expression = effective_expression(c.id, c.expression);
            outcomes.push(match self.ast(&expression) {
                Ok(ast) => {
                    let outcome = evaluate_at(
                        &ast,
                        &Scope {
                            path: c.path,
                            own_resource: c.own_resource,
                            expression: &expression,
                            raw: resource,
                            empty_fails: self.empty_fails,
                        },
                        &context,
                        &mut nodes,
                    );
                    held.push(ast);
                    match outcome {
                        // The error comes from the published expression, not
                        // from the resource's data (#3329).
                        ConstraintOutcome::EvaluationFailed(detail)
                            if DEFECTIVE_AS_PUBLISHED.contains(&c.expression) =>
                        {
                            ConstraintOutcome::NotEvaluable(format!(
                                "{detail} (the expression is defective as published)"
                            ))
                        }
                        outcome => outcome,
                    }
                }
                Err(e) => ConstraintOutcome::NotEvaluable(format!("parse error: {e}")),
            });
        }
        outcomes
    }
}

/// The focus collections of the constraint paths seen so far in one
/// resource, keyed by the relative path (`contact.0`). Every node is
/// navigated to once, from its already-navigated parent — before, every
/// constraint re-navigated from the root, and indexing into an array
/// (`element[523]`) copied the whole array first, so a 600-element
/// StructureDefinition paid ~600 array copies per element invariant.
#[derive(Default)]
struct NodeCache {
    nodes: HashMap<String, EvaluationResult>,
}

impl NodeCache {
    /// The focus for a relative dotted path (segments after the resource
    /// type), navigated with the evaluator's own member access and the
    /// indexer's semantics, i.e. exactly what `contact[0]` evaluates to.
    fn focus(
        &mut self,
        relative: &str,
        context: &EvaluationContext,
    ) -> Result<&EvaluationResult, EvaluationError> {
        if !self.nodes.contains_key(relative) {
            let value = match relative.rsplit_once('.') {
                Some((parent, last)) => {
                    self.focus(parent, context)?;
                    step(&self.nodes[parent], last, context)?
                }
                None => match &context.this {
                    Some(root) => step(root, relative, context)?,
                    None => EvaluationResult::Empty,
                },
            };
            self.nodes.insert(relative.to_string(), value);
        }
        Ok(&self.nodes[relative])
    }
}

/// One navigation step: a numeric segment indexes (FHIRPath indexer: an
/// item of a collection, nothing on a single non-string value), anything
/// else is a member access evaluated by helios-fhirpath on `base`.
fn step(
    base: &EvaluationResult,
    segment: &str,
    context: &EvaluationContext,
) -> Result<EvaluationResult, EvaluationError> {
    if !segment.is_empty() && segment.chars().all(|c| c.is_ascii_digit()) {
        let index: usize = segment.parse().unwrap_or(usize::MAX);
        return Ok(match base {
            EvaluationResult::Collection { items, .. } => {
                items.get(index).cloned().unwrap_or(EvaluationResult::Empty)
            }
            EvaluationResult::String(s, _, _) => match s.chars().nth(index) {
                Some(c) => EvaluationResult::string(c.to_string()),
                None => EvaluationResult::Empty,
            },
            _ => EvaluationResult::Empty,
        });
    }
    if matches!(base, EvaluationResult::Empty) {
        return Ok(EvaluationResult::Empty);
    }
    // A primitive's `_name` sidecar (its id and extensions) is the primitive
    // itself in FHIRPath: `_display.extension` is `display.extension`.
    // Navigating `_display` as a member found nothing, so every invariant
    // below a sidecar (rendering-xhtml's xhtml-ext-1, ext-1 on a primitive
    // extension) silently passed.
    let segment = segment.strip_prefix('_').unwrap_or(segment);
    let member = Expression::Term(Term::Invocation(Invocation::Member(segment.to_string())));
    helios_fhirpath::evaluator::evaluate(&member, context, Some(base))
}

/// Evaluate one invariant AST with the node at the dotted validator `path`
/// as focus — the same semantics as the combined expression
/// `<relative path>.all((<expr>).allTrue())` (see the module docs), without
/// parsing a path-specific expression or re-navigating from the root.
/// Where one invariant runs: its node, and what decides the environment
/// variables there (see the module docs).
struct Scope<'a> {
    path: &'a str,
    own_resource: bool,
    expression: &'a str,
    raw: &'a Value,
    empty_fails: bool,
}

/// `context` with `%resource` / `%rootResource` bound for a node below the
/// root, or `None` when both are the root resource (the evaluator's default).
fn scoped_context(
    scope: &Scope<'_>,
    relative: &str,
    context: &EvaluationContext,
    nodes: &mut NodeCache,
) -> Result<Option<EvaluationContext>, EvaluationError> {
    let segments: Vec<&str> = relative.split('.').collect();
    // Resources along the path: (number of leading segments, contained?).
    let mut resources: Vec<(usize, bool)> = vec![(0, false)];
    let mut current = scope.raw;
    let mut last_key = "";
    for (i, segment) in segments.iter().enumerate() {
        let next = match current {
            Value::Object(map) => map.get(*segment),
            Value::Array(items) => segment.parse::<usize>().ok().and_then(|n| items.get(n)),
            _ => None,
        };
        let Some(next) = next else { break };
        current = next;
        if !segment.chars().all(|c| c.is_ascii_digit()) {
            last_key = segment;
        }
        if current
            .get("resourceType")
            .and_then(Value::as_str)
            .is_some()
        {
            resources.push((i + 1, last_key == "contained"));
        }
    }
    let focus_is_resource = resources
        .last()
        .is_some_and(|(len, _)| *len == segments.len());
    let resource_at = if focus_is_resource && !scope.own_resource {
        resources.len() - 2
    } else {
        resources.len() - 1
    };
    let root_at = if resources[resource_at].1 && resource_at > 0 {
        resource_at - 1
    } else {
        resource_at
    };
    if resource_at == 0 {
        return Ok(None);
    }
    let mut node = |len: usize| -> Result<EvaluationResult, EvaluationError> {
        if len == 0 {
            return Ok(context
                .this
                .as_deref()
                .cloned()
                .unwrap_or(EvaluationResult::Empty));
        }
        Ok(nodes.focus(&segments[..len].join("."), context)?.clone())
    };
    let resource = node(resources[resource_at].0)?;
    let root = node(resources[root_at].0)?;
    let mut scoped = context.clone();
    // The memo caches `%resource`-rooted chains for the root resource.
    scoped.root_memo = None;
    scoped.set_variable_result("resource", resource);
    scoped.set_variable_result("rootResource", root);
    Ok(Some(scoped))
}

fn evaluate_at(
    ast: &Expression,
    scope: &Scope<'_>,
    context: &EvaluationContext,
    nodes: &mut NodeCache,
) -> ConstraintOutcome {
    let path = scope.path;
    let relative = path.split_once('.').map(|(_, rest)| rest).unwrap_or("");
    if relative.is_empty() {
        // At the root `%context` is the resource itself.
        let rooted;
        let context = if scope.expression.contains("%context")
            && let Some(this) = context.this.as_deref()
        {
            let mut c = context.clone();
            c.set_variable_result("context", this.clone());
            rooted = c;
            &rooted
        } else {
            context
        };
        return match helios_fhirpath::evaluator::evaluate(ast, context, None) {
            Ok(result) => coerce(result, scope.empty_fails),
            Err(e) => evaluation_error(&e),
        };
    }
    let scoped =
        if scope.expression.contains("%resource") || scope.expression.contains("%rootResource") {
            match scoped_context(scope, relative, context, nodes) {
                Ok(scoped) => scoped,
                Err(e) => return evaluation_error(&e),
            }
        } else {
            None
        };
    let focus = match nodes.focus(relative, context) {
        Ok(focus) => focus,
        Err(e) => return evaluation_error(&e),
    };
    let items: &[EvaluationResult] = match focus {
        EvaluationResult::Collection { items, .. } => items,
        EvaluationResult::Empty => &[],
        single => std::slice::from_ref(single),
    };
    let base_context = scoped.as_ref().unwrap_or(context);
    let binds_context = scope.expression.contains("%context");
    for item in items {
        let item_context;
        let context = if binds_context {
            let mut c = base_context.clone();
            c.set_variable_result("context", item.clone());
            item_context = c;
            &item_context
        } else {
            base_context
        };
        let result = match helios_fhirpath::evaluator::evaluate(ast, context, Some(item)) {
            Ok(result) => result,
            Err(e) => return evaluation_error(&e),
        };
        // `(expr).allTrue()`: empty passes, every item must be `true`.
        let values: &[EvaluationResult] = match &result {
            EvaluationResult::Collection { items, .. } => items,
            EvaluationResult::Empty => &[],
            single => std::slice::from_ref(single),
        };
        if values.is_empty() && scope.empty_fails {
            return ConstraintOutcome::Failed;
        }
        for value in values {
            match value {
                EvaluationResult::Boolean(true, ..) => {}
                EvaluationResult::Boolean(false, ..) | EvaluationResult::Empty => {
                    return ConstraintOutcome::Failed;
                }
                _ => {
                    return ConstraintOutcome::NotEvaluable(
                        "evaluation error: Type Error: allTrue expects a collection of Booleans"
                            .to_string(),
                    );
                }
            }
        }
    }
    ConstraintOutcome::Passed
}

/// The expression actually evaluated for a constraint.
///
/// - R4 through R5 give the two narrative invariants the same expression,
///   `htmlChecks()`, though they state different rules: `txt-1` the allowed
///   elements and attributes, `txt-2` "SHALL have some non-whitespace
///   content". Evaluating `txt-2` as written would re-check `txt-1` and leave
///   the content rule unchecked, so it runs `htmlChecks2()`, the content
///   check (the HL7 validator's name for it). R6 folds both rules into
///   `txt-1` and has no `txt-2`.
/// - The `as(type)` *function* filters a collection by type in the HL7
///   validator, and invariants rely on it: dom-3 applies it to
///   `%resource.descendants()`. helios-fhirpath follows the FHIRPath
///   spec's singleton rule and fails, so dom-3 never ran. The function form
///   is evaluated as `ofType(type)`, which is the same on a single item and
///   filters a collection; the `as` operator is left alone.
fn effective_expression<'a>(id: &str, expression: &'a str) -> Cow<'a, str> {
    if id == "txt-2" && expression.trim() == "htmlChecks()" {
        return Cow::Borrowed("htmlChecks2()");
    }
    // R4 and R4B publish que-12 as `enableWhen.count() > 2`, against its own
    // text ("more than one enableWhen"); the HL7 validator reads `> 1`.
    if id == "que-12" && expression.contains("enableWhen.count() > 2") {
        return Cow::Owned(expression.replace("enableWhen.count() > 2", "enableWhen.count() > 1"));
    }
    // R4 publishes que-7 as `answer is Boolean`: the System type, which a
    // FHIR `answerBoolean` is not, so every `exists` condition failed. R4B
    // on read `answer is boolean`, as the HL7 validator judges R4 too.
    if id == "que-7" && expression.contains("answer is Boolean") {
        return Cow::Owned(expression.replace("answer is Boolean", "answer is boolean"));
    }
    // R4 and R4B publish tim-9 as `(when in ('C' | …)).not()`, but `when`
    // repeats and `in` takes a single item, so a Timing with an offset and
    // two `when` values (`["ACM", "AC"]`) raised an error and was refused.
    // R5 publishes the rule as intended ("not C, CM, CD, CV"), item by item.
    if id == "tim-9" && expression.contains(TIM_9_PUBLISHED) {
        return Cow::Owned(expression.replace(TIM_9_PUBLISHED, TIM_9_R5));
    }
    if expression.contains(".as(") {
        return Cow::Owned(expression.replace(".as(", ".ofType("));
    }
    Cow::Borrowed(expression)
}

/// The R4/R4B tim-9 term that applies `in` to the repeating `when`.
const TIM_9_PUBLISHED: &str = "((when in ('C' | 'CM' | 'CD' | 'CV')).not())";

/// The same term as R5 publishes it.
const TIM_9_R5: &str = "when.select($this in ('C' | 'CM' | 'CD' | 'CV')).allFalse()";

/// Build the combined focus+invariant expression — the former evaluation
/// plumbing, kept as the reference [`evaluate_at`] is tested against from a dotted validator
/// path (`Patient.contact.0` → `contact[0].all((<expr>).allTrue())`).
#[cfg(test)]
fn combine(path: &str, expression: &str) -> String {
    let mut relative = String::new();
    for segment in path.split('.').skip(1) {
        if segment.chars().all(|c| c.is_ascii_digit()) && !segment.is_empty() {
            relative.push('[');
            relative.push_str(segment);
            relative.push(']');
        } else {
            if !relative.is_empty() {
                relative.push('.');
            }
            relative.push_str(segment);
        }
    }
    if relative.is_empty() {
        expression.to_string()
    } else {
        format!("{relative}.all(({expression}).allTrue())")
    }
}

/// Invariants of the core specification whose expression, as published,
/// raises an evaluation error on valid resources. They stay not evaluable (a
/// warning), as they were before evaluation errors took the constraint's
/// severity: reported as errors they refuse valid writes in enforce mode.
///
/// Matched on the whole expression, so a profile's own invariant is never
/// exempt, and the corrected expression of a later FHIR version is not
/// either. `tests/constraint_corpus.rs` runs the invariants over the
/// specification's examples and fails when an entry here is no longer
/// needed, or when another invariant needs one. Making these evaluate is
/// #3163.
const DEFECTIVE_AS_PUBLISHED: &[&str] = &[
    // R4 dom-3: `as()` over every descendant of the resource. `as()` takes a
    // single item; R5 publishes the invariant with `ofType()`.
    "contained.where((('#'+id in (%resource.descendants().reference | %resource.descendants().as(canonical) | %resource.descendants().as(uri) | %resource.descendants().as(url))) or descendants().where(reference = '#').exists() or descendants().where(as(canonical) = '#').exists() or descendants().where(as(canonical) = '#').exists()).not()).trace('unmatched', id).empty()",
    // R4B dom-3: the same use of `as()`.
    "contained.where(((id.exists() and ('#'+id in (%resource.descendants().reference | %resource.descendants().as(canonical) | %resource.descendants().as(uri) | %resource.descendants().as(url)))) or descendants().where(reference = '#').exists() or descendants().where(as(canonical) = '#').exists() or descendants().where(as(uri) = '#').exists()).not()).trace('unmatched', id).empty()",
    // R4B sdf-24: `$this.length()` where `$this` is an ElementDefinition, not
    // a string; R5 publishes it as `$this.path.length()`.
    "element.where(type.code='Reference' and id.endsWith('.reference') and type.targetProfile.exists() and id.substring(0,$this.length()-10) in %context.element.where(type.code='CodeableReference').id).exists().not()",
];

/// The outcome for an error the evaluator raised on an invariant.
///
/// An unimplemented function, an undefined variable, a wrong argument count
/// and a failed terminology operation do not depend on the resource: the
/// expression is not evaluable. Every other error is one the resource's data
/// can cause (a function that needs a singleton over a repeated element,
/// arithmetic past its range, a division by zero) and is an evaluation
/// failure.
fn evaluation_error(error: &EvaluationError) -> ConstraintOutcome {
    let detail = format!("evaluation error: {error}");
    let independent_of_data = matches!(
        error,
        EvaluationError::UnsupportedFunction(_)
            | EvaluationError::UndefinedVariable(_)
            | EvaluationError::InvalidArity(_)
    ) || error.is_terminology_error();
    if independent_of_data {
        ConstraintOutcome::NotEvaluable(detail)
    } else {
        ConstraintOutcome::EvaluationFailed(detail)
    }
}

/// FHIRPath 5.1.1 boolean coercion with FHIR invariant semantics.
fn coerce(result: EvaluationResult, empty_fails: bool) -> ConstraintOutcome {
    let empty = if empty_fails {
        ConstraintOutcome::Failed
    } else {
        ConstraintOutcome::Passed
    };
    match result {
        EvaluationResult::Empty => empty,
        EvaluationResult::Boolean(b, ..) => {
            if b {
                ConstraintOutcome::Passed
            } else {
                ConstraintOutcome::Failed
            }
        }
        EvaluationResult::Collection { items, .. } => match items.as_slice() {
            [] => empty,
            [EvaluationResult::Boolean(b, ..)] => {
                if *b {
                    ConstraintOutcome::Passed
                } else {
                    ConstraintOutcome::Failed
                }
            }
            [_] => ConstraintOutcome::NotEvaluable("single non-boolean result".to_string()),
            _ => ConstraintOutcome::EvaluationFailed("multiple results".to_string()),
        },
        _ => ConstraintOutcome::NotEvaluable("single non-boolean result".to_string()),
    }
}

/// Parse raw JSON into the version's typed model (`crates/sof` pattern).
fn parse_typed(resource: &Value, version: FhirVersion) -> Result<FhirResource, String> {
    match version {
        #[cfg(feature = "R4")]
        FhirVersion::R4 => helios_fhir::r4::Resource::deserialize(resource)
            .map(|r| FhirResource::R4(Box::new(r)))
            .map_err(|e| e.to_string()),
        #[cfg(feature = "R4B")]
        FhirVersion::R4B => helios_fhir::r4b::Resource::deserialize(resource)
            .map(|r| FhirResource::R4B(Box::new(r)))
            .map_err(|e| e.to_string()),
        #[cfg(feature = "R5")]
        FhirVersion::R5 => helios_fhir::r5::Resource::deserialize(resource)
            .map(|r| FhirResource::R5(Box::new(r)))
            .map_err(|e| e.to_string()),
        #[cfg(feature = "R6")]
        FhirVersion::R6 => helios_fhir::r6::Resource::deserialize(resource)
            .map(|r| FhirResource::R6(Box::new(r)))
            .map_err(|e| e.to_string()),
        #[allow(unreachable_patterns)]
        other => Err(format!(
            "FHIR version {other:?} not enabled in helios-fhir-validator"
        )),
    }
}

#[cfg(test)]
mod session_tests {
    use super::FhirPathConstraintEvaluator;
    use crate::effects::{ConstraintEvaluator, ConstraintOutcome, DeferredConstraint};
    use helios_fhir::FhirVersion;
    use serde_json::{Value, json};

    fn constraint<'a>(path: &'a str, expression: &'a str) -> DeferredConstraint<'a> {
        DeferredConstraint {
            path,
            id: "t-1",
            expression,
            own_resource: false,
        }
    }

    /// Every evaluation of one session shares one typed parse; a session
    /// that evaluates nothing parses nothing.
    #[test]
    fn a_session_parses_the_resource_once_and_only_when_needed() {
        let evaluator = FhirPathConstraintEvaluator::new();
        let patient = json!({
            "resourceType": "Patient",
            "contact": [{ "name": { "family": "Chalmers" } }, { "gender": "female" }]
        });

        let idle = evaluator.session(&patient, FhirVersion::R4);
        assert!(idle.evaluate(&[], None).is_empty());
        drop(idle);
        assert_eq!(evaluator.typed_parses(), 0, "nothing to evaluate: no parse");

        let session = evaluator.session(&patient, FhirVersion::R4);
        let first = session.evaluate(&[constraint("Patient", "contact.exists()")], None);
        let second = session.evaluate(
            &[
                constraint("Patient.contact.0", "name.exists() or telecom.exists()"),
                constraint("Patient.contact.1", "name.exists() or telecom.exists()"),
            ],
            None,
        );
        assert_eq!(first, vec![ConstraintOutcome::Passed]);
        assert_eq!(
            second,
            vec![ConstraintOutcome::Passed, ConstraintOutcome::Failed]
        );
        assert_eq!(evaluator.typed_parses(), 1, "one parse per session");

        // The per-call entry points give the same answers, one parse each.
        let again = evaluator.evaluate_all(
            &patient,
            FhirVersion::R4,
            &[constraint(
                "Patient.contact.1",
                "name.exists() or telecom.exists()",
            )],
        );
        assert_eq!(again, vec![ConstraintOutcome::Failed]);
        assert_eq!(evaluator.typed_parses(), 2);
    }

    /// A resource the typed model rejects: no constraint is loaded (an
    /// error for the resource), and the failed parse is not retried within
    /// the session.
    #[test]
    fn a_failed_parse_is_remembered_for_the_session() {
        let evaluator = FhirPathConstraintEvaluator::new();
        let broken = json!({ "resourceType": "Patient", "active": "not-a-boolean" });
        let session = evaluator.session(&broken, FhirVersion::R4);
        for _ in 0..2 {
            let out = session.evaluate(&[constraint("Patient", "active.exists()")], None);
            assert!(matches!(
                out.as_slice(),
                [ConstraintOutcome::ResourceNotLoaded(_)]
            ));
        }
        assert_eq!(evaluator.typed_parses(), 1);
    }

    #[test]
    fn constraints_past_the_time_budget_are_not_evaluated() {
        let patient = json!({
            "resourceType": "Patient",
            "contact": [{ "gender": "male" }],
            "name": [{ "given": ["a", "b"] }]
        });
        let constraints: Vec<_> = ["name.exists()", "gender.exists()", "true"]
            .into_iter()
            .map(|expression| constraint("Patient.contact.0", expression))
            .collect();
        let evaluate = |budget| {
            FhirPathConstraintEvaluator::new()
                .with_time_budget(budget)
                .evaluate_all(&patient, FhirVersion::R4, &constraints)
        };

        let ran = vec![
            ConstraintOutcome::Failed,
            ConstraintOutcome::Passed,
            ConstraintOutcome::Passed,
        ];
        assert_eq!(evaluate(None), ran);
        assert_eq!(evaluate(Some(std::time::Duration::from_secs(3600))), ran);

        let outcomes = evaluate(Some(std::time::Duration::ZERO));
        assert_eq!(outcomes.len(), 3);
        for outcome in outcomes {
            assert!(
                matches!(&outcome, ConstraintOutcome::BudgetExhausted(detail) if detail.contains("0 ms")),
                "got {outcome:?}"
            );
        }
    }

    #[test]
    fn the_ast_cache_is_capped() {
        use super::MAX_CACHED_ASTS;
        let evaluator = FhirPathConstraintEvaluator::new();
        let patient = json!({ "resourceType": "Patient" });
        for i in 0..MAX_CACHED_ASTS + 10 {
            let expression = format!("{i} = {i}");
            let _ = evaluator.evaluate_all(
                &patient,
                FhirVersion::R4,
                &[constraint("Patient", &expression)],
            );
        }
        assert_eq!(evaluator.cached_expressions(), MAX_CACHED_ASTS);
    }

    fn cached(evaluator: &super::FhirPathConstraintEvaluator, expression: &str) -> bool {
        evaluator.cache().entries.contains(expression)
    }

    fn key_bytes(evaluator: &super::FhirPathConstraintEvaluator) -> usize {
        let cache = evaluator.cache();
        let summed: usize = cache.entries.iter().map(|(key, _)| key.len()).sum();
        assert_eq!(cache.bytes, summed, "the byte count tracks the keys");
        summed
    }

    #[test]
    fn a_full_cache_evicts_the_least_recently_used_invariant() {
        use super::{AstCache, MAX_CACHED_ASTS};

        let ast = std::sync::Arc::new(helios_fhirpath::parse_expression("true").unwrap());
        let mut cache = AstCache::default();
        cache.insert("name.exists()", std::sync::Arc::clone(&ast));
        cache.insert("gender.exists()", std::sync::Arc::clone(&ast));
        for i in 0..MAX_CACHED_ASTS - 2 {
            cache.insert(&format!("{i} = {i}"), std::sync::Arc::clone(&ast));
        }
        assert_eq!(cache.entries.len(), MAX_CACHED_ASTS);

        assert!(cache.get("name.exists()").is_some());
        cache.insert("'new' = 'new'", ast);

        assert_eq!(cache.entries.len(), MAX_CACHED_ASTS);
        assert!(
            cache.entries.contains("'new' = 'new'"),
            "a full cache admits"
        );
        assert!(
            cache.entries.contains("name.exists()"),
            "recently used stays"
        );
        assert!(
            !cache.entries.contains("gender.exists()"),
            "the oldest goes"
        );
        let summed: usize = cache.entries.iter().map(|(key, _)| key.len()).sum();
        assert_eq!(cache.bytes, summed);
    }

    #[test]
    fn a_flood_of_invariants_does_not_keep_later_ones_out() {
        use super::{FhirPathConstraintEvaluator, MAX_CACHED_ASTS};

        let evaluator = FhirPathConstraintEvaluator::new();
        for i in 0..MAX_CACHED_ASTS + 10 {
            evaluator.ast(&format!("{i} = {i}")).unwrap();
        }
        let first = evaluator.ast("name.exists()").unwrap();
        let second = evaluator.ast("name.exists()").unwrap();
        assert!(
            std::sync::Arc::ptr_eq(&first, &second),
            "an invariant first seen after the cache filled is reused"
        );
    }

    #[test]
    fn an_oversized_invariant_is_parsed_but_not_cached() {
        use super::{FhirPathConstraintEvaluator, MAX_CACHED_EXPRESSION_BYTES};

        let evaluator = FhirPathConstraintEvaluator::new();
        let filler = "a".repeat(MAX_CACHED_EXPRESSION_BYTES);
        let oversized = format!("'{filler}' = '{filler}'");
        evaluator.ast(&oversized).unwrap();
        assert!(!cached(&evaluator, &oversized));
        assert_eq!(key_bytes(&evaluator), 0);

        let at_limit = format!("'{}'", "a".repeat(MAX_CACHED_EXPRESSION_BYTES - 2));
        assert_eq!(at_limit.len(), MAX_CACHED_EXPRESSION_BYTES);
        evaluator.ast(&at_limit).unwrap();
        assert!(cached(&evaluator, &at_limit));
        assert_eq!(key_bytes(&evaluator), MAX_CACHED_EXPRESSION_BYTES);
    }

    #[test]
    fn cached_expression_text_stays_under_the_byte_bound() {
        use super::{AstCache, MAX_CACHED_ASTS, MAX_CACHED_TOTAL_BYTES};

        let ast = std::sync::Arc::new(helios_fhirpath::parse_expression("true").unwrap());
        let mut cache = AstCache::default();
        let filler = "a".repeat(4000);
        let expression = |i: usize| format!("'{filler}' = '{i}'");
        let count = MAX_CACHED_TOTAL_BYTES / 4000 + 20;
        assert!(count < MAX_CACHED_ASTS, "the byte bound is the one reached");
        for i in 0..count {
            cache.insert(&expression(i), std::sync::Arc::clone(&ast));
        }

        let summed: usize = cache.entries.iter().map(|(key, _)| key.len()).sum();
        assert_eq!(cache.bytes, summed);
        assert!(summed <= MAX_CACHED_TOTAL_BYTES);
        assert!(summed > MAX_CACHED_TOTAL_BYTES - 2 * expression(0).len());
        assert!(cache.entries.contains(&expression(count - 1)));
        assert!(!cache.entries.contains(&expression(0)));
    }

    #[test]
    fn caching_the_same_invariant_twice_counts_its_bytes_once() {
        use super::AstCache;

        let ast = std::sync::Arc::new(helios_fhirpath::parse_expression("true").unwrap());
        let mut cache = AstCache::default();
        cache.insert("true", std::sync::Arc::clone(&ast));
        cache.insert("true", ast);
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.bytes, "true".len());
    }

    /// R4's tim-9 judges every `when` of a Timing with an offset (as R5
    /// publishes it) instead of failing on the repeated element.
    #[test]
    fn r4_tim_9_judges_each_when() {
        let evaluator = FhirPathConstraintEvaluator::new();
        let tim9 =
            "offset.empty() or (when.exists() and ((when in ('C' | 'CM' | 'CD' | 'CV')).not()))";
        let plan = |when: Value| {
            json!({
                "resourceType": "CarePlan", "status": "active", "intent": "plan",
                "subject": {"reference": "Patient/p"},
                "activity": [{"detail": {"status": "scheduled",
                    "scheduledTiming": {"repeat": {"offset": 1, "when": when}}}}]
            })
        };
        let at = "CarePlan.activity.0.detail.scheduledTiming.repeat";
        let judge = |resource: &Value| {
            let c = DeferredConstraint {
                path: at,
                id: "tim-9",
                expression: tim9,
                own_resource: false,
            };
            evaluator
                .evaluate_all(resource, FhirVersion::R4, &[c])
                .remove(0)
        };
        let out = judge(&plan(json!(["ACM", "AC"])));
        assert!(matches!(out, ConstraintOutcome::Passed), "{out:?}");
        let out = judge(&plan(json!(["AC", "CM"])));
        assert!(matches!(out, ConstraintOutcome::Failed), "{out:?}");
        let out = judge(&plan(json!(["C"])));
        assert!(matches!(out, ConstraintOutcome::Failed), "{out:?}");
    }

    /// #3329: an error the resource's data causes is an evaluation failure;
    /// one the expression causes whatever the data is stays not evaluable,
    /// and so do the core invariants defective as published.
    #[test]
    fn evaluation_errors_are_sorted_by_whether_the_data_can_cause_them() {
        let evaluator = FhirPathConstraintEvaluator::new();
        let patient =
            json!({"resourceType": "Patient", "name": [{"family": "a"}, {"family": "b"}]});
        let out = evaluator.evaluate_all(
            &patient,
            FhirVersion::R4,
            &[
                constraint("Patient", "name.family.substring(0, 1) = 'a'"),
                constraint("Patient", "noSuchFunction()"),
                constraint("Patient", super::DEFECTIVE_AS_PUBLISHED[0]),
            ],
        );
        assert!(
            matches!(out[0], ConstraintOutcome::EvaluationFailed(_)),
            "{:?}",
            out[0]
        );
        assert!(
            matches!(out[1], ConstraintOutcome::NotEvaluable(_)),
            "{:?}",
            out[1]
        );
        assert!(
            !matches!(out[2], ConstraintOutcome::EvaluationFailed(_)),
            "{:?}",
            out[2]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{combine, effective_expression};
    use crate::effects::{ConstraintEvaluator, ConstraintOutcome, Deferred, DeferredConstraint};
    use helios_fhir::FhirVersion;
    use serde_json::Value;

    /// The old plumbing: one combined expression per constraint, parsed and
    /// evaluated from the root.
    fn legacy(resource: &Value, constraints: &[DeferredConstraint<'_>]) -> Vec<ConstraintOutcome> {
        let typed = match super::parse_typed(resource, FhirVersion::R4) {
            Ok(t) => t,
            Err(e) => {
                let detail = format!("resource does not parse into the typed model: {e}");
                return constraints
                    .iter()
                    .map(|_| ConstraintOutcome::ResourceNotLoaded(detail.clone()))
                    .collect();
            }
        };
        let context = helios_fhirpath::EvaluationContext::new(vec![typed]);
        constraints
            .iter()
            .map(|c| {
                let combined = combine(c.path, &effective_expression(c.id, c.expression));
                match helios_fhirpath::parse_expression(&combined) {
                    Ok(ast) => match helios_fhirpath::evaluator::evaluate(&ast, &context, None) {
                        Ok(result) => super::coerce(result, false),
                        Err(e) => ConstraintOutcome::NotEvaluable(format!("evaluation error: {e}")),
                    },
                    Err(e) => ConstraintOutcome::NotEvaluable(format!("parse error: {e}")),
                }
            })
            .collect()
    }

    fn same(a: &ConstraintOutcome, b: &ConstraintOutcome) -> bool {
        match (a, b) {
            (ConstraintOutcome::NotEvaluable(_), ConstraintOutcome::NotEvaluable(_)) => true,
            _ => a == b,
        }
    }

    /// Node-cached evaluation gives exactly the outcomes of the combined
    /// expressions it replaced, over the R4 spec example corpus (every
    /// invariant the core pack attaches, at every node path).
    #[test]
    fn node_cached_evaluation_matches_combined_expressions() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fhir/tests/data/json/R4");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("spec corpus not present at {}; skipping", dir.display());
            return;
        };
        let mut files: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
        files.sort();
        let validator = crate::Validator::new(crate::packs::core_registry(FhirVersion::R4));
        let evaluator = super::FhirPathConstraintEvaluator::new();
        let (mut resources, mut checked, mut failed) = (0usize, 0usize, 0usize);
        let mut diffs = Vec::new();
        // The legacy plumbing is quadratic in resource size, so by default
        // a sample of small files keeps a debug run short;
        // `VALIDATOR_FULL_CORPUS=1` (best with `--release`) checks them all.
        let full = std::env::var_os("VALIDATOR_FULL_CORPUS").is_some();
        let step = if full { 1 } else { 5 };
        for path in files.iter().step_by(step) {
            if !full && std::fs::metadata(path).map(|m| m.len()).unwrap_or(0) > 12_000 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            let Ok(resource) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if resource.get("resourceType").is_none() {
                continue;
            }
            let outcome = validator.validate_sync(&resource, &crate::ValidationOptions::default());
            let constraints: Vec<DeferredConstraint<'_>> = outcome
                .deferred
                .iter()
                .filter_map(|d| match d {
                    Deferred::Constraint {
                        path,
                        id,
                        expression,
                        own_resource,
                        ..
                    } => Some(DeferredConstraint {
                        path,
                        id,
                        expression,
                        own_resource: *own_resource,
                    }),
                    _ => None,
                })
                .collect();
            resources += 1;
            let new = evaluator.evaluate_all(&resource, FhirVersion::R4, &constraints);
            let old = legacy(&resource, &constraints);
            for ((c, n), o) in constraints.iter().zip(&new).zip(&old) {
                checked += 1;
                if *n == ConstraintOutcome::Failed {
                    failed += 1;
                }
                if !same(n, o) {
                    diffs.push(format!(
                        "{}: {} at {}: new {n:?} old {o:?}",
                        path.file_name().unwrap().to_string_lossy(),
                        c.id,
                        c.path
                    ));
                }
            }
        }
        assert!(resources > 300, "corpus too small: {resources}");
        assert!(
            diffs.is_empty(),
            "{} of {checked} outcomes differ ({failed} failures):\n{}",
            diffs.len(),
            diffs
                .iter()
                .take(40)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
        // The cache is keyed by expression, not by node path.
        assert!(
            evaluator.cached_expressions() < 2_000,
            "{}",
            evaluator.cached_expressions()
        );
        eprintln!(
            "{resources} resources, {checked} constraint outcomes identical ({failed} failures)"
        );
    }

    /// Per-invariant cost breakdown for one resource (diagnostics, not a
    /// check): `CONSTRAINT_PROFILE=<file.json> cargo test --release -p
    /// helios-fhir-validator --features fhirpath --lib constraint_cost --
    /// --ignored --nocapture`.
    #[test]
    #[ignore]
    fn constraint_cost_profile() {
        let Some(path) = std::env::var_os("CONSTRAINT_PROFILE") else {
            return;
        };
        let resource: Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("json");
        let validator = crate::Validator::new(crate::packs::core_registry(FhirVersion::R4));
        let outcome = validator.validate_sync(&resource, &crate::ValidationOptions::default());
        let constraints: Vec<DeferredConstraint<'_>> = outcome
            .deferred
            .iter()
            .filter_map(|d| match d {
                Deferred::Constraint {
                    path,
                    id,
                    expression,
                    own_resource,
                    ..
                } => Some(DeferredConstraint {
                    path,
                    id,
                    expression,
                    own_resource: *own_resource,
                }),
                _ => None,
            })
            .collect();
        let evaluator = super::FhirPathConstraintEvaluator::new();
        let started = std::time::Instant::now();
        evaluator.evaluate_all(&resource, FhirVersion::R4, &constraints);
        eprintln!(
            "{} constraints, all at once: {:?}",
            constraints.len(),
            started.elapsed()
        );
        // Per invariant id: all its occurrences in one call (one typed parse
        // and node navigation each, subtracted below).
        let mut groups: std::collections::BTreeMap<&str, Vec<DeferredConstraint<'_>>> =
            Default::default();
        for c in &constraints {
            groups.entry(c.id).or_default().push(*c);
        }
        let mut by_id: std::collections::BTreeMap<&str, (usize, std::time::Duration)> =
            Default::default();
        for (id, group) in &groups {
            let t = std::time::Instant::now();
            evaluator.evaluate_all(&resource, FhirVersion::R4, group);
            by_id.insert(id, (group.len(), t.elapsed()));
        }
        let typed = std::time::Instant::now();
        let _ = super::parse_typed(&resource, FhirVersion::R4)
            .map(|t| helios_fhirpath::EvaluationContext::new(vec![t]));
        let per_call = typed.elapsed();
        let mut rows: Vec<_> = by_id.into_iter().collect();
        rows.sort_by_key(|(_, (_, d))| std::cmp::Reverse(*d));
        eprintln!("(each group call includes the typed parse + context: {per_call:?})");
        for (id, (n, d)) in rows.iter().take(25) {
            eprintln!("{id:>10} x{n:<5} {d:?}");
        }
    }

    #[test]
    fn txt_2_checks_content_not_names() {
        assert_eq!(
            effective_expression("txt-2", "htmlChecks()"),
            "htmlChecks2()"
        );
        assert_eq!(
            effective_expression("txt-1", "htmlChecks()"),
            "htmlChecks()"
        );
        assert_eq!(effective_expression("txt-2", "other()"), "other()");
        // R4/R4B tim-9 reads as R5 publishes it; R5's own text is unchanged.
        let r4 =
            "offset.empty() or (when.exists() and ((when in ('C' | 'CM' | 'CD' | 'CV')).not()))";
        let r5 = "offset.empty() or (when.exists() and when.select($this in ('C' | 'CM' | 'CD' | 'CV')).allFalse())";
        assert_eq!(effective_expression("tim-9", r4), r5);
        assert_eq!(effective_expression("tim-9", r5), r5);
    }

    #[test]
    fn as_function_filters_like_of_type() {
        assert_eq!(
            effective_expression("dom-3", "%resource.descendants().as(canonical)"),
            "%resource.descendants().ofType(canonical)"
        );
        assert_eq!(
            effective_expression("x-1", "(value as Quantity).exists()"),
            "(value as Quantity).exists()"
        );
    }

    #[test]
    fn combines_paths_into_focused_expressions() {
        assert_eq!(combine("Patient", "name.exists()"), "name.exists()");
        assert_eq!(
            combine("Patient.contact.0", "name.exists() or telecom.exists()"),
            "contact[0].all((name.exists() or telecom.exists()).allTrue())"
        );
        assert_eq!(
            combine("Patient.name.2.given", "length() < 10"),
            "name[2].given.all((length() < 10).allTrue())"
        );
    }
}
