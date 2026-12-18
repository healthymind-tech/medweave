//! # helios-fhir-validator
//!
//! FHIR resource validation for the Helios FHIR server, built on the
//! [FHIR Schema](https://fhir-schema.github.io/fhir-schema/) approach: a
//! JSON-Schema-like, differential-by-design compiled form of FHIR
//! StructureDefinitions, validated via **cooperative schema sets** rather
//! than snapshot flattening.
//!
//! ## Quick start
//!
//! ```
//! use helios_fhir_validator::{FhirSchema, SchemaRegistry, ValidationOptions, Validator};
//! use std::sync::Arc;
//!
//! let mut registry = SchemaRegistry::new();
//! registry.insert_named(
//!     "string",
//!     serde_json::from_str::<FhirSchema>(r#"{ "kind": "primitive-type" }"#).unwrap(),
//! );
//! registry.insert_named(
//!     "Patient",
//!     serde_json::from_str::<FhirSchema>(
//!         r#"{ "elements": { "resourceType": {"type": "string"}, "status": {"type": "string"} } }"#,
//!     )
//!     .unwrap(),
//! );
//!
//! let validator = Validator::new(Arc::new(registry));
//! let resource = serde_json::json!({ "resourceType": "Patient", "status": "active" });
//! let outcome = validator.validate_sync(&resource, &ValidationOptions::default());
//! assert!(outcome.errors.is_empty());
//! ```
//!
//! The engine walks raw `serde_json::Value` — deliberately, since the typed
//! `helios-fhir` models deserialize leniently and cannot surface unknown
//! elements. Structural validation is pure and synchronous; FHIRPath
//! constraints and terminology bindings are collected as [`Deferred`]
//! obligations for an async effects pass.
//!
//! The behavioral contract is the vendored FHIR Schema conformance suite in
//! `tests/fixtures/upstream/` (exact ordered error matching), plus Helios
//! extended fixtures in `tests/fixtures/extended/`.
//!
//! ## Current limitations (hardening backlog)
//!
//! - Slice matchers: `value`/`pattern` (including constants inside nested
//!   slices), `type` and `profile` discriminators are evaluated; `exists`,
//!   `binding`, and paths through `resolve()` or `extension(...)` are not
//!   (such slices match nothing and never enforce a minimum; the converter
//!   emits a warning when it cannot build a match). `profile` matching
//!   validates the item structurally against the profile.
//! - `refers` (reference target types) is carried but not enforced.
//! - `extensible`-strength bindings are only checked on request
//!   ([`EffectHandlers::check_extensible`], warning severity); the FHIR
//!   Schema spec enforces `required` only.
//! - Constraint evaluation resolves `%resource`/`%rootResource` to the root
//!   resource and evaluates a nested invariant once per focused node (with
//!   `%context` bound to that node), so invariants relying on
//!   nested-resource `%resource` semantics can misfire (helios-fhirpath
//!   limitation; see `fhirpath_effects`).
//! - Schema sets are assembled per node without cross-resource memoization;
//!   structural validation of a typical Patient measures ~300µs in debug
//!   builds (see `tests/pack_smoke.rs`), so this has not been worth it yet.
//! - Core extension definitions (`extension-definitions.json`) are not in
//!   the vendored spec bundles, so pack profiles whose `extensions` sugar
//!   references core extension URLs report `unknown-schema` when exercised.

pub mod converter;
pub mod editor;
pub mod effects;
pub mod engine;
pub mod packs;
pub mod questionnaire;
pub mod resolver;
pub mod schema;
pub mod signature;
pub mod terminology;
#[cfg(feature = "xml")]
pub mod xml;

#[cfg(feature = "fhirpath")]
pub mod fhirpath_effects;

pub use editor::{
    Addable, AddableKind, ElementChild, Path, Present, Step, add_element, add_extension, addable,
    choose_type, element_children, node_at, path_from_string, path_to_string, present_children,
    remove_at, schema_at, set_value,
};
pub use effects::{
    CodedValue, ConstraintEvaluator, ConstraintOutcome, ConstraintSession, Deferred,
    DeferredConstraint, EffectHandlers, MemberOfAnswers, SearchParameterSource, SliceBinding,
    TerminologyError, TerminologyErrorKind, TerminologyFailMode, TerminologyProvider, TxCheck,
    TxVerdict,
};
pub use engine::{
    ErrorKind, Severity, SyncOutcome, UnknownExtensionPolicy, UnknownProfilePolicy,
    ValidationError, ValidationOptions, Validator, dotted_to_fhirpath,
};
pub use questionnaire::QuestionnaireSource;
pub use resolver::{CompositeResolver, SchemaRegistry, SchemaResolver};
pub use schema::{Binding, Constraint, FhirSchema, Match, Slice, Slicing};
pub use signature::{SignatureOptions, SignatureTrust};
pub use terminology::{
    CompositeTerminologyProvider, CoreTerminology, core_terminology, is_hl7_namespace,
};
