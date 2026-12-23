//! The cooperative validation walk.
//!
//! Port of the FHIR Schema validation algorithm (`docs/algorythm.md` and the
//! reference validator `fhirschema-js/src/index.js`), with the divergences
//! called out inline. The behavioral contract is the vendored conformance
//! suite; where the reference validator and this port differ, no fixture
//! distinguishes them and the difference is documented.
//!
//! # Deterministic error-emission order
//!
//! 1. Schema sets iterate in insertion order, ancestors first: a schema's
//!    `base` chain is added before the schema itself (pinned by fixture
//!    `4_required.json`: the base's `required` errors precede the profile's).
//! 2. Within one schema, keyword validators run in the canonical order
//!    `fixed, pattern, constraints, required, excluded, binding, elements,
//!    choices` (the reference validator follows JSON key declaration order;
//!    no fixture distinguishes).
//! 3. Data keys are walked in document order (`serde_json`'s
//!    `preserve_order`), array items in index order.
//! 4. Node-level keyword errors precede per-key errors; choice-conflict
//!    errors (`postValidate`) come last for each node.
//!
//! # Known divergences from the reference validator
//!
//! - Unresolvable schema references produce an `unknown-schema` error and
//!   validation continues; the reference validator throws.
//! - `excluded` is enforced (the reference implementation crashes on it).
//! - Dynamic `Resource` schemas are resolved per array item; the reference
//!   validator leaks them into the shared element set across siblings.
//! - A choice branch declared by several layers is counted once per node in
//!   the multiple-choices-present check (the reference validator counts it
//!   once per layer, which would false-positive on real profiles).
//! - The choice-group *declarer* schema joins a branch element's set under
//!   the key `{layer}.{group}` (the reference validator uses `{layer}.{key}`,
//!   which silently overwrites the branch schema and loses its constraints).

use super::bundle::{Entry, Resolution};
use super::errors::{self, ErrorKind, Severity, ValidationError};
use super::path::PathTracker;
use super::{SyncOutcome, UnknownExtensionPolicy, UnknownProfilePolicy, ValidationOptions};
use crate::effects::Deferred;
use crate::resolver::SchemaResolver;
use crate::schema::FhirSchema;
use indexmap::IndexMap;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// The special element type resolved dynamically from `data.resourceType`.
const RESOURCE_TYPE_NAME: &str = "Resource";

/// A cooperative schema set (the *schemata*): insertion-ordered, ancestors
/// first, deduplicated both by resolution key and by schema identity.
#[derive(Clone, Default)]
pub(super) struct SchemaSet {
    map: IndexMap<String, Arc<FhirSchema>>,
    /// Identity dedup (`Arc` pointer): the same schema reachable under
    /// several aliases (name and canonical URL) is added once.
    seen: HashSet<usize>,
    /// Registry targets of the `elementReference`s already followed, by
    /// `Arc` pointer. The schema added for a reference is a fresh copy
    /// without cardinality, so `seen` cannot recognise it; this set ends a
    /// reference that leads back to one already followed.
    followed: HashSet<usize>,
}

impl SchemaSet {
    fn new() -> Self {
        Self::default()
    }

    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    fn contains_key(&self, key: &str) -> bool {
        self.map.contains_key(key)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, &Arc<FhirSchema>)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub(super) fn schemas(&self) -> impl Iterator<Item = &Arc<FhirSchema>> {
        self.map.values()
    }
}

/// See [`super::SyncOutcome::cascades`].
#[derive(Debug, Clone)]
pub(crate) struct Cascade {
    /// The reference element.
    pub(crate) path: String,
    pub(crate) reference: String,
    pub(crate) candidates: Vec<String>,
    /// The target entry's resource (`Bundle.entry.3.resource`).
    pub(crate) target_path: String,
    /// The entry claims one of the candidates in `meta.profile`.
    pub(crate) claims_candidate: bool,
}

/// A reference to an entry of the root Bundle that claims one of the
/// reference's target profiles, judged once the walk is done (see
/// [`resolve_pending_targets`]).
pub(super) struct PendingTarget<'a> {
    pub(super) cascade: Cascade,
    pub(super) target: &'a Value,
}

pub(super) struct WalkCtx<'a> {
    resolver: &'a dyn SchemaResolver,
    /// See [`Cascade`].
    pub(super) cascades: Vec<Cascade>,
    /// See [`PendingTarget`].
    pub(super) pending_targets: Vec<PendingTarget<'a>>,
    /// Paths of nested resources whose resourceType is unknown (reported
    /// once there).
    pub(super) unknown_resource_paths: HashSet<String>,
    errors: Vec<ValidationError>,
    deferred: Vec<Deferred>,
    pub(super) path: PathTracker,
    /// Opt-in extension-context warnings (#615).
    check_extension_context: bool,
    /// Layer `meta.profile` claims, at the root and on nested resources.
    use_meta_profiles: bool,
    /// What an unresolvable `meta.profile` claim reports.
    unknown_profile: UnknownProfilePolicy,
    unknown_extensions: UnknownExtensionPolicy,
    /// `ImplementationGuide.global` profiles, `(resource type, canonical)`.
    global_profiles: Vec<(String, String)>,
    /// See [`ValidationOptions::hl7_urls`].
    pub(super) hl7_urls: Option<Severity>,
    /// Issues already emitted, by `(kind, severity, path, message)`. A
    /// profile compiled from its snapshot repeats every keyword it inherits
    /// (`required`, `min`, slice cardinalities, ...), and each layer of the
    /// cooperative set judges the node on its own — so a fact asserted by
    /// the base and restated by two profiles would otherwise be reported
    /// three times, identically.
    emitted: HashSet<(ErrorKind, Severity, String, String)>,
    /// Binding obligations already deferred, by `(path, valueSet,
    /// strength)`: the same inherited binding from several layers is checked
    /// (and reported) once. Constraints are deduplicated by `(path, id)` in
    /// the effects pass; bindings carry no id, so they are folded here.
    deferred_bindings: HashSet<(String, String, Option<String>)>,
    /// `(id, resourceType)` of the contained resources of each resource
    /// being walked, innermost last (for `#id` reference targets).
    contained: Vec<Vec<(String, String)>>,
    /// The entries of each Bundle being walked, innermost last (for
    /// Bundle-internal reference targets and `resolve()` discriminators).
    bundles: Vec<Rc<Vec<Entry<'a>>>>,
    /// The resources being walked, innermost last (the source of a
    /// reference: its `fullUrl` and `contained`).
    resources: Vec<&'a Value>,
    /// `(path depth, resourceType)` of each resource being walked, innermost
    /// last: element paths of extension parents are taken relative to the
    /// innermost resource (`Patient.name` inside `Bundle.entry.0.resource`).
    resource_roots: Vec<(usize, String)>,
    /// The urls of the extensions being walked, innermost last (for
    /// `extension`-type contexts of nested extensions).
    extension_urls: Vec<String>,
    /// The `_foo` sidecar (id/extension) of the primitive being validated,
    /// if any: element keywords on a primitive (`required: ["extension"]`
    /// from a profile constraining `display.extension`) describe it.
    primitive_sidecar: Option<&'a Value>,
    /// How many slice-membership validations enclose this walk (each
    /// validates a value against a profile in a fresh context).
    nesting: usize,
    /// Slice-membership verdicts by `(value address, profile)`, shared by
    /// the nested walks of one validation. An entry is written `true` while
    /// its validation runs, so reference cycles terminate.
    conformance: Rc<RefCell<HashMap<(usize, String), bool>>>,
    /// Evaluates one invariant (`root resource, dotted path, id,
    /// expression` → passes) while choosing among type profiles; `None`
    /// when the caller has no FHIRPath engine.
    invariants: Option<&'a InvariantCheck<'a>>,
}

/// Nested slice-membership validations deeper than this are assumed to
/// conform (profile chains through `resolve()` rarely exceed three).
const MAX_NESTING: usize = 6;

impl<'a> WalkCtx<'a> {
    /// An empty primitive with no sidecar children has neither a value nor
    /// children (ele-1), with the HL7 FHIR packs loaded.
    pub(super) fn empty_primitive_breaks_ele1(&self) -> bool {
        knows_hl7_extensions(self.resolver)
            && self
                .primitive_sidecar
                .and_then(Value::as_object)
                .is_none_or(|o| o.keys().all(|k| k == "id"))
    }

    pub(super) fn resolver(&self) -> &dyn SchemaResolver {
        self.resolver
    }

    /// The type of the contained resource `id` of the innermost resource.
    /// The type of the entry whose `fullUrl` is `url` in the innermost
    /// Bundle being walked.
    pub(super) fn bundle_entry_type(&self, url: &str) -> Option<String> {
        self.bundles
            .last()?
            .iter()
            .find(|e| e.full_url == Some(url))
            .and_then(|e| e.resource.get("resourceType"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// Resolve a literal reference from the node being walked: `#id` to a
    /// contained resource of an enclosing resource, anything else to an
    /// entry of the innermost Bundle (by the Bundle rules, from the entry
    /// the walk is inside). `None` when it names nothing at hand.
    pub(super) fn resolve_reference(&self, reference: &str) -> Option<&'a Value> {
        if let Some(id) = reference.strip_prefix('#') {
            for resource in self.resources.iter().rev() {
                if id.is_empty() {
                    return Some(resource);
                }
                let found = resource
                    .get("contained")
                    .and_then(Value::as_array)
                    .and_then(|items| {
                        items
                            .iter()
                            .find(|c| c.get("id").and_then(Value::as_str) == Some(id))
                    });
                if found.is_some() {
                    return found;
                }
            }
            return None;
        }
        let entries = self.bundles.last()?;
        // The entry the walk is inside: the innermost resource that is one
        // of the Bundle's entry resources.
        let source = self
            .resources
            .iter()
            .rev()
            .find_map(|r| entries.iter().find(|e| std::ptr::eq(e.resource, *r)));
        match super::bundle::resolve(entries, reference, source.and_then(|e| e.full_url)) {
            Resolution::Found(index) => Some(entries[index].resource),
            Resolution::Cannot(_) | Resolution::NotFound => None,
        }
    }

    /// Does `value` (a node of the data being walked) conform to
    /// `profile`? It is validated against the profile in this walk's
    /// context (its Bundle and enclosing resources stay resolvable), and
    /// conforms without error-severity structural issues — how the HL7
    /// validator decides `profile` slice membership. Verdicts are memoised
    /// per validation.
    pub(super) fn conforms_to(&self, value: &'a Value, profile: &str) -> bool {
        let key = (std::ptr::from_ref(value) as usize, profile.to_string());
        if let Some(&known) = self.conformance.borrow().get(&key) {
            return known;
        }
        if self.nesting >= MAX_NESTING {
            return true;
        }
        self.conformance.borrow_mut().insert(key.clone(), true);
        let started = std::time::Instant::now();
        let outcome = self.nested_outcome(value, profile);
        let conforms = outcome.errors.iter().all(|e| e.severity != Severity::Error);
        if tracing::enabled!(target: "helios_fhir_validator::timing", tracing::Level::TRACE) {
            let at = self.path.render_dotted();
            tracing::trace!(
                target: "helios_fhir_validator::timing",
                at = %at,
                profile,
                nesting = self.nesting,
                conforms,
                elapsed_us = started.elapsed().as_micros() as u64,
                "nested conformance walk"
            );
        }
        self.conformance.borrow_mut().insert(key, conforms);
        conforms
    }

    /// Validate `value` against `profile` alone, in a fresh walk (paths
    /// rooted at the value).
    pub(super) fn nested_outcome(&self, value: &'a Value, profile: &str) -> SyncOutcome {
        let opts = ValidationOptions {
            profiles: vec![profile.to_string()],
            use_meta_profiles: false,
            unknown_profile: UnknownProfilePolicy::Ignore,
            check_extension_context: false,
            unknown_extensions: self.unknown_extensions,
            global_profiles: Vec::new(),
            hl7_urls: None,
        };
        let mut nested = WalkCtx {
            resolver: self.resolver,
            cascades: Vec::new(),
            pending_targets: Vec::new(),
            unknown_resource_paths: HashSet::new(),
            errors: Vec::new(),
            deferred: Vec::new(),
            path: PathTracker::new(
                value
                    .get("resourceType")
                    .and_then(Value::as_str)
                    .unwrap_or_default(),
            ),
            check_extension_context: false,
            use_meta_profiles: false,
            unknown_profile: UnknownProfilePolicy::Ignore,
            unknown_extensions: self.unknown_extensions,
            global_profiles: Vec::new(),
            hl7_urls: None,
            emitted: HashSet::new(),
            deferred_bindings: HashSet::new(),
            contained: Vec::new(),
            bundles: self.bundles.clone(),
            resources: self.resources.clone(),
            resource_roots: Vec::new(),
            primitive_sidecar: None,
            extension_urls: Vec::new(),
            nesting: self.nesting + 1,
            conformance: Rc::clone(&self.conformance),
            invariants: self.invariants,
        };
        run(&mut nested, value, &opts)
    }

    /// Whether `#id` names a contained resource of the innermost resource,
    /// or — from inside a contained resource — of its container.
    pub(super) fn contained_resolves(&self, id: &str) -> bool {
        self.contained
            .iter()
            .rev()
            .take(2)
            .any(|level| level.iter().any(|(cid, _)| cid == id))
    }

    /// The path of `target` when it is an entry resource of the root Bundle
    /// of a top-level walk (`Bundle.entry.3.resource`).
    pub(super) fn root_entry_path(&self, target: &Value) -> Option<String> {
        if self.nesting > 0 {
            return None;
        }
        let root = self.resources.first()?;
        if root.get("resourceType").and_then(Value::as_str) != Some("Bundle") {
            return None;
        }
        root.get("entry")?
            .as_array()?
            .iter()
            .position(|e| e.get("resource").is_some_and(|r| std::ptr::eq(r, target)))
            .map(|i| format!("Bundle.entry.{i}.resource"))
    }

    pub(super) fn contained_type(&self, id: &str) -> Option<String> {
        self.contained
            .last()?
            .iter()
            .find(|(cid, _)| cid == id)
            .map(|(_, rt)| rt.clone())
    }

    pub(super) fn error(&mut self, kind: ErrorKind, message: String) {
        self.error_with_severity(kind, message, Severity::Error);
    }

    pub(super) fn error_with_severity(
        &mut self,
        kind: ErrorKind,
        message: String,
        severity: Severity,
    ) {
        self.error_from(kind, message, severity, None);
    }

    /// Record an obligation for the effects pass.
    pub(super) fn defer(&mut self, deferred: Deferred) {
        self.deferred.push(deferred);
    }

    /// Emit an issue attributed to the profile `source` (see
    /// [`ValidationError::source`]).
    pub(super) fn error_from(
        &mut self,
        kind: ErrorKind,
        message: String,
        severity: Severity,
        source: Option<String>,
    ) {
        self.error_full(kind, message, severity, source, None);
    }

    /// Emit an issue with its HL7-validator wording (see
    /// [`ValidationError::hl7_message`]). Deduplication keys on that wording
    /// when given: two slices failing the same bound at one array share the
    /// pinned `message` but are distinct issues.
    pub(super) fn error_full(
        &mut self,
        kind: ErrorKind,
        message: String,
        severity: Severity,
        source: Option<String>,
        hl7_message: Option<String>,
    ) {
        let path = self.path.render_dotted();
        let key = hl7_message.clone().unwrap_or_else(|| message.clone());
        if self.emitted.insert((kind, severity, path.clone(), key)) {
            self.errors.push(
                ValidationError::new(kind, path, message)
                    .with_severity(severity)
                    .with_source(source)
                    .with_hl7_message(hl7_message),
            );
        }
    }
}

/// Judge the deferred reference targets (Reference_REF_CantMatchChoice).
/// The walk validated each such entry against the profiles it claims, a
/// candidate among them: without an error-severity issue on the entry it
/// conforms to the candidate. Only an entry with errors is walked again
/// against each candidate, exactly as an immediate check would have.
fn resolve_pending_targets(ctx: &mut WalkCtx<'_>) {
    let pending = std::mem::take(&mut ctx.pending_targets);
    for PendingTarget { cascade, target } in pending {
        let prefix = format!("{}.", cascade.target_path);
        let clean = !ctx.errors.iter().any(|e| {
            e.severity == Severity::Error
                && (e.path == cascade.target_path || e.path.starts_with(&prefix))
        });
        if clean
            || cascade
                .candidates
                .iter()
                .any(|p| ctx.conforms_to(target, p))
        {
            ctx.cascades.push(cascade);
        } else {
            let message = format!(
                "Unable to find a profile match for {} among choices: {}",
                cascade.reference,
                cascade.candidates.join(", ")
            );
            if ctx.emitted.insert((
                ErrorKind::ReferenceInvalid,
                Severity::Error,
                cascade.path.clone(),
                message.clone(),
            )) {
                ctx.errors.push(ValidationError::new(
                    ErrorKind::ReferenceInvalid,
                    cascade.path,
                    message,
                ));
            }
        }
    }
}

/// See [`WalkCtx::invariants`].
pub(super) type InvariantCheck<'a> = dyn Fn(&Value, &str, &str, &str) -> bool + Sync + 'a;

pub(super) fn validate<'a>(
    resolver: &'a dyn SchemaResolver,
    resource: &'a Value,
    opts: &ValidationOptions,
    invariants: Option<&'a InvariantCheck<'a>>,
) -> SyncOutcome {
    let resource_type = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let mut ctx = WalkCtx {
        resolver,
        cascades: Vec::new(),
        pending_targets: Vec::new(),
        unknown_resource_paths: HashSet::new(),
        errors: Vec::new(),
        deferred: Vec::new(),
        path: PathTracker::new(resource_type),
        check_extension_context: opts.check_extension_context,
        use_meta_profiles: opts.use_meta_profiles,
        unknown_profile: opts.unknown_profile,
        unknown_extensions: opts.unknown_extensions,
        global_profiles: opts.global_profiles.clone(),
        hl7_urls: opts.hl7_urls,
        emitted: HashSet::new(),
        deferred_bindings: HashSet::new(),
        contained: Vec::new(),
        bundles: Vec::new(),
        resources: Vec::new(),
        resource_roots: Vec::new(),
        primitive_sidecar: None,
        extension_urls: Vec::new(),
        nesting: 0,
        conformance: Rc::default(),
        invariants,
    };
    run(&mut ctx, resource, opts)
}

/// Validate `resource` as the root of `ctx`'s walk.
fn run<'a>(ctx: &mut WalkCtx<'a>, resource: &'a Value, opts: &ValidationOptions) -> SyncOutcome {
    let resolver = ctx.resolver;
    let resource_type = resource
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default();

    // Root schema-set: resourceType, then meta.profile claims, then
    // caller-supplied profiles (the draft-algorithm order).
    let mut set = SchemaSet::new();
    if !resource_type.is_empty() {
        match resolver.resolve(resource_type) {
            Some(schema) => add_schemas_to_set(ctx, &mut set, schema, resource_type),
            None => ctx.error(
                ErrorKind::UnknownSchema,
                errors::msg_unknown_schema(resource_type),
            ),
        }
    }
    add_meta_profiles(ctx, &mut set, resource);
    for profile in &opts.profiles {
        add_profile(
            ctx,
            &mut set,
            profile,
            Some(resource),
            opts.unknown_profile,
            true,
        );
    }

    validate_node(ctx, &set, resource);
    resolve_pending_targets(ctx);

    SyncOutcome {
        errors: std::mem::take(&mut ctx.errors),
        deferred: std::mem::take(&mut ctx.deferred),
        cascades: std::mem::take(&mut ctx.cascades),
    }
}

/// Layer the profiles `resource` claims in `meta.profile` onto `set` (when
/// enabled). An unresolvable claim is located at the claim itself
/// (`meta.profile[i]`), as the HL7 validator reports it.
fn add_meta_profiles(ctx: &mut WalkCtx<'_>, set: &mut SchemaSet, resource: &Value) {
    if !ctx.use_meta_profiles {
        add_global_profiles(ctx, set, resource);
        return;
    }
    let policy = ctx.unknown_profile;
    for (index, profile) in meta_profiles(resource).iter().enumerate() {
        ctx.path.push_key("meta");
        ctx.path.push_key("profile");
        ctx.path.push_index(index);
        add_profile(ctx, set, profile, Some(resource), policy, false);
        ctx.path.pop();
        ctx.path.pop();
        ctx.path.pop();
    }
    if let Some(profile) = vital_signs_profile(resource) {
        add_profile(
            ctx,
            set,
            profile,
            Some(resource),
            UnknownProfilePolicy::Ignore,
            false,
        );
    }
    add_global_profiles(ctx, set, resource);
}

/// Layer the `ImplementationGuide.global` profiles declared for the
/// resource's type onto `set`. Independent of `meta.profile` handling: an IG
/// that declares a global profile holds every resource of that type to it,
/// whatever the resource claims.
fn add_global_profiles(ctx: &mut WalkCtx<'_>, set: &mut SchemaSet, resource: &Value) {
    if ctx.global_profiles.is_empty() {
        return;
    }
    let Some(resource_type) = resource.get("resourceType").and_then(Value::as_str) else {
        return;
    };
    let profiles: Vec<String> = ctx
        .global_profiles
        .iter()
        .filter(|(ty, _)| ty == resource_type)
        .map(|(_, profile)| profile.clone())
        .collect();
    let policy = ctx.unknown_profile;
    for profile in profiles {
        add_profile(ctx, set, &profile, Some(resource), policy, false);
    }
}

/// FHIR R4 requires a vital-signs Observation to conform to the vital signs
/// profile for its kind ("If an observation is a vital sign, it SHALL
/// conform"). As the HL7 validator does, an Observation whose code is one
/// of the vital signs' LOINC or SNOMED CT codes is held to that core
/// profile (`bp` for a systolic pressure, `bodytemp` for 276885007, …),
/// whatever its category or claimed profiles — the code makes it a vital
/// sign. The table is the HL7 validator's (probed against validator_cli:
/// codes it does not map, such as 8462-4, are left alone).
fn vital_signs_profile(resource: &Value) -> Option<&'static str> {
    const VITALS: &[(&str, &str, &str)] = &[
        ("http://loinc.org", "85353-1", "vitalspanel"),
        ("http://loinc.org", "9279-1", "resprate"),
        ("http://snomed.info/sct", "86290005", "resprate"),
        ("http://loinc.org", "8867-4", "heartrate"),
        ("http://loinc.org", "2708-6", "oxygensat"),
        ("http://loinc.org", "59408-5", "oxygensat"),
        ("http://loinc.org", "59417-6", "oxygensat"),
        ("http://snomed.info/sct", "431314004", "oxygensat"),
        ("http://loinc.org", "8310-5", "bodytemp"),
        ("http://loinc.org", "8331-1", "bodytemp"),
        ("http://snomed.info/sct", "276885007", "bodytemp"),
        ("http://snomed.info/sct", "386725007", "bodytemp"),
        ("http://loinc.org", "8302-2", "bodyheight"),
        ("http://loinc.org", "8306-3", "bodyheight"),
        ("http://loinc.org", "8308-9", "bodyheight"),
        ("http://snomed.info/sct", "50373000", "bodyheight"),
        ("http://loinc.org", "9843-4", "headcircum"),
        ("http://loinc.org", "8287-5", "headcircum"),
        ("http://snomed.info/sct", "363812007", "headcircum"),
        ("http://loinc.org", "29463-7", "bodyweight"),
        ("http://loinc.org", "3141-9", "bodyweight"),
        ("http://loinc.org", "39156-5", "bmi"),
        ("http://snomed.info/sct", "60621009", "bmi"),
        ("http://loinc.org", "85354-9", "bp"),
        ("http://loinc.org", "8480-6", "bp"),
        ("http://loinc.org", "76534-7", "bp"),
        ("http://loinc.org", "8459-0", "bp"),
        ("http://snomed.info/sct", "271649006", "bp"),
        ("http://snomed.info/sct", "271650006", "bp"),
    ];
    if resource.get("resourceType").and_then(Value::as_str) != Some("Observation") {
        return None;
    }
    let codings = |key: &str| -> Vec<&Value> {
        match resource.get(key) {
            Some(Value::Array(concepts)) => concepts
                .iter()
                .filter_map(|c| c.get("coding").and_then(Value::as_array))
                .flatten()
                .collect(),
            Some(concept) => concept
                .get("coding")
                .and_then(Value::as_array)
                .map(|c| c.iter().collect())
                .unwrap_or_default(),
            None => Vec::new(),
        }
    };
    codings("code").iter().find_map(|c| {
        let (system, code) = (c.get("system")?.as_str()?, c.get("code")?.as_str()?);
        VITALS
            .iter()
            .find(|(s, k, _)| *s == system && *k == code)
            .map(|(_, _, name)| match *name {
                "vitalspanel" => "http://hl7.org/fhir/StructureDefinition/vitalspanel",
                "resprate" => "http://hl7.org/fhir/StructureDefinition/resprate",
                "heartrate" => "http://hl7.org/fhir/StructureDefinition/heartrate",
                "oxygensat" => "http://hl7.org/fhir/StructureDefinition/oxygensat",
                "bodytemp" => "http://hl7.org/fhir/StructureDefinition/bodytemp",
                "bodyheight" => "http://hl7.org/fhir/StructureDefinition/bodyheight",
                "headcircum" => "http://hl7.org/fhir/StructureDefinition/headcircum",
                "bodyweight" => "http://hl7.org/fhir/StructureDefinition/bodyweight",
                "bmi" => "http://hl7.org/fhir/StructureDefinition/bmi",
                _ => "http://hl7.org/fhir/StructureDefinition/bp",
            })
    })
}

/// `meta.profile` entries, in document order.
fn meta_profiles(resource: &Value) -> Vec<String> {
    resource
        .get("meta")
        .and_then(|m| m.get("profile"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Layer `profile` onto the set of `resource`. A resource profile of
/// another type (a Practitioner profile claimed by a Patient) is not
/// layered: the HL7 validator rejects the claim, and the cooperative set
/// would otherwise judge the Patient by Practitioner's elements — every key
/// the two share passes, so the wrong profile "conformed".
fn add_profile(
    ctx: &mut WalkCtx<'_>,
    set: &mut SchemaSet,
    profile: &str,
    resource: Option<&Value>,
    policy: UnknownProfilePolicy,
    requested: bool,
) {
    if let Some(schema) = ctx.resolver.resolve(profile) {
        let actual = resource
            .and_then(|r| r.get("resourceType"))
            .and_then(Value::as_str);
        if let (Some(actual), Some(expected)) = (actual, schema.type_.as_deref())
            && crate::editor::is_resource(&schema)
            && actual != expected
            && !matches!(expected, "Resource" | "DomainResource")
        {
            ctx.error(
                ErrorKind::Type,
                errors::msg_profile_wrong_type(expected, actual, profile),
            );
            return;
        }
        add_schemas_to_set(ctx, set, schema, profile);
        return;
    }
    // A profile the caller asked to validate against (`$validate?profile=`)
    // that cannot be found means the requested validation did not happen:
    // always an error, whatever the policy for `meta.profile` claims.
    if requested {
        ctx.error(
            ErrorKind::UnknownProfile,
            errors::msg_unknown_requested_profile(profile),
        );
        return;
    }
    match policy {
        UnknownProfilePolicy::Warn => ctx.error_with_severity(
            ErrorKind::UnknownProfile,
            errors::msg_unknown_profile(profile),
            Severity::Warning,
        ),
        UnknownProfilePolicy::Error => ctx.error(
            ErrorKind::UnknownProfile,
            errors::msg_unknown_profile(profile),
        ),
        UnknownProfilePolicy::Ignore => {}
    }
}

/// Longest chain of `base`, `type` and `elementReference` hops
/// [`add_schemas_to_set`] follows from one schema.
///
/// The closure recurses once per hop, so the registry's content would
/// otherwise set the stack it needs, and a tenant profile can declare a chain
/// of any length. Chains in the core packs and published profiles are a
/// handful of hops long.
pub(crate) const MAX_SCHEMA_CHAIN_DEPTH: usize = 64;

/// Pull `schema` into `set` together with everything it references:
/// its `base` chain first (ancestors-first ordering), then its complex
/// `type` (skipped for primitive leaves), then any `elementReference`
/// target, then the schema itself.
///
/// A chain longer than [`MAX_SCHEMA_CHAIN_DEPTH`] is reported as an
/// [`ErrorKind::UnknownSchema`] error and not followed further.
pub(super) fn add_schemas_to_set(
    ctx: &mut WalkCtx<'_>,
    set: &mut SchemaSet,
    schema: Arc<FhirSchema>,
    key: &str,
) {
    add_schemas_at_depth(ctx, set, schema, key, 0);
}

fn add_schemas_at_depth(
    ctx: &mut WalkCtx<'_>,
    set: &mut SchemaSet,
    schema: Arc<FhirSchema>,
    key: &str,
    depth: usize,
) {
    if depth > MAX_SCHEMA_CHAIN_DEPTH {
        ctx.error(
            ErrorKind::UnknownSchema,
            errors::msg_schema_chain_too_deep(key, MAX_SCHEMA_CHAIN_DEPTH),
        );
        return;
    }
    let identity = Arc::as_ptr(&schema) as usize;
    if !set.seen.insert(identity) {
        return;
    }

    if let Some(base) = schema.base.clone()
        && !set.contains_key(&base)
    {
        match ctx.resolver.resolve(&base) {
            Some(base_schema) => add_schemas_at_depth(ctx, set, base_schema, &base, depth + 1),
            // A profile whose base profile is not installed (mCODE 3.0.0 on
            // US Core 5.0.1's `us-core-observation-clinical-test` when only
            // US Core 7 is there) still carries its own snapshot, which
            // states every inherited constraint: validate against that and
            // say what is missing, instead of failing the resource.
            None if schema.derivation.as_deref() == Some("constraint")
                && base.contains("://")
                && !base.starts_with("http://hl7.org/fhir/StructureDefinition/") =>
            {
                ctx.error_with_severity(
                    ErrorKind::UnknownSchema,
                    errors::msg_unknown_base_profile(
                        &base,
                        &schema.url.clone().unwrap_or_default(),
                    ),
                    Severity::Warning,
                )
            }
            None => ctx.error(ErrorKind::UnknownSchema, errors::msg_unknown_schema(&base)),
        }
    }

    if let Some(type_ref) = schema.type_.clone()
        && !schema.is_primitive()
        && !set.contains_key(&type_ref)
    {
        match ctx.resolver.resolve(&type_ref) {
            Some(type_schema) => add_schemas_at_depth(ctx, set, type_schema, &type_ref, depth + 1),
            // An unknown nested resource type is reported once, where the
            // node's resourceType is read (see `validate_node`).
            None if ctx
                .unknown_resource_paths
                .contains(&ctx.path.render_dotted()) => {}
            None => ctx.error(
                ErrorKind::UnknownSchema,
                errors::msg_unknown_schema(&type_ref),
            ),
        }
    }

    // `elementReference` pulls another element's schema into the set —
    // the mechanism behind recursive structures like Questionnaire.item.
    // Each target is followed once per set, keyed on its registry `Arc`:
    // the copy added for it is new every time, so a reference cycle is
    // ended here rather than by the identity dedup above.
    if let Some(segments) = schema.element_reference.clone() {
        let ref_key = segments.join(".");
        match resolve_element_reference(ctx.resolver, &segments) {
            Some(target) => {
                if set.followed.insert(Arc::as_ptr(&target) as usize) {
                    let stripped = Arc::new(target.without_cardinality());
                    add_schemas_at_depth(ctx, set, stripped, &ref_key, depth + 1);
                }
            }
            None => ctx.error(
                ErrorKind::UnknownSchema,
                errors::msg_unknown_schema(&ref_key),
            ),
        }
    }

    set.map.insert(key.to_string(), schema);
}

/// The canonical URL a schema-set key descends from. Layer keys are the
/// canonical (or type name) a schema was added under, element subsets
/// append `.{element}` per step: `http://x/StructureDefinition/bp.component`
/// came from `http://x/StructureDefinition/bp`. Type-name keys
/// (`Observation.component`) name no profile.
pub(super) fn key_origin(key: &str) -> Option<String> {
    if !key.contains("://") {
        return None;
    }
    let tail = key.rfind('/').map_or(0, |i| i + 1);
    let end = key[tail..].find('.').map_or(key.len(), |i| tail + i);
    Some(key[..end].to_string())
}

/// Slices with a minimum on an element the data does not have at all: the
/// slicing pass only runs over present arrays, so a profile requiring a
/// `section:code-A` slice (or an extension) said nothing about a
/// Composition without sections.
fn absent_slice_minimums(
    ctx: &mut WalkCtx<'_>,
    set: &SchemaSet,
    obj: &serde_json::Map<String, Value>,
) {
    let mut reported: HashSet<(String, String)> = HashSet::new();
    let layers: Vec<(Option<String>, Arc<FhirSchema>)> = set
        .iter()
        .map(|(name, schema)| (key_origin(name), Arc::clone(schema)))
        .collect();
    for (source, schema) in &layers {
        let mut required: Vec<(String, String, u64)> = Vec::new();
        for (key, element) in schema.elements.iter().flatten() {
            if has_key(obj, key) {
                continue;
            }
            if let Some(slicing) = &element.slicing {
                for (name, slice) in &slicing.slices {
                    if let Some(min) = slice.min.filter(|m| *m > 0) {
                        required.push((key.clone(), name.clone(), min));
                    }
                }
            }
        }
        if !has_key(obj, "extension") {
            for (name, entry) in schema.extensions.iter().flatten() {
                if let Some(min) = entry.min.filter(|m| *m > 0) {
                    required.push(("extension".to_string(), name.clone(), min));
                }
            }
        }
        for (key, name, min) in required {
            if !reported.insert((key.clone(), name.clone())) {
                continue;
            }
            ctx.path.push_key(&key);
            let element = ctx.path.render_unindexed();
            // The HL7 wording names the slice (two required slices of one
            // absent element are two issues).
            let message = errors::hl7_slice_min(&element, &name, min, 0);
            ctx.error_full(
                ErrorKind::SliceCardinality,
                message.clone(),
                Severity::Error,
                source.clone(),
                Some(message),
            );
            ctx.path.pop();
        }
    }
}

/// Navigate an element reference: `["Questionnaire", "elements", "item"]` —
/// a root schema name followed by alternating `"elements"` / element-name
/// segments.
pub(crate) fn resolve_element_reference(
    resolver: &dyn SchemaResolver,
    segments: &[String],
) -> Option<Arc<FhirSchema>> {
    let (root, rest) = segments.split_first()?;
    let mut current = resolver.resolve(root)?;
    let mut iter = rest.iter();
    while let Some(marker) = iter.next() {
        if marker != "elements" {
            return None;
        }
        let name = iter.next()?;
        let next = current.elements.as_ref()?.get(name)?.clone();
        current = next;
    }
    Some(current)
}

/// Validate one data node against a cooperative schema set.
pub(super) fn validate_node<'a>(ctx: &mut WalkCtx<'a>, set: &SchemaSet, data: &'a Value) {
    // Dynamic `Resource` resolution: an element typed `Resource` takes its
    // concrete schema from the nested `resourceType` at validation time
    // (Bundle.entry.resource, contained, Parameters.parameter.resource).
    let mut extended;
    let set = if data.is_object()
        && set
            .schemas()
            .any(|s| s.type_.as_deref() == Some(RESOURCE_TYPE_NAME))
    {
        extended = set.clone();
        match data.get("resourceType") {
            Some(Value::String(rt)) => {
                match ctx.resolver.resolve(rt) {
                    Some(schema) => add_schemas_to_set(ctx, &mut extended, schema, rt),
                    None => {
                        // Not a resource of this FHIR version (an R4B
                        // SubscriptionStatus in an R4 Bundle): the HL7
                        // validator reports it once and does not look
                        // inside, so neither is every member reported as
                        // unknown.
                        let message = format!(
                            "Contained resource does not appear to be a FHIR resource (unknown name '{rt}')"
                        );
                        let here = ctx.path.render_dotted();
                        // A type profile of the element may have tried the
                        // type already ("could not resolve schema"): one
                        // report.
                        let unresolved = errors::msg_unknown_schema(rt);
                        ctx.errors.retain(|e| {
                            !(e.kind == ErrorKind::UnknownSchema
                                && e.path == here
                                && e.message == unresolved)
                        });
                        ctx.error(ErrorKind::ResourceRule, message);
                        ctx.unknown_resource_paths.insert(here);
                        return;
                    }
                }
                // A nested resource (Bundle entry, contained, Parameters
                // part) is held to the profiles it claims, as the root
                // resource is: a TW Core Patient POSTed inside a transaction
                // must meet TW Core.
                add_meta_profiles(ctx, &mut extended, data);
            }
            // Not a string: the base `Resource` layer reports the type.
            Some(_) => {}
            // An inline resource has to say what it is. Without the type
            // there is no schema to check it against, and the typed model
            // cannot load the resource that holds it (upstream v0.2.11). The
            // static layers (e.g. the base `Resource` schema) still apply.
            None => ctx.error(ErrorKind::Required, errors::msg_required("resourceType")),
        }
        &extended
    } else {
        set
    };

    eval_validators(ctx, set, data);
    super::references::check_reference(ctx, set, data);

    let Some(obj) = data.as_object() else {
        return;
    };

    if set
        .schemas()
        .any(|s| s.url.as_deref() == Some("http://hl7.org/fhir/StructureDefinition/Attachment"))
    {
        let max_size = set.schemas().filter_map(|s| s.max_size).min();
        super::attachment::check_attachment(ctx, obj, max_size);
    }

    // FHIR JSON has no empty objects: an element is present only with a
    // value or children (ele-1). The typed FHIRPath model drops `{}` before
    // ele-1 can see it, so the walk reports it.
    if obj.is_empty() {
        ctx.error(ErrorKind::EmptyObject, errors::msg_empty_object());
        return;
    }

    let is_resource = obj.get("resourceType").is_some_and(Value::is_string);
    let is_bundle = obj.get("resourceType").and_then(Value::as_str) == Some("Bundle");
    if is_resource {
        ctx.contained.push(contained_types(obj));
        ctx.resources.push(data);
        let rt = obj
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or_default();
        ctx.resource_roots.push((ctx.path.depth(), rt.to_string()));
        if is_bundle {
            let entries = super::bundle::entries(data).into_iter().map(|(_, e)| e);
            ctx.bundles.push(Rc::new(entries.collect()));
        }
        check_resource_id(ctx, set, obj);
        check_resource_level_rules(ctx, obj);
    }

    // Choice branches seen on this node, keyed by choice group, in first-
    // encounter order.
    let mut multi_choice: IndexMap<String, Vec<String>> = IndexMap::new();

    for (key, value) in obj {
        ctx.path.push_key(key);
        // `_foo` sidecars carry the Element part (id/extension) of a
        // primitive `foo` — they pair with the base element rather than
        // resolving as elements themselves.
        if let Some(base_key) = key.strip_prefix('_')
            && !base_key.is_empty()
        {
            handle_sidecar(ctx, set, key, base_key, value, obj.get(base_key));
        } else {
            let sidecar = obj.get(&format!("_{key}"));
            eval_element(ctx, set, &mut multi_choice, key, value, sidecar);
        }
        ctx.path.pop();
    }

    absent_slice_minimums(ctx, set, obj);

    // postValidate: more than one branch of the same choice group present.
    for (group, branches) in &multi_choice {
        if branches.len() > 1 {
            ctx.path.push_key(group);
            ctx.error(ErrorKind::Choice, errors::msg_choice(group, branches));
            ctx.path.pop();
        }
    }

    if is_resource {
        ctx.contained.pop();
        ctx.resources.pop();
        ctx.resource_roots.pop();
        if is_bundle {
            ctx.bundles.pop();
        }
    }
}

/// `Resource.id` is an `id` (`[A-Za-z0-9\-\.]{1,64}`), but R4 declares it
/// as `System.String` with a `string` fhir-type, so the packs type it
/// `string` and its pattern never ran. Checked here for every resource
/// (root, contained, Bundle entries), as the HL7 validator does. Versions
/// whose packs already type it `id` (R4B on) check it through the `id`
/// pattern and are skipped here.
fn check_resource_id(ctx: &mut WalkCtx<'_>, set: &SchemaSet, obj: &serde_json::Map<String, Value>) {
    let Some(id) = obj.get("id").and_then(Value::as_str) else {
        return;
    };
    let typed_id = set.schemas().any(|s| {
        s.elements
            .as_ref()
            .and_then(|els| els.get("id"))
            .is_some_and(|el| el.type_.as_deref() == Some("id"))
    });
    if typed_id {
        return;
    }
    let valid = (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    if !valid {
        ctx.path.push_key("id");
        ctx.error(ErrorKind::PrimitiveValue, errors::msg_resource_id(id));
        ctx.path.pop();
    }
}

/// `(id, resourceType)` of a resource's `contained` entries.
/// Rules on a resource object the element schemas cannot express (HL7
/// validator): `Resource.id` carries no extensions, and contained
/// resources have distinct ids.
fn check_resource_level_rules(ctx: &mut WalkCtx<'_>, obj: &serde_json::Map<String, Value>) {
    if let Some(urls) = obj
        .get("_id")
        .and_then(|s| s.get("extension"))
        .and_then(Value::as_array)
    {
        let urls: Vec<&str> = urls
            .iter()
            .filter_map(|e| e.get("url").and_then(Value::as_str))
            .collect();
        ctx.path.push_key("id");
        ctx.error(
            ErrorKind::Excluded,
            format!(
                "Extensions are not allowed on Resource.id ('{}')",
                urls.join("', '")
            ),
        );
        ctx.path.pop();
    }
    if let Some(contained) = obj.get("contained").and_then(Value::as_array) {
        let mut seen = HashSet::new();
        for (index, item) in contained.iter().enumerate() {
            if let Some(id) = item.get("id").and_then(Value::as_str)
                && !seen.insert(id)
            {
                ctx.path.push_key("contained");
                ctx.path.push_index(index);
                ctx.error(
                    ErrorKind::DuplicateId,
                    format!("Duplicate ID for contained resource: {id}"),
                );
                ctx.path.pop();
                ctx.path.pop();
            }
        }
    }
}

fn contained_types(resource: &serde_json::Map<String, Value>) -> Vec<(String, String)> {
    resource
        .get("contained")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|c| {
                    Some((
                        c.get("id")?.as_str()?.to_string(),
                        c.get("resourceType")?.as_str()?.to_string(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Run every keyword validator of every schema in the set against the node.
fn eval_validators(ctx: &mut WalkCtx<'_>, set: &SchemaSet, data: &Value) {
    // Clone the Arcs up front: keyword validators need `&mut ctx` while the
    // set is borrowed, and Arc clones are cheap.
    let keyed: Vec<(String, Arc<FhirSchema>)> = set
        .iter()
        .map(|(k, s)| (k.to_string(), Arc::clone(s)))
        .collect();
    let schemas: Vec<Arc<FhirSchema>> = keyed.iter().map(|(_, s)| Arc::clone(s)).collect();
    let primitive_set = schemas.iter().any(|s| s.is_primitive());
    for (schema_key, schema) in &keyed {
        if schema.is_primitive() {
            super::primitives::validate_primitive(ctx, schema, data);
        }
        if let Some(fixed) = &schema.fixed
            && data != fixed
        {
            if fixed.is_object() && data.is_object() && knows_hl7_extensions(ctx.resolver) {
                // As the HL7 validator reports a fixed complex value: per
                // child that differs, is missing, or is extra.
                fixed_value_diffs(ctx, fixed, data);
            } else {
                ctx.error(ErrorKind::FixedValue, errors::msg_fixed_value(fixed, data));
            }
        }
        if let Some(pattern) = &schema.pattern
            && !is_partial_match(data, pattern)
        {
            ctx.error(
                ErrorKind::PatternValue,
                errors::msg_pattern_value(pattern, data),
            );
        }
        if let Some(text) = data.as_str() {
            let length = text.chars().count() as u64;
            if let Some(max) = schema.max_length
                && length > max
            {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    format!("value is longer than permitted maximum length of {max}"),
                );
            }
            if let Some(min) = schema.min_length
                && length < min
            {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    format!("Value '{text}' is shorter than permitted minimum length of {min}"),
                );
            }
        }
        for (bound, below) in [(&schema.min_value, true), (&schema.max_value, false)] {
            let Some(bound) = bound else { continue };
            if data.is_string() && bound.is_object() {
                // A Duration bound on a date/time: relative to now.
                if let Some(message) = super::bounds::duration_violation(data, bound, below) {
                    ctx.error(ErrorKind::PrimitiveValue, message);
                }
                continue;
            }
            let ordering = super::bounds::compare(data, bound);
            let violated = match ordering {
                Some(std::cmp::Ordering::Less) => below,
                Some(std::cmp::Ordering::Greater) => !below,
                _ => false,
            };
            if violated {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    super::bounds::message(data, bound, below),
                );
            }
        }
        if let Some(constraints) = &schema.constraints {
            let path = ctx.path.render_dotted();
            // A resource definition's own root invariants (vs a profile's
            // invariant on an element that holds a resource).
            let own_resource = schema.kind.as_deref() == Some("resource");
            for (id, c) in constraints {
                ctx.deferred.push(Deferred::Constraint {
                    path: path.clone(),
                    id: id.clone(),
                    expression: c.expression.clone(),
                    human: c.human.clone(),
                    severity: c.severity.clone(),
                    own_resource,
                });
            }
        }
        if !data.is_object() && primitive_set {
            // Keywords on a primitive's children describe its sidecar.
            validate_primitive_children(ctx, schema);
        } else {
            if let Some(required) = &schema.required {
                validate_required(ctx, set, required, data);
            }
            if let Some(excluded) = &schema.excluded {
                validate_excluded(ctx, set, excluded, data);
            }
        }
        // A binding on a multi-type `value[x]` (the vital signs profiles bind
        // Quantity|CodeableConcept|... to their unit value set) is judged on
        // the coded branches only, as the HL7 validator does; a
        // Quantity-only element still binds its units.
        // Judged on the element definition that states the binding: its
        // own layer's declarer (`<layer>.value` beside `<layer>.valueQuantity`)
        // tells whether it allows several types; a profile narrowing value[x]
        // to Quantity binds its units.
        let own_declarer = schema.choice_of.as_ref().and_then(|group| {
            let (layer, _) = schema_key.rsplit_once('.')?;
            let wanted = format!("{layer}.{group}");
            keyed.iter().find(|(k, _)| *k == wanted).map(|(_, d)| d)
        });
        let multi_type_quantity = schema.type_.as_deref() == Some("Quantity")
            && schema.choice_of.is_some()
            && match own_declarer {
                Some(d) => d.choices.as_ref().is_some_and(|c| c.len() > 1),
                None => schemas
                    .iter()
                    .any(|s| s.choices.as_ref().is_some_and(|c| c.len() > 1)),
            };
        if let Some(binding) = schema.binding.as_ref().filter(|_| !multi_type_quantity) {
            let path = ctx.path.render_dotted();
            if ctx.deferred_bindings.insert((
                path.clone(),
                binding.value_set.clone(),
                binding.strength.clone(),
            )) {
                ctx.deferred.push(Deferred::Binding {
                    path,
                    binding: binding.clone(),
                    value: data.clone(),
                    type_hint: schema.type_.clone(),
                });
            }
        }
        // `elements` on a primitive element (a profile constraining
        // `code.extension`, like TW Core's identifier-suffix on
        // `identifier.type.coding.code`) describe its `_code` sidecar, not
        // the JSON value: a string there is not a wrong container.
        if schema.elements.is_some() && !data.is_object() && !primitive_set {
            ctx.error(
                ErrorKind::Type,
                errors::msg_expected_object_comma(errors::json_type_name(data)),
            );
        }
        if let Some(choices) = &schema.choices {
            // Runs when a choice-group declarer joins a branch element's
            // set; the branch key is the last named path segment.
            // An empty list comes from a `foo[x]` element that constrains
            // without narrowing the types: no restriction.
            if let Some(branch) = ctx.path.last_key().map(str::to_string)
                && !choices.is_empty()
                && !choices.contains(&branch)
            {
                let branch = branch.as_str();
                let rendered = ctx.path.render_dotted();
                let mut parts = rendered.rsplit('.');
                let (_, index, holder) = (parts.next(), parts.next(), parts.next());
                let on_extension = branch.starts_with("value")
                    && index.is_some_and(|i| i.parse::<usize>().is_ok())
                    && matches!(holder, Some("extension" | "modifierExtension"));
                if on_extension
                    && knows_hl7_extensions(ctx.resolver)
                    && let Some(url) = ctx.extension_urls.last().cloned()
                {
                    // In the HL7 validator's wording, on the extension.
                    let allowed: Vec<String> =
                        choices.iter().map(|c| extension_value_type(c)).collect();
                    let message = format!(
                        "The Extension '{url}' definition allows for the types [{}] but found type {}",
                        allowed.join(", "),
                        extension_value_type(branch)
                    );
                    let key = branch.to_string();
                    ctx.path.pop();
                    ctx.error(ErrorKind::ChoiceExcluded, message);
                    ctx.path.push_key(&key);
                } else {
                    let message = errors::msg_choice_excluded(branch);
                    ctx.error(ErrorKind::ChoiceExcluded, message);
                }
            }
        }
    }
}

/// `required` / `excluded` on a primitive element (`display.extension`
/// min 1 in a profile) judged against its `_foo` sidecar: the primitive's
/// id and extensions live there in JSON.
fn validate_primitive_children(ctx: &mut WalkCtx<'_>, schema: &FhirSchema) {
    let sidecar = ctx.primitive_sidecar.and_then(Value::as_object);
    for key in schema.required.iter().flatten() {
        if !sidecar.is_some_and(|s| s.contains_key(key)) {
            ctx.path.push_key(key);
            ctx.error(ErrorKind::Required, errors::msg_required(key));
            ctx.path.pop();
        }
    }
    for key in schema.excluded.iter().flatten() {
        if sidecar.is_some_and(|s| s.contains_key(key)) {
            ctx.path.push_key(key);
            ctx.error(ErrorKind::Excluded, errors::msg_excluded(key));
            ctx.path.pop();
        }
    }
}

fn validate_required(ctx: &mut WalkCtx<'_>, set: &SchemaSet, required: &[String], data: &Value) {
    let Some(obj) = data.as_object() else {
        ctx.error(
            ErrorKind::Type,
            errors::msg_expected_object_no_comma(errors::json_type_name(data)),
        );
        return;
    };
    for key in required {
        ctx.path.push_key(key);
        if !has_key(obj, key) && !choice_branch_satisfies(set, key, obj) {
            ctx.error(ErrorKind::Required, errors::msg_required(key));
        }
        ctx.path.pop();
    }
}

/// Helios extension: a required key that is a choice group (`foo` for
/// `foo[x]`) is satisfied by any declared branch (`fooBoolean`, ...) being
/// present. The converter maps `min >= 1` on `foo[x]` to `required: ["foo"]`,
/// and the literal key never appears in data. No upstream fixture combines
/// `required` with choices, so conformance is unaffected.
fn choice_branch_satisfies(
    set: &SchemaSet,
    key: &str,
    obj: &serde_json::Map<String, Value>,
) -> bool {
    set.schemas().any(|schema| {
        schema
            .elements
            .as_ref()
            .and_then(|els| els.get(key))
            .and_then(|el| el.choices.as_ref())
            .is_some_and(|branches| branches.iter().any(|b| has_key(obj, b)))
    })
}

/// A primitive is present when its value or only its `_key` sidecar is:
/// `{"_valueString": {"extension": [...]}}` is a value[x] carried entirely
/// by extensions (data-absent-reason, translations), which FHIR allows.
fn has_key(obj: &serde_json::Map<String, Value>, key: &str) -> bool {
    obj.contains_key(key) || obj.contains_key(&format!("_{key}"))
}

fn validate_excluded(ctx: &mut WalkCtx<'_>, set: &SchemaSet, excluded: &[String], data: &Value) {
    let Some(obj) = data.as_object() else {
        ctx.error(
            ErrorKind::Type,
            errors::msg_expected_object_no_comma(errors::json_type_name(data)),
        );
        return;
    };
    if let Some(url) = obj.get("url").and_then(Value::as_str)
        && knows_hl7_extensions(ctx.resolver)
        && let Some(found) = excluded
            .iter()
            .find(|k| k.len() > 5 && k.starts_with("value") && obj.contains_key(k.as_str()))
    {
        // An extension's value of a type its definition does not allow,
        // in the HL7 validator's wording.
        let all_excluded: HashSet<&str> = set
            .schemas()
            .filter_map(|s| s.excluded.as_ref())
            .flatten()
            .map(String::as_str)
            .collect();
        let mut allowed: Vec<String> = Vec::new();
        for schema in set.schemas() {
            let choices = schema
                .elements
                .as_ref()
                .and_then(|e| e.get("value"))
                .and_then(|v| v.choices.as_ref());
            for c in choices.into_iter().flatten() {
                let name = extension_value_type(c);
                if !all_excluded.contains(c.as_str()) && !allowed.contains(&name) {
                    allowed.push(name);
                }
            }
        }
        if !allowed.is_empty() {
            ctx.error(
                ErrorKind::Excluded,
                format!(
                    "The Extension '{url}' definition allows for the types [{}] but found type {}",
                    allowed.join(", "),
                    extension_value_type(found)
                ),
            );
            return;
        }
    }
    for key in excluded {
        ctx.path.push_key(key);
        if obj.contains_key(key) {
            ctx.error(ErrorKind::Excluded, errors::msg_excluded(key));
        }
        ctx.path.pop();
    }
}

/// The FHIR type of a `value[x]` branch key (`valueUri` → `uri`,
/// `valueCodeableConcept` → `CodeableConcept`).
fn extension_value_type(key: &str) -> String {
    const PRIMITIVES: &[&str] = &[
        "base64Binary",
        "boolean",
        "canonical",
        "code",
        "date",
        "dateTime",
        "decimal",
        "id",
        "instant",
        "integer",
        "integer64",
        "markdown",
        "oid",
        "positiveInt",
        "string",
        "time",
        "unsignedInt",
        "uri",
        "url",
        "uuid",
    ];
    let rest = key.strip_prefix("value").unwrap_or(key);
    let mut lower = rest.to_string();
    if let Some(first) = lower.get(..1) {
        lower.replace_range(..1, &first.to_ascii_lowercase());
    }
    if PRIMITIVES.contains(&lower.as_str()) {
        lower
    } else {
        rest.to_string()
    }
}

/// Validate one data key against the element schemas collected from every
/// layer of the set.
fn eval_element<'a>(
    ctx: &mut WalkCtx<'a>,
    set: &SchemaSet,
    multi_choice: &mut IndexMap<String, Vec<String>>,
    key: &str,
    value: &'a Value,
    sidecar: Option<&'a Value>,
) {
    let mut elset = SchemaSet::new();
    collect_schemas_for_element(ctx, set, &mut elset, multi_choice, key);

    if elset.is_empty() {
        ctx.error(ErrorKind::UnknownElement, errors::msg_unknown_element(key));
        return;
    }

    // Array-ness is cooperative: an element is an array if ANY layer says so.
    let expect_array = elset.schemas().any(|s| s.array == Some(true));
    match (expect_array, value.is_array()) {
        (true, false) => ctx.error(ErrorKind::NotArray, errors::msg_not_array(key)),
        (false, true) => ctx.error(ErrorKind::NotSingular, errors::msg_not_singular(key)),
        _ => {}
    }
    // The walk continues after a shape mismatch, mirroring the reference
    // validator (the mismatched value still validates against the set).

    if let Some(items) = value.as_array() {
        if items.is_empty() {
            ctx.error(
                ErrorKind::EmptyObject,
                "Array cannot be empty - the property should not be present if it has no values"
                    .to_string(),
            );
        }
        // A known extension used outside its declared context draws a
        // warning (#615). Runs for every item, sliced or not — placement is
        // orthogonal to slicing.
        if ctx.check_extension_context && (key == "extension" || key == "modifierExtension") {
            check_extension_context(ctx, set, items);
        }

        // Whole-collection keywords, per schema: min then max.
        let schemas: Vec<(Option<String>, Arc<FhirSchema>)> = elset
            .iter()
            .map(|(key, schema)| (key_origin(key), Arc::clone(schema)))
            .collect();
        let element = ctx.path.render_unindexed();
        for (source, schema) in &schemas {
            if let Some(min) = schema.min
                && (items.len() as u64) < min
            {
                ctx.error_full(
                    ErrorKind::Min,
                    errors::msg_min(min, items.len()),
                    Severity::Error,
                    source.clone(),
                    Some(errors::hl7_min(&element, min, items.len())),
                );
            }
            if let Some(max) = schema.max
                && (items.len() as u64) > max
            {
                ctx.error_full(
                    ErrorKind::Max,
                    errors::msg_max(max, items.len()),
                    Severity::Error,
                    source.clone(),
                    Some(errors::hl7_max(&element, max, items.len())),
                );
            }
        }

        // Slicing (mark/sweep). Items validated cooperatively with their
        // matched slice schemas are consumed — the plain per-item pass below
        // skips them so base-set errors are not emitted twice.
        let consumed = super::slicing::validate_slices(ctx, &elset, items);
        let is_extension_array = key == "extension" || key == "modifierExtension";

        let profiles = type_profiles(&elset);
        for (index, item) in items.iter().enumerate() {
            if consumed.contains(&index) {
                continue;
            }
            ctx.path.push_index(index);
            if is_extension_array {
                validate_extension_item(ctx, &elset, item, key == "modifierExtension");
            } else {
                let outer = ctx.primitive_sidecar.take();
                ctx.primitive_sidecar = sidecar
                    .and_then(Value::as_array)
                    .and_then(|s| s.get(index))
                    .filter(|s| !s.is_null());
                let item_set = with_type_profiles(ctx, &elset, &profiles, item);
                validate_node(ctx, &item_set, item);
                ctx.primitive_sidecar = outer;
            }
            ctx.path.pop();
        }
    } else {
        let outer = ctx.primitive_sidecar.take();
        ctx.primitive_sidecar = sidecar.filter(|s| s.is_object());
        let profiles = type_profiles(&elset);
        let value_set = with_type_profiles(ctx, &elset, &profiles, value);
        validate_node(ctx, &value_set, value);
        ctx.primitive_sidecar = outer;
    }
}

/// Differences of a complex value from its fixed value, one issue per
/// child (HL7 validator wording).
fn fixed_value_diffs(ctx: &mut WalkCtx<'_>, fixed: &Value, data: &Value) {
    let (Some(f), Some(d)) = (fixed.as_object(), data.as_object()) else {
        if fixed != data {
            ctx.error(
                ErrorKind::FixedValue,
                format!(
                    "Value is '{}' but is fixed to '{}' in the profile",
                    show(data),
                    show(fixed)
                ),
            );
        }
        return;
    };
    fn show(v: &Value) -> String {
        v.as_str()
            .map(str::to_string)
            .unwrap_or_else(|| v.to_string())
    }
    for (key, fv) in f {
        ctx.path.push_key(key);
        match d.get(key) {
            None => ctx.error(
                ErrorKind::FixedValue,
                format!("Missing element '{key}' - required by fixed value assigned in profile"),
            ),
            Some(dv) => match (fv, dv) {
                (Value::Array(fa), Value::Array(da)) if fa.len() == da.len() => {
                    for (i, (fi, di)) in fa.iter().zip(da).enumerate() {
                        ctx.path.push_index(i);
                        fixed_value_diffs(ctx, fi, di);
                        ctx.path.pop();
                    }
                }
                _ if fv.is_object() && dv.is_object() => fixed_value_diffs(ctx, fv, dv),
                _ if fv != dv => ctx.error(
                    ErrorKind::FixedValue,
                    format!(
                        "Value is '{}' but is fixed to '{}' in the profile",
                        show(dv),
                        show(fv)
                    ),
                ),
                _ => {}
            },
        }
        ctx.path.pop();
    }
    for key in d
        .keys()
        .filter(|k| !f.contains_key(*k) && !k.starts_with('_'))
    {
        ctx.path.push_key(key);
        ctx.error(
            ErrorKind::FixedValue,
            format!(
                "The element {key} is present in the instance but not allowed in the applicable fixed value specified in profile"
            ),
        );
        ctx.path.pop();
    }
}

/// The `type.profile` canonicals the element's layers declare.
fn type_profiles(elset: &SchemaSet) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for schema in elset.schemas() {
        for p in schema.type_profiles.iter().flatten() {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
    }
    out
}

/// `elset` for one value of an element with `type.profile`s. One profile
/// joins the value's set (its rules report as usual); with several, the
/// value must conform to at least one ("Unable to find a match for the
/// specified profile among choices"). A resource profile only applies to a
/// resource of its type ("The type 'Patient' is not valid - must be
/// DocumentManifest"). Unresolvable profiles are not judged.
fn with_type_profiles<'a>(
    ctx: &mut WalkCtx<'a>,
    elset: &SchemaSet,
    profiles: &[String],
    value: &'a Value,
) -> SchemaSet {
    if profiles.is_empty() || !value.is_object() {
        return elset.clone();
    }
    let mut resolved: Vec<(String, Arc<FhirSchema>)> = profiles
        .iter()
        .filter_map(|p| ctx.resolver.resolve(p).map(|s| (p.clone(), s)))
        .collect();
    if resolved.is_empty() {
        return elset.clone();
    }
    // A slot listing several resource types with their own profiles: only
    // the profiles of the resource's own type are candidates.
    if let Some(rt) = value.get("resourceType").and_then(Value::as_str)
        && resolved.iter().any(|(_, s)| s.type_.as_deref() == Some(rt))
    {
        resolved.retain(|(_, s)| s.type_.as_deref() == Some(rt));
    }
    if let Some(rt) = value.get("resourceType").and_then(Value::as_str) {
        let types: Vec<String> = resolved
            .iter()
            .filter_map(|(_, s)| s.type_.clone())
            .collect();
        if !types.is_empty() && !types.iter().any(|t| t == rt) {
            ctx.error(
                ErrorKind::ReferenceInvalid,
                format!(
                    "The type '{rt}' is not valid - must be {}",
                    types.join(" or ")
                ),
            );
            return elset.clone();
        }
    }
    if let [(url, schema)] = resolved.as_slice() {
        let mut set = elset.clone();
        add_schemas_to_set(ctx, &mut set, Arc::clone(schema), url);
        return set;
    }
    // With a FHIRPath engine at hand the candidates' invariants count too
    // (the HL7 validator evaluates them when choosing).
    let here = ctx.path.render_dotted();
    let root_type = value
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let rebase = |p: &str| {
        let rest = p.strip_prefix(root_type.as_str()).unwrap_or(p);
        let rest = rest.trim_start_matches('.');
        if rest.is_empty() {
            here.clone()
        } else {
            format!("{here}.{rest}")
        }
    };
    let invariant_failures = |ctx: &WalkCtx<'a>, url: &str| -> Vec<ValidationError> {
        let (Some(check), Some(root)) = (ctx.invariants, ctx.resources.first()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for d in ctx.nested_outcome(value, url).deferred {
            if let Deferred::Constraint {
                path,
                id,
                expression,
                human,
                severity,
                ..
            } = d
                && matches!(severity.as_deref(), None | Some("error"))
            {
                let at = rebase(&path);
                if !check(root, &at, &id, &expression) {
                    out.push(ValidationError::new(
                        ErrorKind::FhirpathConstraint,
                        at,
                        super::messages::fhirpath_constraint(&id, human.as_deref()),
                    ));
                }
            }
        }
        out
    };
    let passing: Vec<&(String, Arc<FhirSchema>)> = resolved
        .iter()
        .filter(|(url, _)| ctx.conforms_to(value, url) && invariant_failures(ctx, url).is_empty())
        .collect();
    if passing.len() == 1 && ctx.invariants.is_some() {
        let (url, schema) = passing[0];
        let mut set = elset.clone();
        add_schemas_to_set(ctx, &mut set, Arc::clone(schema), url);
        return set;
    }
    if passing.is_empty() {
        let names: Vec<&str> = resolved.iter().map(|(u, _)| u.as_str()).collect();
        ctx.error(
            ErrorKind::SliceUnmatched,
            format!(
                "Unable to find a match for the specified profile among choices: {}",
                names.join(", ")
            ),
        );
        // and, as the HL7 validator lists them, why each candidate failed
        // The same invariant failure from several candidates is listed once
        // (other failures name their own profile, so stay per candidate).
        let mut listed: HashSet<(String, String, Option<String>)> = HashSet::new();
        for (url, _) in &resolved {
            let mut failures: Vec<ValidationError> = ctx
                .nested_outcome(value, url)
                .errors
                .into_iter()
                .map(|mut e| {
                    e.path = rebase(&e.path);
                    e
                })
                .collect();
            failures.extend(invariant_failures(ctx, url));
            for e in failures {
                let origin = (e.kind != ErrorKind::FhirpathConstraint)
                    .then(|| e.source.clone().unwrap_or_else(|| url.clone()));
                if e.severity != Severity::Error
                    || !listed.insert((e.path.clone(), e.message.clone(), origin))
                {
                    continue;
                }
                let path = e.path.clone();
                let mut issue = e;
                issue.message = format!("{} (validating against {url})", issue.message);
                issue.hl7_message = issue
                    .hl7_message
                    .map(|m| format!("{m} (validating against {url})"));
                issue.path = path;
                ctx.errors.push(issue);
            }
        }
    }
    elset.clone()
}

/// Validate an extension no profile slice claimed. An extension whose `url`
/// resolves to a known extension definition is held to that definition
/// (value type, sub-extensions, cardinalities), as the HL7 validator does;
/// before, only extensions a profile declared were checked, so
/// `patient-birthPlace` carrying a `valueString` instead of an Address
/// passed. An unknown url stays allowed on `extension`, but a modifier
/// extension changes the meaning of its element, so one nobody can look up
/// is an error (FHIR: unknown modifier extensions SHALL NOT be ignored).
fn validate_extension_item<'a>(
    ctx: &mut WalkCtx<'a>,
    elset: &SchemaSet,
    item: &'a Value,
    modifier: bool,
) {
    // A sub-extension of a complex extension names itself with a relative
    // url (`species`); anything else needs an absolute one.
    let keys = ctx.path.keys_from(0);
    let nested =
        keys.len() >= 2 && matches!(keys[keys.len() - 2], "extension" | "modifierExtension");
    match item.get("url").and_then(Value::as_str) {
        None | Some("") if item.is_object() => ctx.error(
            ErrorKind::Required,
            "Extension.url is required in order to identify, use and validate the extension"
                .to_string(),
        ),
        // (Judged with the FHIR packs only: FHIR Schema fixtures name
        // extensions by bare keys.)
        Some(u)
            if !nested
                && !u.is_empty()
                && !u.contains(':')
                && knows_hl7_extensions(ctx.resolver) =>
        {
            ctx.error(
                ErrorKind::PrimitiveValue,
                "Extension.url must be an absolute URL".to_string(),
            )
        }
        // A canonical version in the url (`…/patient-congregation|4.0.0`):
        // the definition is found without it, but the url is wrong.
        Some(u) if u.contains('|') && u.contains("://") && knows_hl7_extensions(ctx.resolver) => {
            ctx.error(
                ErrorKind::PrimitiveValue,
                "The extension URL must not contain a version".to_string(),
            )
        }
        _ => {}
    }
    let url = item
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| u.contains("://") || u.starts_with("urn:"));
    let Some(url) = url else {
        validate_node(ctx, elset, item);
        return;
    };
    ctx.extension_urls.push(url.to_string());
    validate_known_extension(ctx, elset, item, url, modifier);
    ctx.extension_urls.pop();
}

/// [`validate_extension_item`] for an item with an absolute url.
fn validate_known_extension<'a>(
    ctx: &mut WalkCtx<'a>,
    elset: &SchemaSet,
    item: &'a Value,
    url: &str,
    modifier: bool,
) {
    match ctx.resolver.resolve(url) {
        Some(definition) if definition.kind.as_deref() == Some(crate::schema::kind::EXTENSION) => {
            // A complex extension defines its sub-extensions; a relative
            // sub-extension url it does not define is an error.
            let defined = sub_extension_urls(&definition);
            if !defined.is_empty()
                && let Some(subs) = item.get("extension").and_then(Value::as_array)
            {
                for (index, sub) in subs.iter().enumerate() {
                    let Some(sub_url) = sub.get("url").and_then(Value::as_str) else {
                        continue;
                    };
                    if sub_url.is_empty() || sub_url.contains(':') || defined.contains(sub_url) {
                        continue;
                    }
                    ctx.path.push_key("extension");
                    ctx.path.push_index(index);
                    ctx.error(
                        ErrorKind::UnknownExtension,
                        format!(
                            "Sub-extension url '{sub_url}' is not defined by the Extension {url}"
                        ),
                    );
                    ctx.path.pop();
                    ctx.path.pop();
                }
            }
            let mut extended = elset.clone();
            add_schemas_to_set(ctx, &mut extended, definition, url);
            validate_node(ctx, &extended, item);
        }
        Some(_) => validate_node(ctx, elset, item),
        None => {
            if modifier {
                ctx.error(
                    ErrorKind::UnknownSchema,
                    errors::msg_unknown_modifier_extension(url),
                );
            } else if ctx.unknown_extensions == UnknownExtensionPolicy::Error {
                if !may_be_unknown(url) {
                    ctx.error(
                        ErrorKind::UnknownExtension,
                        errors::msg_unknown_extension(url),
                    );
                }
            } else if is_hl7_namespace(url)
                && !is_cross_version_extension(url)
                && knows_hl7_extensions(ctx.resolver)
            {
                // HL7 publishes every extension it defines; a url in its
                // namespace that resolves to nothing is a typo or an
                // uninstalled package (the HL7 validator rejects it). Other
                // namespaces stay allowed silently: FHIR permits extensions
                // the receiver does not know.
                ctx.error_with_severity(
                    ErrorKind::UnknownExtension,
                    errors::msg_unknown_extension(url),
                    Severity::Warning,
                );
            }
            validate_node(ctx, elset, item);
        }
    }
}

/// Extension urls in HL7's own namespaces, which HL7 publishes definitions
/// for.
/// The relative urls of the sub-extensions a complex extension definition
/// declares: `extensions` sugar entries, and slices of `extension` matched
/// by a `{url: ...}` pattern.
fn sub_extension_urls(definition: &FhirSchema) -> HashSet<&str> {
    let mut urls: HashSet<&str> = definition
        .extensions
        .iter()
        .flatten()
        .filter_map(|(_, e)| e.url.as_deref())
        .map(|u| u.split('|').next().unwrap_or(u))
        .collect();
    let slices = definition
        .elements
        .as_ref()
        .and_then(|els| els.get("extension"))
        .and_then(|el| el.slicing.as_ref());
    for slice in slices.iter().flat_map(|s| s.slices.values()) {
        if let Some(url) = slice
            .match_
            .as_ref()
            .and_then(|m| m.value.as_ref())
            .and_then(|v| v.get("url"))
            .and_then(Value::as_str)
        {
            urls.insert(url);
        }
    }
    urls
}

/// Extension urls the HL7 validator accepts without a definition
/// (`isKnownExtension`): example domains, DICOM (`nema.org`), HL7 tooling
/// extensions, and cross-version extensions.
fn may_be_unknown(url: &str) -> bool {
    url.contains("example.org")
        || url.contains("acme.com")
        || url.contains("nema.org")
        || url.starts_with("http://hl7.org/fhir/tools/StructureDefinition/")
        || is_cross_version_extension(url)
}

/// A cross-version extension (`http://hl7.org/fhir/5.0/StructureDefinition/
/// extension-Questionnaire.item.answerConstraint`): HL7 defines one for every
/// element of every FHIR version, implicitly — the HL7 validator generates
/// them on demand rather than loading definitions — so no definition being
/// installed says nothing about the url.
fn is_cross_version_extension(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://hl7.org/fhir/") else {
        return false;
    };
    let Some((version, tail)) = rest.split_once('/') else {
        return false;
    };
    !version.is_empty()
        && version.chars().all(|c| c.is_ascii_digit() || c == '.')
        && version.contains('.')
        && tail.starts_with("StructureDefinition/extension-")
}

fn is_hl7_namespace(url: &str) -> bool {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .unwrap_or(url);
    let host = rest.split('/').next().unwrap_or_default();
    host == "hl7.org" || host.ends_with(".hl7.org") || host == "fhir.org"
}

/// Whether HL7's extension definitions are loaded at all. R4/R4B ship them
/// in the core packs; from R5 on they live in `hl7.fhir.uv.extensions`,
/// and without that package every HL7 extension would look unknown.
pub(super) fn knows_hl7_extensions(resolver: &dyn SchemaResolver) -> bool {
    resolver
        .resolve("http://hl7.org/fhir/StructureDefinition/data-absent-reason")
        .is_some()
}

/// Canonical (conformance) resource types. HL7's publisher places
/// `structuredefinition-*` metadata extensions on their roots outside the
/// extensions' declared contexts throughout the published spec, so a
/// context mismatch there stays a warning.
const CANONICAL_RESOURCES: &[&str] = &[
    "ActivityDefinition",
    "CapabilityStatement",
    "ChargeItemDefinition",
    "CodeSystem",
    "CompartmentDefinition",
    "ConceptMap",
    "EffectEvidenceSynthesis",
    "EventDefinition",
    "Evidence",
    "EvidenceVariable",
    "ExampleScenario",
    "GraphDefinition",
    "ImplementationGuide",
    "Library",
    "Measure",
    "MessageDefinition",
    "NamingSystem",
    "ObservationDefinition",
    "OperationDefinition",
    "PlanDefinition",
    "Questionnaire",
    "ResearchDefinition",
    "ResearchElementDefinition",
    "RiskEvidenceSynthesis",
    "SearchParameter",
    "SpecimenDefinition",
    "StructureDefinition",
    "StructureMap",
    "TerminologyCapabilities",
    "TestScript",
    "ValueSet",
];

/// Report an extension item used outside its declared context (#615): an
/// error, as the HL7 validator reports it (`patient-birthPlace` on an
/// Observation), except on canonical resources (warning, see
/// [`CANONICAL_RESOURCES`]).
///
/// The extension's parent is located by its element path relative to the
/// innermost resource (`Patient.contact.address`, `Observation.value[x]`
/// for `valueQuantity`, the `contentReference` target for recursive
/// elements such as `Questionnaire.item.item`) and by its types (the
/// element's datatype and the datatypes it derives from). An element-type
/// context is met when it names that path or one of those types.
///
/// Conservative where the placement cannot be named exactly: catch-all
/// contexts (`Element`, `BackboneElement`, `Resource`, `DomainResource`),
/// FHIRPath contexts, and datatype-rooted paths (`Timing.repeat`) make an
/// extension unjudgeable, as does a datatype context on a primitive's
/// `_foo` sidecar (its type is not at hand). Unknown urls and relative
/// (sub-extension) urls always pass.
fn check_extension_context(ctx: &mut WalkCtx<'_>, set: &SchemaSet, items: &[Value]) {
    let Some((depth, root)) = ctx.resource_roots.last().cloned() else {
        return;
    };
    let mut keys: Vec<String> = ctx
        .path
        .keys_from(depth)
        .iter()
        .map(|k| k.to_string())
        .collect();
    keys.pop(); // the `extension` key itself
    let sidecar = keys.last().is_some_and(|k| k.starts_with('_'));
    if let Some(last) = keys.last_mut()
        && let Some(base) = last.strip_prefix('_')
    {
        *last = base.to_string();
    }
    let mut parent_paths: Vec<String> = Vec::new();
    let mut here = vec![root.clone()];
    here.extend(keys.iter().cloned());
    parent_paths.push(here.join("."));
    // A recursive element names its definition through contentReference.
    for schema in set.schemas() {
        if let Some(segments) = &schema.element_reference {
            let path: Vec<&str> = segments
                .iter()
                .enumerate()
                .filter(|(i, s)| *i == 0 || s.as_str() != "elements")
                .map(|(_, s)| s.as_str())
                .collect();
            parent_paths.push(path.join("."));
        }
    }
    let parent_types = element_types(ctx.resolver, set);

    for (index, item) in items.iter().enumerate() {
        let Some(url) = item.get("url").and_then(Value::as_str) else {
            continue;
        };
        if !url.contains("://") {
            continue;
        }
        let Some(schema) = ctx.resolver.resolve(url) else {
            continue;
        };
        let Some(all_contexts) = schema.context.as_ref().filter(|c| !c.is_empty()) else {
            continue;
        };
        let invariants: Vec<&str> = all_contexts
            .iter()
            .filter_map(|c| c.strip_prefix("invariant:"))
            .collect();
        let contexts: Vec<String> = all_contexts
            .iter()
            .filter(|c| !c.starts_with("invariant:"))
            .cloned()
            .collect();
        let contexts = &contexts;
        // contextInvariants: checked on the extension's parent, wherever it
        // is allowed.
        if !invariants.is_empty() {
            let at = ctx.path.render_dotted();
            let parent_path = at
                .rsplit_once('.')
                .map_or(at.as_str(), |(p, _)| p)
                .to_string();
            // `%extension` is the extension itself: the parent's
            // `extension[index]` (through `%context`, as `$this` may move).
            let element = at.rsplit_once('.').map_or(at.as_str(), |(_, k)| k);
            for expr in &invariants {
                let expression =
                    expr.replace("%extension", &format!("%context.{element}[{index}]"));
                ctx.deferred.push(Deferred::Constraint {
                    path: parent_path.clone(),
                    id: format!("ext-context-invariant:{url}"),
                    expression,
                    human: Some(format!(
                        "The extension {url} is not allowed to be used at this point (based on context invariant '{expr}')"
                    )),
                    severity: Some("error".to_string()),
                    own_resource: false,
                });
            }
        }
        if contexts.is_empty() {
            continue;
        }

        let mut met = false;
        let mut judgeable = true;
        let mut conditions: Vec<String> = Vec::new();
        // The extension sits directly in another extension.
        // (directly, or on the parent extension's primitive value:
        // `extension[0]._valueBoolean.extension[0]`)
        let is_ext = |k: &String| k == "extension" || k == "modifierExtension";
        let in_extension = keys.last().is_some_and(is_ext)
            || (sidecar
                && keys.last().is_some_and(|k| k.starts_with("value"))
                && keys.len() >= 2
                && is_ext(&keys[keys.len() - 2]));
        for c in contexts {
            // `extension` context (`extension:<url>`): the url of the
            // extension it may sit in.
            if let Some(url) = c.strip_prefix("extension:") {
                if in_extension && ctx.extension_urls.last().is_some_and(|u| u == url) {
                    met = true;
                }
                continue;
            }
            // `fhirpath` context (`fhirpath:<expression>`): only its leading
            // element path can be judged here — elsewhere it is not met; on
            // that element the expression decides, which the walk cannot
            // evaluate.
            if let Some(expression) = c.strip_prefix("fhirpath:") {
                let prefix = expression
                    .split(".where(")
                    .next()
                    .unwrap_or(expression)
                    .split('(')
                    .next()
                    .unwrap_or(expression);
                let simple = !prefix.is_empty()
                    && prefix.starts_with(|ch: char| ch.is_ascii_uppercase())
                    && prefix
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == '.');
                if !simple {
                    judgeable = false;
                    break;
                }
                if parent_paths.iter().any(|p| path_matches(prefix, p)) {
                    // On that element the rest of the expression decides:
                    // checked as an invariant of the parent below.
                    let rest = &expression[prefix.len()..];
                    if rest.trim().is_empty() {
                        met = true;
                    } else {
                        conditions.push(format!("($this{rest}).exists()"));
                    }
                }
                continue;
            }
            // Abstract contexts: any element; a resource root (or an
            // element of every resource, `DomainResource.text`); a
            // backbone element.
            match c.as_str() {
                "Element" => {
                    met = true;
                    continue;
                }
                "Resource" | "DomainResource" => {
                    if keys.is_empty() {
                        met = true;
                    }
                    continue;
                }
                "BackboneElement" => {
                    if parent_types.iter().any(|t| t == "BackboneElement") {
                        met = true;
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(tail) = c
                .strip_prefix("DomainResource.")
                .or_else(|| c.strip_prefix("Resource."))
            {
                let wanted: Vec<&str> = tail.split('.').collect();
                if !sidecar && keys.iter().map(String::as_str).eq(wanted.iter().copied()) {
                    met = true;
                }
                continue;
            }
            if matches!(
                c.as_str(),
                "Element" | "BackboneElement" | "Resource" | "DomainResource"
            ) || !c
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '[' | ']'))
            {
                judgeable = false;
                break;
            }
            let head = c.split('.').next().unwrap_or_default();
            let Some(head_schema) = ctx.resolver.resolve(head) else {
                judgeable = false;
                break;
            };
            if crate::editor::is_resource(&head_schema) {
                // A resource-rooted element path names one exact spot:
                // `Patient` is the root, `Patient.name` that element.
                if parent_paths.iter().any(|p| path_matches(c, p)) {
                    met = true;
                }
            } else if let Some((_, last)) = c.rsplit_once('.') {
                // A datatype-rooted path (`HumanName.family`) names an
                // element of that type: the extension must sit on an
                // element of that name (whose owner's type the walk does
                // not track — accepted).
                if keys.last().is_some_and(|k| path_matches(last, k)) {
                    met = true;
                }
            } else if sidecar {
                // A datatype on a primitive's sidecar is out of reach.
                judgeable = false;
                break;
            } else if parent_types.iter().any(|t| t == c) {
                met = true;
            }
        }
        if !judgeable || met {
            continue;
        }

        let parent = &parent_paths[0];
        let message = errors::msg_extension_context(url, parent, contexts);
        let severity = if CANONICAL_RESOURCES.contains(&root.as_str()) {
            Severity::Warning
        } else {
            Severity::Error
        };
        if !conditions.is_empty() {
            // Only a FHIRPath context can still allow it: evaluated on the
            // extension's parent with the other invariants.
            let at = ctx.path.render_dotted();
            let parent_path = at
                .rsplit_once('.')
                .map_or(at.as_str(), |(p, _)| p)
                .to_string();
            ctx.deferred.push(Deferred::Constraint {
                path: parent_path,
                id: "ext-context".to_string(),
                expression: conditions.join(" or "),
                human: Some(message),
                severity: Some(
                    if severity == Severity::Warning {
                        "warning"
                    } else {
                        "error"
                    }
                    .to_string(),
                ),
                own_resource: false,
            });
            continue;
        }
        ctx.path.push_index(index);
        ctx.error_with_severity(ErrorKind::ExtensionContext, message, severity);
        ctx.path.pop();
    }
}

/// Does the context path `context` (`Observation.value[x]`) name the
/// instance element path `instance` (`Observation.valueQuantity`)?
fn path_matches(context: &str, instance: &str) -> bool {
    let c: Vec<&str> = context.split('.').collect();
    let i: Vec<&str> = instance.split('.').collect();
    segments_match(&c, &i) || segments_match(&c, &definitional_path(&i))
}

/// The element-definition path of an instance path through recursive
/// elements (contentReference): `QuestionnaireResponse.item.item.answer`
/// and `….item.answer.item.answer` are defined as
/// `QuestionnaireResponse.item.answer`, which is what an extension context
/// names. A segment met again cuts the path back to its first occurrence;
/// `extension` segments are never collapsed (a nested extension is not
/// its parent).
fn definitional_path<'a>(segments: &[&'a str]) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    for seg in segments {
        match out.iter().position(|s| s == seg) {
            Some(pos) if !matches!(*seg, "extension" | "modifierExtension") && pos > 0 => {
                out.truncate(pos + 1);
            }
            _ => out.push(seg),
        }
    }
    out
}

fn segments_match(c: &[&str], i: &[&str]) -> bool {
    c.len() == i.len()
        && c.iter().zip(i).all(|(c, i)| match c.strip_suffix("[x]") {
            Some(stem) => i.strip_prefix(stem).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(|ch: char| ch.is_ascii_uppercase())
            }),
            None => c == i,
        })
}

/// The datatypes of an element (from its schema set), with the datatypes
/// they derive from (`Age` → `Quantity`).
fn element_types(resolver: &dyn SchemaResolver, set: &SchemaSet) -> Vec<String> {
    const CORE: &str = "http://hl7.org/fhir/StructureDefinition/";
    let mut out: Vec<String> = Vec::new();
    for schema in set.schemas() {
        let Some(mut ty) = schema.type_.clone() else {
            continue;
        };
        for _ in 0..8 {
            if out.contains(&ty) {
                break;
            }
            out.push(ty.clone());
            let Some(base) = resolver
                .resolve(&ty)
                .and_then(|s| s.base.clone())
                .map(|b| b.strip_prefix(CORE).map(str::to_string).unwrap_or(b))
            else {
                break;
            };
            ty = base;
        }
    }
    out
}

/// Validate a `_foo` primitive-extension sidecar.
///
/// The sidecar pairs with the base element `foo`: it is only legal when some
/// layer declares `foo` with a primitive type, it mirrors `foo`'s
/// array-vs-singular shape, and its content (per item for arrays, with
/// `null` gaps allowed) validates against the resolver's `Element` schema.
/// `mustHaveValue` / `valueAlternatives` on a primitive present only
/// through its sidecar (HL7 validator: the R5 value controls, also read from
/// the 5.0 cross-version extensions in R4 profiles).
fn value_controls(
    ctx: &mut WalkCtx<'_>,
    elset: &SchemaSet,
    base_key: &str,
    key: &str,
    value: &Value,
    base_value: Option<&Value>,
) {
    let must = elset
        .iter()
        .find(|(_, s)| s.must_have_value == Some(true))
        .map(|(k, _)| k.to_string());
    let alternatives: Option<(String, Vec<String>)> = elset
        .iter()
        .find_map(|(k, s)| s.value_alternatives.clone().map(|a| (k.to_string(), a)));
    if must.is_none() && alternatives.is_none() {
        return;
    }
    // (sidecar item, its index) for every item without a value.
    let missing: Vec<(&Value, Option<usize>)> = match value {
        Value::Array(items) => items
            .iter()
            .enumerate()
            .filter(|(i, item)| {
                !item.is_null()
                    && base_value
                        .and_then(Value::as_array)
                        .and_then(|b| b.get(*i))
                        .is_none_or(Value::is_null)
            })
            .map(|(i, item)| (item, Some(i)))
            .collect(),
        Value::Null => Vec::new(),
        side if base_value.is_none_or(Value::is_null) => vec![(side, None)],
        _ => Vec::new(),
    };
    if missing.is_empty() {
        return;
    }
    let profile_of = |k: &str| k.split('#').next().unwrap_or(k).to_string();
    ctx.path.pop();
    ctx.path.push_key(base_key);
    let element: String = ctx
        .path
        .render_dotted()
        .split('.')
        .filter(|s| !s.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(".");
    for (side, index) in missing {
        if let Some(i) = index {
            ctx.path.push_index(i);
        }
        if let Some(profile) = &must {
            ctx.error(
                ErrorKind::Required,
                format!(
                    "The element definition ``{element}`` in the profile '{}' requires that a value be present in this element",
                    profile_of(profile)
                ),
            );
        } else if let Some((profile, allowed)) = &alternatives {
            let present = side
                .get("extension")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|e| e.get("url").and_then(Value::as_str))
                .any(|u| allowed.iter().any(|a| a.split('|').next() == Some(u)));
            if !present {
                ctx.error(
                    ErrorKind::Required,
                    format!(
                        "The element definition ``{element}`` in the profile '{}' requires that if a value is not present, one of the extensions {} must be present",
                        profile_of(profile),
                        allowed.join(", ")
                    ),
                );
            }
        }
        if index.is_some() {
            ctx.path.pop();
        }
    }
    ctx.path.pop();
    ctx.path.push_key(key);
}

fn handle_sidecar<'a>(
    ctx: &mut WalkCtx<'a>,
    set: &SchemaSet,
    key: &str,
    base_key: &str,
    value: &'a Value,
    base_value: Option<&'a Value>,
) {
    // Collect the base element's sub-set; choice bookkeeping is discarded
    // (a sidecar is not a branch occurrence).
    let mut scratch: IndexMap<String, Vec<String>> = IndexMap::new();
    let mut base_elset = SchemaSet::new();
    collect_schemas_for_element(ctx, set, &mut base_elset, &mut scratch, base_key);

    // Stray sidecar, or sidecar on a non-primitive element: unknown.
    if base_elset.is_empty() || !base_elset.schemas().any(|s| s.is_primitive()) {
        ctx.error(ErrorKind::UnknownElement, errors::msg_unknown_element(key));
        return;
    }

    // The sidecar mirrors the base element's shape.
    let expect_array = base_elset.schemas().any(|s| s.array == Some(true));

    // A primitive with a required binding that is present only through its
    // sidecar (`"_status": {"extension": [data-absent-reason]}`) carries no
    // code at all: the HL7 validator rejects it (Terminology_TX_NoValid_1).
    let required_vs = base_elset.schemas().find_map(|s| {
        s.binding
            .as_ref()
            .filter(|b| b.strength.as_deref() == Some("required"))
            .map(|b| b.value_set.clone())
    });
    if let Some(vs) = required_vs {
        let missing: Vec<Option<usize>> = match value {
            Value::Array(items) => items
                .iter()
                .enumerate()
                .filter(|(i, item)| {
                    !item.is_null()
                        && base_value
                            .and_then(Value::as_array)
                            .and_then(|b| b.get(*i))
                            .is_none_or(Value::is_null)
                })
                .map(|(i, _)| Some(i))
                .collect(),
            Value::Null => Vec::new(),
            _ if base_value.is_none_or(Value::is_null) => vec![None],
            _ => Vec::new(),
        };
        if !missing.is_empty() {
            ctx.path.pop();
            ctx.path.push_key(base_key);
            for index in missing {
                if let Some(i) = index {
                    ctx.path.push_index(i);
                }
                ctx.error(
                    ErrorKind::TerminologyBinding,
                    errors::msg_no_code_required(&vs),
                );
                if index.is_some() {
                    ctx.path.pop();
                }
            }
            ctx.path.pop();
            ctx.path.push_key(key);
        }
    }
    value_controls(ctx, &base_elset, base_key, key, value, base_value);
    match (expect_array, value.is_array()) {
        (true, false) => ctx.error(ErrorKind::NotArray, errors::msg_not_array(key)),
        (false, true) => ctx.error(ErrorKind::NotSingular, errors::msg_not_singular(key)),
        _ => {}
    }
    // JSON arrays are never empty, the `_foo` sidecar of a primitive array
    // included; reported on the property (`foo`), once, as the HL7
    // validator does (an empty `foo` array already drew it).
    if value.as_array().is_some_and(Vec::is_empty)
        && !base_value
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    {
        ctx.path.pop();
        ctx.path.push_key(base_key);
        ctx.error(
            ErrorKind::EmptyObject,
            "Array cannot be empty - the property should not be present if it has no values"
                .to_string(),
        );
        ctx.path.pop();
        ctx.path.push_key(key);
    }

    // ele-1 on a primitive carried only by its sidecar: an id alone is no
    // content (a value or an extension is needed). The FHIRPath ele-1 never
    // sees a sidecar-only primitive.
    let id_only = |side: &Value| {
        side.as_object()
            .is_some_and(|o| !o.is_empty() && o.keys().all(|k| k == "id"))
    };
    // (FHIR packs only: FHIR Schema fixtures treat a bare sidecar as legal.)
    let fhir = knows_hl7_extensions(ctx.resolver);
    let lonely: Vec<Option<usize>> = match value {
        _ if !fhir => Vec::new(),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .filter(|(i, side)| {
                id_only(side)
                    && base_value
                        .and_then(Value::as_array)
                        .and_then(|b| b.get(*i))
                        .is_none_or(Value::is_null)
            })
            .map(|(i, _)| Some(i))
            .collect(),
        side if id_only(side) && base_value.is_none_or(Value::is_null) => vec![None],
        _ => Vec::new(),
    };
    for index in lonely {
        ctx.path.pop();
        ctx.path.push_key(base_key);
        if let Some(i) = index {
            ctx.path.push_index(i);
        }
        ctx.error(
            ErrorKind::FhirpathConstraint,
            "Constraint failed: ele-1: 'All FHIR elements must have a @value or children'"
                .to_string(),
        );
        if index.is_some() {
            ctx.path.pop();
        }
        ctx.path.pop();
        ctx.path.push_key(key);
    }

    // Every position of a primitive array needs a value, an id/extension
    // sidecar, or both.
    if let Value::Array(sidecars) = value {
        let values = base_value.and_then(Value::as_array);
        let len = sidecars.len().max(values.map_or(0, Vec::len));
        let empty: Vec<usize> = (0..len)
            .filter(|&i| {
                values.and_then(|v| v.get(i)).is_none_or(Value::is_null)
                    && sidecars.get(i).is_none_or(Value::is_null)
            })
            .collect();
        if !empty.is_empty() {
            ctx.path.pop();
            ctx.path.push_key(base_key);
            for i in empty {
                ctx.error(
                    ErrorKind::Type,
                    format!(
                        "The JSON array for '{base_key}' is invalid at index {i} - must have at least one valid value"
                    ),
                );
            }
            ctx.path.pop();
            ctx.path.push_key(key);
        }
    }

    // Validate the Element part(s). Without a resolvable `Element` schema
    // (core packs always carry one) the content is left unchecked.
    let Some(element_schema) = ctx.resolver.resolve("Element") else {
        return;
    };
    let mut element_set = SchemaSet::new();
    add_schemas_to_set(ctx, &mut element_set, element_schema, "Element");

    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if item.is_null() {
                    continue;
                }
                ctx.path.push_index(index);
                validate_node(ctx, &element_set, item);
                ctx.path.pop();
            }
        }
        Value::Null => {}
        other => validate_node(ctx, &element_set, other),
    }
}

/// Gather the element sub-set for `key` across all layers: each layer's
/// `elements[key]` (plus its transitive `base`/`type`), and — when the key
/// is a choice branch — every layer's declarer schema for the choice group.
fn collect_schemas_for_element(
    ctx: &mut WalkCtx<'_>,
    set: &SchemaSet,
    elset: &mut SchemaSet,
    multi_choice: &mut IndexMap<String, Vec<String>>,
    key: &str,
) {
    let layers: Vec<(String, Arc<FhirSchema>)> = set
        .iter()
        .map(|(name, schema)| (name.to_string(), Arc::clone(schema)))
        .collect();

    // Every layer's `extensions` map compiles into a synthetic slicing on
    // the `extension` element, matched by `{url}` — authoring sugar rewritten
    // into the core slicing primitive at validation time.
    if key == "extension" {
        compile_extensions(ctx, &layers, elset);
    }

    let mut choice_group: Option<String> = None;
    for (layer_name, layer) in &layers {
        let Some(subschema) = layer.elements.as_ref().and_then(|els| els.get(key)) else {
            continue;
        };
        // Choice-group declarers are not element schemas for their own key:
        // a bare group key in data (e.g. `"choice": ...`) is unknown.
        if subschema.choices.is_none() {
            let subset_key = format!("{layer_name}.{key}");
            add_schemas_to_set(ctx, elset, Arc::clone(subschema), &subset_key);
        }
        if let Some(group) = &subschema.choice_of {
            choice_group = Some(group.clone());
            let entry = multi_choice.entry(group.clone()).or_default();
            // Count each branch once per node, even when several layers
            // declare it.
            if !entry.iter().any(|k| k == key) {
                entry.push(key.to_string());
            }
        }
    }

    // The key is a choice branch: every layer's declarer for the group joins
    // the branch's set, so `choices` narrowing applies cooperatively.
    if let Some(group) = choice_group {
        for (layer_name, layer) in &layers {
            if let Some(declarer) = layer.elements.as_ref().and_then(|els| els.get(&group)) {
                let subset_key = format!("{layer_name}.{group}");
                add_schemas_to_set(ctx, elset, Arc::clone(declarer), &subset_key);
            }
        }
    }
}

/// Compile `extensions` maps from every layer into one synthetic
/// slicing-bearing schema on the `extension` element. Each entry becomes a
/// slice matched by `{url: <ext.url>}` carrying the entry's `min`/`max`; its
/// slice schema is the entry (minus url/min/max) overlaid by the schema the
/// extension's url resolves to.
///
/// An unresolvable extension url is reported as `unknown-schema` and the
/// entry-only schema is used (the reference validator throws instead).
fn compile_extensions(
    ctx: &mut WalkCtx<'_>,
    layers: &[(String, Arc<FhirSchema>)],
    elset: &mut SchemaSet,
) {
    use crate::schema::{Match, Slice, Slicing};

    let mut slices: IndexMap<String, Slice> = IndexMap::new();
    for (_, layer) in layers {
        let Some(extensions) = &layer.extensions else {
            continue;
        };
        // Several slices of one extension url (DaVinci CRD's
        // EncounterCategory / ServiceCategory, both `ext-request-category`)
        // are told apart by a second `value` discriminator, decided by the
        // required binding each slice puts on `value[x]`.
        let bare_url = |e: &FhirSchema| {
            e.url
                .as_deref()
                .map(|u| u.split('|').next().unwrap_or(u).to_string())
        };
        let mut url_count: HashMap<String, usize> = HashMap::new();
        for entry in extensions.values() {
            if let Some(u) = bare_url(entry) {
                *url_count.entry(u).or_default() += 1;
            }
        }
        for (ext_name, entry) in extensions {
            let Some(url) = entry.url.clone() else {
                continue;
            };
            let resolved = ctx.resolver.resolve(&url);
            if resolved.is_none() && !is_cross_version_extension(&url) {
                ctx.error(ErrorKind::UnknownSchema, errors::msg_unknown_schema(&url));
            }
            let merged = merge_extension_schema(entry, resolved.as_deref());
            // A versioned type profile (`…/extension-x|2.2.1`, as DaVinci PAS
            // declares its extension slices) names the definition; the
            // instance's `Extension.url` carries the bare canonical.
            let bare = url.split('|').next().unwrap_or(&url).to_string();
            let value_binding = (url_count.get(&bare).copied().unwrap_or(0) > 1)
                .then(|| required_value_binding(entry))
                .flatten();
            let match_ = match value_binding {
                Some(value_set) => Match {
                    type_: Some("binding".to_string()),
                    value: Some(serde_json::json!({
                        "path": "value", "valueSet": value_set, "pattern": { "url": bare },
                    })),
                    resolve_ref: None,
                },
                None => Match {
                    type_: Some("pattern".to_string()),
                    value: Some(serde_json::json!({ "url": bare })),
                    resolve_ref: None,
                },
            };
            slices.insert(
                ext_name.clone(),
                Slice {
                    match_: Some(match_),
                    min: entry.min,
                    max: entry.max,
                    order: None,
                    reslice: None,
                    slice_is_constraining: None,
                    schema: Some(Arc::new(merged)),
                },
            );
        }
    }

    if !slices.is_empty() {
        let synthetic = FhirSchema {
            slicing: Some(Slicing {
                slices,
                rules: None,
                ordered: None,
            }),
            ..Default::default()
        };
        add_schemas_to_set(ctx, elset, Arc::new(synthetic), "extension");
    }
}

/// The value set of a required binding an extension slice puts on its
/// `value[x]` (on the choice declarer or one typed branch).
fn required_value_binding(entry: &FhirSchema) -> Option<String> {
    let elements = entry.elements.as_ref()?;
    elements
        .iter()
        .filter(|(k, _)| {
            k.as_str() == "value"
                || k.strip_prefix("value")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
        })
        .find_map(|(_, el)| {
            el.binding
                .as_ref()
                .filter(|b| b.strength.as_deref() == Some("required"))
                .map(|b| b.value_set.clone())
        })
}

/// Shallow overlay merge for extension slice schemas, mirroring the
/// reference validator's `Object.assign(entry-minus-url/min/max, resolved)`:
/// fields present on the resolved extension schema win; entry fields fill
/// the gaps.
fn merge_extension_schema(entry: &FhirSchema, resolved: Option<&FhirSchema>) -> FhirSchema {
    let mut out = entry.clone();
    out.url = None;
    out.min = None;
    out.max = None;

    let Some(r) = resolved else {
        return out;
    };

    macro_rules! overlay {
        ($($field:ident),* $(,)?) => {
            $(if r.$field.is_some() {
                out.$field = r.$field.clone();
            })*
        };
    }
    overlay!(
        url,
        name,
        base,
        kind,
        derivation,
        type_,
        array,
        scalar,
        min,
        max,
        elements,
        required,
        excluded,
        element_reference,
        choices,
        choice_of,
        fixed,
        pattern,
        min_value,
        max_value,
        max_length,
        min_length,
        max_size,
        must_have_value,
        value_alternatives,
        binding,
        constraints,
        refers,
        type_profiles,
        slicing,
        extensions,
        modifier,
        must_support,
        summary,
        short,
        context,
        regex,
    );
    out
}

/// Partial deep match, with FHIR pattern semantics. Every key present in
/// `pattern` must exist in `data` and match recursively; extra data keys are
/// permitted; scalars match by equality.
///
/// - An array pattern matches when each of its items matches *some* data
///   item, in any order (FHIR `pattern[x]`: "each element in the pattern
///   array must be present in the instance array"; also lodash `_.isMatch`
///   for arrays). A prefix match missed a VSCat category coding that was
///   not the first one.
/// - An object pattern against an array matches when one item matches. A
///   value discriminator path runs through repeating elements: VSCat's
///   `coding.code` + `coding.system` compile to `{coding: {code, system}}`
///   and select every coding, so a category whose codings include
///   vital-signs belongs to the slice.
pub(crate) fn is_partial_match(data: &Value, pattern: &Value) -> bool {
    match pattern {
        Value::Object(pattern_map) => match data {
            Value::Object(data_map) => pattern_map
                .iter()
                .all(|(k, pv)| data_map.get(k).is_some_and(|dv| is_partial_match(dv, pv))),
            Value::Array(data_items) => data_items.iter().any(|dv| is_partial_match(dv, pattern)),
            _ => false,
        },
        Value::Array(pattern_items) => {
            let Some(data_items) = data.as_array() else {
                return false;
            };
            pattern_items
                .iter()
                .all(|pv| data_items.iter().any(|dv| is_partial_match(dv, pv)))
        }
        scalar => data == scalar,
    }
}

/// Slice membership for a `value`/`pattern` discriminator. The discriminator
/// path is FHIRPath, so it reaches every item of a repeating element: where
/// the data holds an array and the converter could not infer that shape from
/// a sparse differential, one matching item is enough.
pub(crate) fn is_slice_match(data: &Value, pattern: &Value) -> bool {
    match (data, pattern) {
        (Value::Array(items), p) if !p.is_array() => items.iter().any(|d| is_slice_match(d, p)),
        (Value::Array(items), Value::Array(p)) => p
            .iter()
            .all(|pv| items.iter().any(|d| is_slice_match(d, pv))),
        (Value::Object(d), Value::Object(p)) => p
            .iter()
            .all(|(k, pv)| d.get(k).is_some_and(|dv| is_slice_match(dv, pv))),
        _ => is_partial_match(data, pattern),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Da Vinci DTR's information-origin extension (context
    /// QuestionnaireResponse.item.answer) on answers of nested items: the
    /// nested elements are defined by contentReference as the outer ones.
    #[test]
    fn extension_contexts_match_through_recursive_elements() {
        let ctx = "QuestionnaireResponse.item.answer";
        assert!(path_matches(ctx, "QuestionnaireResponse.item.answer"));
        assert!(path_matches(ctx, "QuestionnaireResponse.item.item.answer"));
        assert!(path_matches(
            ctx,
            "QuestionnaireResponse.item.item.item.answer"
        ));
        assert!(path_matches(
            ctx,
            "QuestionnaireResponse.item.answer.item.answer"
        ));
        assert!(!path_matches(ctx, "QuestionnaireResponse.item"));
        // A nested extension is not its parent extension.
        assert!(!path_matches(
            "Patient.extension",
            "Patient.extension.extension"
        ));
    }
    use serde_json::json;

    /// #615: a known extension outside its declared element context draws a
    /// warning; in context, or unknown, it stays silent.
    #[test]
    fn extension_context_mismatch_warns() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let opts = crate::ValidationOptions {
            check_extension_context: true,
            ..Default::default()
        };
        let birthplace = "http://hl7.org/fhir/StructureDefinition/patient-birthPlace";

        let warnings = |resource: &serde_json::Value| {
            validator
                .validate_sync(resource, &opts)
                .errors
                .into_iter()
                .filter(|e| e.kind == ErrorKind::ExtensionContext)
                .collect::<Vec<_>>()
        };

        // In context (the Patient root): silent.
        let ok = json!({
            "resourceType": "Patient",
            "extension": [{ "url": birthplace, "valueAddress": {"city": "X"} }]
        });
        assert!(warnings(&ok).is_empty());

        // Out of context (an Observation): one error, as the HL7 validator
        // reports it, attributed to the extension definition.
        let wrong = json!({
            "resourceType": "Observation", "status": "final", "code": {"text": "t"},
            "extension": [{ "url": birthplace, "valueAddress": {"city": "X"} }]
        });
        let found = warnings(&wrong);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].path, "Observation.extension.0");
        assert!(
            found[0]
                .message
                .contains("is not allowed to be used at this point"),
            "{found:?}"
        );

        // On a canonical resource root the publisher's own placements are
        // tolerated: a warning.
        let canonical = json!({
            "resourceType": "ValueSet", "status": "draft",
            "extension": [{ "url": birthplace, "valueAddress": {"city": "X"} }]
        });
        let found = warnings(&canonical);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Warning);

        // Unknown url: silent, wherever it sits.
        let unknown = json!({
            "resourceType": "Observation", "status": "final", "code": {"text": "t"},
            "extension": [{ "url": "http://example.org/mystery", "valueString": "v" }]
        });
        assert!(warnings(&unknown).is_empty());
    }

    /// #615 below the resource root: element contexts are matched by the
    /// parent's element path (relative to the innermost resource, choice
    /// branches as `[x]`) or its datatype.
    #[test]
    fn extension_context_below_the_root() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let opts = crate::ValidationOptions {
            check_extension_context: true,
            ..Default::default()
        };
        let context_errors = |resource: &serde_json::Value| {
            validator
                .validate_sync(resource, &opts)
                .errors
                .into_iter()
                .filter(|e| e.kind == ErrorKind::ExtensionContext)
                .map(|e| e.path)
                .collect::<Vec<_>>()
        };
        // geolocation: context `Address`.
        let geo = json!({"url": "http://hl7.org/fhir/StructureDefinition/geolocation",
            "extension": [{"url": "latitude", "valueDecimal": 1.0}, {"url": "longitude", "valueDecimal": 2.0}]});
        let on_address = json!({"resourceType": "Patient",
            "address": [{"city": "X", "extension": [geo.clone()]}],
            "contact": [{"address": {"city": "Y", "extension": [geo.clone()]}}]});
        assert!(
            context_errors(&on_address).is_empty(),
            "{:?}",
            context_errors(&on_address)
        );
        let on_name =
            json!({"resourceType": "Patient", "name": [{"text": "A", "extension": [geo.clone()]}]});
        assert_eq!(context_errors(&on_name), vec!["Patient.name.0.extension.0"]);

        // birthPlace: context `Patient` (the root only), inside a Bundle too.
        let birthplace = json!({"url": "http://hl7.org/fhir/StructureDefinition/patient-birthPlace",
            "valueAddress": {"city": "X"}});
        let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
            {"fullUrl": "urn:uuid:1", "resource": {"resourceType": "Patient", "extension": [birthplace.clone()],
                "contact": [{"extension": [birthplace.clone()], "name": {"text": "c"}}]}}]});
        assert_eq!(
            context_errors(&bundle),
            vec!["Bundle.entry.0.resource.contact.0.extension.0"]
        );

        // A choice-branch path context: `Observation.value[x]`-style
        // contexts match `valueQuantity`; datatype `Quantity` does too.
        // (bodyPosition: context `Observation`; at a component: error.)
        let position = json!({"url": "http://hl7.org/fhir/StructureDefinition/observation-bodyPosition",
            "valueCodeableConcept": {"text": "sitting"}});
        let obs = json!({"resourceType": "Observation", "status": "final", "code": {"text": "c"},
            "extension": [position.clone()],
            "component": [{"code": {"text": "x"}, "extension": [position.clone()]}]});
        assert_eq!(
            context_errors(&obs),
            vec!["Observation.component.0.extension.0"]
        );
    }

    /// A keyword the base declares and every profile in the chain restates
    /// (bp → vitalsigns → Observation all carry `required: [status]` and the
    /// same `status` binding) is reported, and deferred, once.
    #[test]
    fn inherited_keywords_report_once() {
        use crate::effects::Deferred;
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let opts = crate::ValidationOptions {
            profiles: vec!["http://hl7.org/fhir/StructureDefinition/bp".to_string()],
            ..Default::default()
        };

        let no_status = json!({ "resourceType": "Observation", "code": {"text": "t"} });
        let outcome = validator.validate_sync(&no_status, &opts);
        let status_required: Vec<_> = outcome
            .errors
            .iter()
            .filter(|e| e.kind == ErrorKind::Required && e.path == "Observation.status")
            .collect();
        assert_eq!(status_required.len(), 1, "{:?}", outcome.errors);
        // No identical issue appears twice anywhere in the report.
        for (i, a) in outcome.errors.iter().enumerate() {
            for b in &outcome.errors[i + 1..] {
                assert!(
                    !(a.kind == b.kind
                        && a.path == b.path
                        && a.message == b.message
                        && a.severity == b.severity),
                    "duplicate issue {a:?}"
                );
            }
        }

        let with_status =
            json!({ "resourceType": "Observation", "status": "final", "code": {"text": "t"} });
        let outcome = validator.validate_sync(&with_status, &opts);
        let status_bindings = outcome
            .deferred
            .iter()
            .filter(|d| matches!(d, Deferred::Binding { path, .. } if path == "Observation.status"))
            .count();
        assert_eq!(status_bindings, 1, "{:?}", outcome.deferred);
    }

    /// The core vitalsigns VSCat slice (value discriminators `coding.code`,
    /// `coding.system`) matches a vital-signs category, wherever the coding
    /// sits in the array; a category without it still misses the slice.
    #[test]
    fn vscat_slice_matches_through_the_coding_array() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let opts = crate::ValidationOptions {
            profiles: vec!["http://hl7.org/fhir/StructureDefinition/vitalsigns".to_string()],
            ..Default::default()
        };
        let obs = |category: serde_json::Value| {
            json!({
                "resourceType": "Observation", "status": "final", "category": category,
                "code": {"coding": [{"system": "http://loinc.org", "code": "8867-4"}]},
                "subject": {"reference": "Patient/p"}, "effectiveDateTime": "2024-01-01T10:00:00Z",
                "valueQuantity": {"value": 72, "unit": "/min", "system": "http://unitsofmeasure.org", "code": "/min"}
            })
        };
        let slice_errors = |resource: &serde_json::Value| {
            validator
                .validate_sync(resource, &opts)
                .errors
                .into_iter()
                .filter(|e| e.kind == ErrorKind::SliceCardinality)
                .collect::<Vec<_>>()
        };
        let vs = json!({"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs"});
        let other = json!({"system": "http://example.org/cat", "code": "x"});

        assert!(slice_errors(&obs(json!([{"coding": [vs.clone()]}]))).is_empty());
        assert!(slice_errors(&obs(json!([{"coding": [other.clone(), vs.clone()]}]))).is_empty());
        let missing = slice_errors(&obs(json!([{"coding": [other]}])));
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(missing[0].path, "Observation.category");
    }

    /// A resource nested in a Bundle entry is held to its own `meta.profile`
    /// claims; an unknown nested claim warns at that claim.
    #[test]
    fn nested_resources_meet_their_meta_profiles() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let opts = crate::ValidationOptions::default();
        let bundle = |profile: &str| {
            json!({
                "resourceType": "Bundle", "type": "collection",
                "entry": [{
                    "fullUrl": "urn:uuid:11111111-1111-1111-1111-111111111111",
                    "resource": {
                        "resourceType": "Observation", "status": "final",
                        "meta": {"profile": [profile]},
                        "code": {"coding": [{"system": "http://loinc.org", "code": "8867-4"}]}
                    }
                }]
            })
        };

        let errors = validator
            .validate_sync(
                &bundle("http://hl7.org/fhir/StructureDefinition/vitalsigns"),
                &opts,
            )
            .errors;
        assert!(
            errors
                .iter()
                .any(|e| e.kind == ErrorKind::Required
                    && e.path == "Bundle.entry.0.resource.subject"),
            "vitalsigns requires subject on the entry: {errors:?}"
        );

        let errors = validator
            .validate_sync(
                &bundle("http://example.org/StructureDefinition/nope"),
                &opts,
            )
            .errors;
        let unknown: Vec<_> = errors
            .iter()
            .filter(|e| e.kind == ErrorKind::UnknownProfile)
            .collect();
        assert_eq!(unknown.len(), 1, "{errors:?}");
        assert_eq!(unknown[0].path, "Bundle.entry.0.resource.meta.profile.0");
        assert_eq!(unknown[0].severity, Severity::Warning);
    }

    /// An unknown `meta.profile` claim follows the policy (warning by
    /// default); an unknown profile the caller requested is an error.
    #[test]
    fn unknown_profiles() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let nope = "http://example.org/StructureDefinition/nope";
        let claimed = json!({"resourceType": "Patient", "meta": {"profile": [nope]}});
        let errors = validator
            .validate_sync(&claimed, &crate::ValidationOptions::default())
            .errors;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ErrorKind::UnknownProfile);
        assert_eq!(errors[0].severity, Severity::Warning);
        assert_eq!(errors[0].path, "Patient.meta.profile.0");

        let requested = crate::ValidationOptions {
            profiles: vec![nope.to_string()],
            unknown_profile: UnknownProfilePolicy::Ignore,
            ..Default::default()
        };
        let errors = validator
            .validate_sync(&json!({"resourceType": "Patient"}), &requested)
            .errors;
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ErrorKind::UnknownProfile);
        assert_eq!(errors[0].severity, Severity::Error);
        assert_eq!(errors[0].path, "Patient");
    }

    fn reference_errors(resource: &serde_json::Value, profiles: &[&str]) -> Vec<ValidationError> {
        let validator = crate::engine::Validator::new(crate::packs::core_registry(
            helios_fhir::FhirVersion::R4,
        ));
        let opts = crate::ValidationOptions {
            profiles: profiles.iter().map(|p| p.to_string()).collect(),
            ..Default::default()
        };
        validator
            .validate_sync(resource, &opts)
            .errors
            .into_iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    ErrorKind::ReferenceInvalid | ErrorKind::ReferenceUnresolved
                )
            })
            .collect()
    }

    fn observation(subject: serde_json::Value) -> serde_json::Value {
        json!({
            "resourceType": "Observation", "status": "final",
            "code": {"text": "t"}, "subject": subject
        })
    }

    #[test]
    fn reference_target_types_are_checked() {
        // Allowed targets, relative, absolute, versioned, conditional, logical.
        for ok in [
            json!({"reference": "Patient/p1"}),
            json!({"reference": "Group/g1"}),
            json!({"reference": "https://example.org/fhir/Patient/p1/_history/2"}),
            json!({"reference": "Patient?identifier=http://x|1"}),
            json!({"identifier": {"system": "http://x", "value": "1"}}),
            json!({"reference": "Patient/p1", "type": "Patient"}),
            json!({"display": "someone"}),
        ] {
            let errors = reference_errors(&observation(ok.clone()), &[]);
            assert!(errors.is_empty(), "{ok}: {errors:?}");
        }

        // A type Observation.subject does not allow.
        let errors = reference_errors(&observation(json!({"reference": "Medication/m1"})), &[]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].path, "Observation.subject");
        assert!(errors[0].message.contains("Found Medication"), "{errors:?}");

        // The reference contradicts its own `type`.
        let errors = reference_errors(
            &observation(json!({"reference": "Patient/p1", "type": "Group"})),
            &[],
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].message.contains("Reference.type"), "{errors:?}");

        // A profile narrows the targets: vitalsigns allows Patient only.
        let vitals = ["http://hl7.org/fhir/StructureDefinition/vitalsigns"];
        let errors = reference_errors(&observation(json!({"reference": "Group/g1"})), &vitals);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].message.ends_with("expected one of (Patient)"),
            "{errors:?}"
        );

        // Not a reference at all.
        let errors = reference_errors(
            &observation(json!({"reference": "not a reference at all"})),
            &[],
        );
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].message.contains("is not a valid reference"));

        // A contained target is typed by its resourceType.
        let mut contained = observation(json!({"reference": "#m"}));
        contained["contained"] = json!([{"resourceType": "Medication", "id": "m"}]);
        let errors = reference_errors(&contained, &[]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        contained["contained"] = json!([{"resourceType": "Patient", "id": "m"}]);
        assert!(reference_errors(&contained, &[]).is_empty());
    }

    #[test]
    fn bundle_urn_references_must_resolve() {
        let bundle = |kind: &str, target: &str| {
            json!({
                "resourceType": "Bundle", "type": kind,
                "entry": [
                    {"fullUrl": "urn:uuid:11111111-1111-1111-1111-111111111111",
                     "resource": {"resourceType": "Patient"},
                     "request": {"method": "POST", "url": "Patient"}},
                    {"fullUrl": "urn:uuid:22222222-2222-2222-2222-222222222222",
                     "resource": observation(json!({"reference": target})),
                     "request": {"method": "POST", "url": "Observation"}}
                ]
            })
        };
        let resolved = "urn:uuid:11111111-1111-1111-1111-111111111111";
        let dangling = "urn:uuid:99999999-9999-9999-9999-999999999999";
        assert!(reference_errors(&bundle("transaction", resolved), &[]).is_empty());

        let errors = reference_errors(&bundle("transaction", dangling), &[]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ErrorKind::ReferenceUnresolved);
        assert_eq!(errors[0].severity, Severity::Error);
        assert_eq!(errors[0].path, "Bundle.entry.1.resource.subject");

        let errors = reference_errors(&bundle("collection", dangling), &[]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].severity, Severity::Warning);
    }

    /// A Bundle-internal URN reference is typed by the entry it names:
    /// Observation.subject pointing at an Organization entry is invalid.
    #[test]
    fn bundle_urn_references_are_type_checked() {
        let bundle = |target_type: &str| {
            json!({
                "resourceType": "Bundle", "type": "transaction",
                "entry": [
                    {"fullUrl": "urn:uuid:11111111-1111-1111-1111-111111111111",
                     "resource": {"resourceType": target_type},
                     "request": {"method": "POST", "url": target_type}},
                    {"fullUrl": "urn:uuid:22222222-2222-2222-2222-222222222222",
                     "resource": observation(json!({"reference": "urn:uuid:11111111-1111-1111-1111-111111111111"})),
                     "request": {"method": "POST", "url": "Observation"}}
                ]
            })
        };
        assert!(reference_errors(&bundle("Patient"), &[]).is_empty());
        let errors = reference_errors(&bundle("Organization"), &[]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert_eq!(errors[0].kind, ErrorKind::ReferenceInvalid);
        assert_eq!(errors[0].path, "Bundle.entry.1.resource.subject");
        assert!(
            errors[0].message.contains("Found Organization"),
            "{errors:?}"
        );
    }

    #[test]
    fn empty_objects_are_reported() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let errors = validator
            .validate_sync(
                &json!({"resourceType": "Patient", "name": [{}], "maritalStatus": {}}),
                &crate::ValidationOptions::default(),
            )
            .errors;
        let empty: Vec<_> = errors
            .iter()
            .filter(|e| e.kind == ErrorKind::EmptyObject)
            .map(|e| e.path.as_str())
            .collect();
        assert_eq!(
            empty,
            vec!["Patient.name.0", "Patient.maritalStatus"],
            "{errors:?}"
        );
        let fine = validator
            .validate_sync(
                &json!({"resourceType": "Patient", "name": [{"family": "x"}]}),
                &crate::ValidationOptions::default(),
            )
            .errors;
        assert!(fine.is_empty(), "{fine:?}");
    }

    /// A profile that constrains a primitive's extensions gives the
    /// primitive element `elements`; the JSON string is still fine.
    #[test]
    fn elements_on_a_primitive_element_accept_the_primitive() {
        use crate::engine::Validator;
        use crate::resolver::SchemaRegistry;
        let mut registry = SchemaRegistry::new();
        registry.insert_named(
            "code",
            serde_json::from_value(json!({"kind": "primitive-type"})).unwrap(),
        );
        registry.insert_named(
            "Thing",
            serde_json::from_value(json!({"elements": {
                "resourceType": {"type": "code"},
                "c": {"type": "code", "elements": {"extension": {"type": "code", "array": true}}}
            }}))
            .unwrap(),
        );
        let validator = Validator::new(Arc::new(registry));
        let errors = validator
            .validate_sync(
                &json!({"resourceType": "Thing", "c": "x"}),
                &crate::ValidationOptions::default(),
            )
            .errors;
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn resource_ids_are_checked() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let ids = |resource: serde_json::Value| {
            validator
                .validate_sync(&resource, &crate::ValidationOptions::default())
                .errors
                .into_iter()
                .filter(|e| e.kind == ErrorKind::PrimitiveValue)
                .map(|e| e.path)
                .collect::<Vec<_>>()
        };
        assert!(ids(json!({"resourceType": "Patient", "id": "abc-1.2"})).is_empty());
        assert_eq!(
            ids(json!({"resourceType": "Patient", "id": "bad id!"})),
            vec!["Patient.id"]
        );
        assert_eq!(
            ids(json!({"resourceType": "Patient", "id": "x".repeat(65)})),
            vec!["Patient.id"]
        );
        assert_eq!(
            ids(
                json!({"resourceType": "Patient", "managingOrganization": {"reference": "#o_1"},
                       "contained": [{"resourceType": "Organization", "id": "o_1"}]})
            ),
            vec!["Patient.contained.0.id"]
        );
    }

    #[test]
    fn undeclared_extensions_meet_their_definitions() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let errors = |resource: serde_json::Value| {
            validator
                .validate_sync(&resource, &crate::ValidationOptions::default())
                .errors
        };
        let birthplace = "http://hl7.org/fhir/StructureDefinition/patient-birthPlace";
        assert!(
            errors(json!({"resourceType": "Patient",
                "extension": [{"url": birthplace, "valueAddress": {"city": "Taipei"}}]}))
            .is_empty()
        );
        let wrong = errors(json!({"resourceType": "Patient",
            "extension": [{"url": birthplace, "valueString": "Taipei"}]}));
        assert!(
            wrong.iter().any(|e| e.kind == ErrorKind::ChoiceExcluded
                && e.path.starts_with("Patient.extension.0")),
            "{wrong:?}"
        );
        // Unknown extensions stay allowed; unknown modifier extensions do not.
        assert!(
            errors(json!({"resourceType": "Patient",
                "extension": [{"url": "http://example.org/x", "valueString": "v"}]}))
            .is_empty()
        );
        // ...except in HL7's namespace, where every extension is published:
        // an unknown one there warns.
        let hl7 = errors(json!({"resourceType": "Patient",
            "extension": [{"url": "http://hl7.org/fhir/StructureDefinition/nope-extension",
                "valueString": "v"}]}));
        assert_eq!(hl7.len(), 1, "{hl7:?}");
        assert_eq!(hl7[0].kind, ErrorKind::UnknownExtension);
        assert_eq!(hl7[0].severity, Severity::Warning);
        assert_eq!(hl7[0].path, "Patient.extension.0");
        let modifier = errors(json!({"resourceType": "Patient",
            "modifierExtension": [{"url": "http://example.org/x", "valueBoolean": true}]}));
        assert_eq!(modifier.len(), 1, "{modifier:?}");
        assert_eq!(modifier[0].path, "Patient.modifierExtension.0");
    }

    #[test]
    fn cross_version_extension_urls() {
        assert!(super::is_cross_version_extension(
            "http://hl7.org/fhir/5.0/StructureDefinition/extension-Questionnaire.item.answerConstraint"
        ));
        assert!(super::is_cross_version_extension(
            "http://hl7.org/fhir/3.0/StructureDefinition/extension-Patient.animal"
        ));
        assert!(!super::is_cross_version_extension(
            "http://hl7.org/fhir/StructureDefinition/patient-birthTime"
        ));
        assert!(!super::is_cross_version_extension(
            "http://hl7.org/fhir/us/core/StructureDefinition/extension-x"
        ));
    }

    /// Without HL7's extension definitions loaded (R5 core without the
    /// extensions package), an HL7-namespace url proves nothing: silent.
    #[test]
    fn unknown_hl7_extensions_need_hl7_definitions_loaded() {
        use crate::engine::Validator;
        use crate::resolver::SchemaRegistry;
        let registry = |with_hl7: bool| {
            let mut r = SchemaRegistry::new();
            for p in ["string", "uri", "code"] {
                r.insert_named(
                    p,
                    serde_json::from_value(json!({"kind": "primitive-type"})).unwrap(),
                );
            }
            r.insert_named(
                "Extension",
                serde_json::from_value(json!({"elements": {
                    "url": {"type": "uri"}, "valueString": {"type": "string"}
                }}))
                .unwrap(),
            );
            r.insert_named(
                "Patient",
                serde_json::from_value(json!({"elements": {
                    "resourceType": {"type": "code"},
                    "extension": {"type": "Extension", "array": true}
                }}))
                .unwrap(),
            );
            if with_hl7 {
                r.insert_named(
                    "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
                    serde_json::from_value(json!({"kind": "extension", "base": "Extension"}))
                        .unwrap(),
                );
            }
            Arc::new(r)
        };
        let patient = json!({"resourceType": "Patient", "extension": [
            {"url": "http://hl7.org/fhir/StructureDefinition/nope", "valueString": "x"}]});
        let unknown = |with_hl7| {
            Validator::new(registry(with_hl7))
                .validate_sync(&patient, &crate::ValidationOptions::default())
                .errors
                .into_iter()
                .filter(|e| e.kind == ErrorKind::UnknownExtension)
                .count()
        };
        assert_eq!(unknown(false), 0);
        assert_eq!(unknown(true), 1);
    }

    /// A required primitive (or value[x] branch) carried only by its `_`
    /// sidecar is present.
    #[test]
    fn sidecar_only_primitives_satisfy_required() {
        use crate::engine::Validator;
        let validator = Validator::new(crate::packs::core_registry(helios_fhir::FhirVersion::R4));
        let ext = json!({
            "url": "http://hl7.org/fhir/StructureDefinition/codesystem-concept-comments",
            "_valueString": {"extension": [{
                "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
                "valueCode": "unknown"
            }]}
        });
        let errors = validator
            .validate_sync(
                &json!({"resourceType": "Patient", "extension": [ext]}),
                &crate::ValidationOptions::default(),
            )
            .errors;
        assert!(
            !errors.iter().any(|e| e.kind == ErrorKind::Required),
            "{errors:?}"
        );
        let observation = json!({"resourceType": "Observation", "code": {"text": "t"},
        "_status": {"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]}});
        let errors = validator
            .validate_sync(&observation, &crate::ValidationOptions::default())
            .errors;
        assert!(
            !errors.iter().any(|e| e.kind == ErrorKind::Required),
            "{errors:?}"
        );
    }

    #[test]
    fn partial_match_semantics() {
        assert!(is_partial_match(
            &json!({"use": "home", "city": "X"}),
            &json!({"use": "home"})
        ));
        assert!(!is_partial_match(
            &json!({"use": "work"}),
            &json!({"use": "home"})
        ));
        assert!(!is_partial_match(&json!("home"), &json!({"use": "home"})));
        assert!(is_partial_match(
            &json!({"a": {"b": 1, "c": 2}}),
            &json!({"a": {"b": 1}})
        ));
        assert!(is_partial_match(&json!([1, 2, 3]), &json!([1, 2])));
        // Array patterns are unordered: each pattern item matches some item.
        assert!(is_partial_match(&json!([2, 1]), &json!([1])));
        assert!(is_partial_match(&json!([3, 2, 1]), &json!([1, 2])));
        assert!(!is_partial_match(&json!([2, 3]), &json!([1])));
        assert!(is_partial_match(&json!(5), &json!(5)));
        // An object pattern against an array: one item must match.
        let category = json!({ "coding": [
            { "system": "http://example.org/other", "code": "x" },
            { "system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs" }
        ]});
        let vscat = json!({ "coding": {
            "system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs"
        }});
        assert!(is_partial_match(&category, &vscat));
        // ...the same item: code and system from different codings do not.
        let split = json!({ "coding": [
            { "system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "x" },
            { "system": "http://example.org/other", "code": "vital-signs" }
        ]});
        assert!(!is_partial_match(&split, &vscat));
    }

    #[test]
    fn slice_match_reaches_into_repeating_elements() {
        let pattern = json!({"coding": {"system": "s", "code": "vital-signs"}});
        let item = json!({"coding": [
            {"system": "x", "code": "local"},
            {"system": "s", "code": "vital-signs"}
        ]});
        assert!(is_slice_match(&item, &pattern));
        // Sibling discriminators must hold on the same coding.
        let split = json!({"coding": [
            {"system": "s", "code": "local"},
            {"system": "x", "code": "vital-signs"}
        ]});
        assert!(!is_slice_match(&split, &pattern));
        // A known array can hold an element whose shape was not known.
        assert!(is_slice_match(
            &json!({"coding": [{"extension": [{"url": "u"}]}]}),
            &json!({"coding": [{"extension": {"url": "u"}}]}),
        ));
        // Upstream keeps the general matcher strict on shapes; the fork's
        // reaches into a repeating element too (its own fix for the same
        // VSCat case, which the binding-slice precondition and the
        // profile-value discriminators rely on), with the same-item rule.
        assert!(is_partial_match(&item, &pattern));
        assert!(!is_partial_match(&split, &pattern));
    }
}
