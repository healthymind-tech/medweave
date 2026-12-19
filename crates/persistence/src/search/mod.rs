//! FHIR Search Parameter Management and Extraction.
//!
//! This module provides comprehensive search support including:
//!
//! - [`registry`] - In-memory registry of active SearchParameters
//! - [`loader`] - Loads parameters from embedded, stored, and config sources
//! - [`extractor`] - FHIRPath-based value extraction from resources
//! - [`converters`] - Conversion between FHIRPath results and index values
//! - [`composite_value`] - Splitting composite search values and the arity gate
//! - [`date_value`] - The shared grammar, precision range and prefix mapping for date search values
//! - [`writer`] - Trait for writing extracted values to search indexes
//! - [`reindex`] - $reindex operation for rebuilding search indexes
//! - [`errors`] - Search-specific error types
//!
//! # Search Parameter Lifecycle
//!
//! ```text
//! 1. POST /SearchParameter (status: active)
//!    └── Registry updated
//!    └── New resources indexed with this parameter
//!    └── Existing resources NOT indexed (require $reindex)
//!
//! 2. $reindex operation
//!    └── Indexes existing resources for new/changed SearchParameters
//!    └── Can target specific resource types or all
//!
//! 3. PUT /SearchParameter (status: retired)
//!    └── Parameter no longer usable in searches
//!    └── Index entries remain (can be cleaned up later)
//!
//! 4. DELETE /SearchParameter
//!    └── Parameter removed from registry
//!    └── Index entries deleted
//! ```
//!
//! # Three Sources of SearchParameter Definitions
//!
//! 1. **Embedded Standard Parameters**: Built-in R4/R5/R6 standard search
//!    parameters (bundled at compile time)
//! 2. **Stored SearchParameter Resources**: Custom parameters POSTed to
//!    the server (persisted in database)
//! 3. **Runtime Configuration**: Optional config file for server-specific
//!    customizations
//!
//! # Example
//!
//! ```ignore
//! use helios_persistence::search::{
//!     SearchParameterRegistry, SearchParameterLoader, SearchParameterExtractor,
//! };
//!
//! // Load and register parameters
//! let loader = SearchParameterLoader::new(FhirVersion::R4);
//! let mut registry = SearchParameterRegistry::new();
//! registry.load_all(&loader).await?;
//!
//! // Extract searchable values from a resource
//! let extractor = SearchParameterExtractor::new(Arc::new(registry), FhirVersion::R4);
//! let values = extractor.extract(&patient_json, "Patient")?;
//!
//! for value in values {
//!     println!("{}: {:?}", value.param_name, value.value);
//! }
//! ```

pub mod chain_resolver;
pub mod composite_value;
pub mod conditional;
pub mod converters;
pub mod date_value;
pub mod errors;
pub mod extractor;
pub mod implied_system;
pub mod in_resolver;
pub mod list_resolver;
pub mod loader;
pub mod metadata_modifier;
pub mod numeric_value;
pub mod range;
pub mod registry;
pub mod reindex;
pub mod reindex_freshness;
/// Shared by the writers that extract on a rayon pool; without either of
/// them it is dead code, which the single-backend clippy matrix refuses.
#[cfg(any(feature = "elasticsearch", feature = "mongodb"))]
pub(crate) mod reindex_prepare;
/// Only the SQLite, PostgreSQL and MongoDB sources split a type into id
/// ranges; an S3-only build would otherwise carry it as dead code.
#[cfg(any(feature = "sqlite", feature = "postgres", feature = "mongodb"))]
pub(crate) mod reindex_split;
mod reindex_stats;
pub mod seeder;
pub mod tenant_registries;
pub mod text_fold;
pub mod type_qualifier;
pub mod uri;
pub mod value_parser;
pub mod writer;

// Re-export main types
pub use chain_resolver::{
    ChainHopGuard, ChainResolveOptions, TerminologyExpander, TerminologyExpansion, chain_hop_types,
    infer_target_type, query_has_chains, resolve_chains, resolve_chains_with,
};
pub use composite_value::validate_composite_values;
pub use conditional::{
    build_conditional_parameters, build_conditional_query, build_conditional_query_from_pairs,
    parse_conditional_criteria,
};
pub use converters::{
    DateEnd, IMPLICIT_TOKEN_SYSTEM, IndexValue, QuantityHigh, ValueConverter,
    implicit_system_candidates,
};
pub use date_value::{
    ApproxMargin, DatePredicate, DateValueError, DateValueErrorReason, DateValuePrecision,
    FhirDateValue, OPEN_START, RangeCondition, RangePredicate, StorageResolution, indexed_end,
    indexed_range, open_end, open_start, parse_stored_date, validate_date_parameter,
    validate_date_values,
};
pub use errors::{ExtractionError, LoaderError, RegistryError, ReindexError};
pub use extractor::{
    ContainedExtraction, ExtractedValue, ExtractionFailure, SearchParameterExtractor,
};
pub use implied_system::{
    NO_TOKEN_SYSTEM, implied_code_system, narrow_implied_code_systems,
    narrow_parameter_implied_code_systems,
};
pub use in_resolver::{query_has_in, resolve_in, resolve_in_with};
pub use list_resolver::{MembershipGuard, query_has_list, resolve_list, resolve_list_with};
pub use loader::SearchParameterLoader;
pub use metadata_modifier::reject_unsupported_metadata_modifier;
pub use numeric_value::{
    FhirNumberValue, FhirQuantityValue, NumberValueError, NumberValueErrorReason,
    validate_numeric_parameter, validate_numeric_values,
};
pub use range::{
    Cmp, QUANTITY_OPEN_HIGH, QUANTITY_OPEN_LOW, QuantityBound, QuantityIntervalPredicate,
    SqlQuantityGroup, approx_range, canonical_range, implicit_precision, implicit_range,
    mapped_quantity_interval_predicate, quantity_interval_predicate, sql_quantity_groups,
};
pub use registry::{
    RegistryUpdate, SearchParameterDefinition, SearchParameterRegistry, SearchParameterSource,
    SearchParameterStatus, fallback_param_type, resolve_param_targets, resolve_param_type,
};
pub use reindex::{
    DEFERRED_REINDEX_BATCH_SIZE, DeferredReindexLedger, MAX_AUTO_REINDEX_STREAMS, ReindexCoverage,
    ReindexIdRange, ReindexOnFinish, ReindexOperation, ReindexPageStats, ReindexProgress,
    ReindexProgressError, ReindexRequest, ReindexSource, ReindexStatus, ReindexTarget,
    ReindexTypeProgress, ReindexTypeStatus, ReindexableStorage, ResourcePage, ResourceRef,
    SkippedResource, auto_reindex_streams, interrupted as interrupted_reindex_job,
};
pub use reindex_freshness::{
    IndexSignatures, PendingChange, PendingIndex, PendingType, ReindexFreshness, SpChangeKind,
};
pub use seeder::{
    SeedOutcome, seed_spec_compartment_definitions, seed_spec_search_parameters,
    seed_tenant_conformance,
};
pub use tenant_registries::{
    InvalidateListener, ReleaseBaseBuilder, StoredParamLoader, TenantReleaseResolver,
    TenantSearchRegistries,
};
pub use text_fold::fold_text;
pub use type_qualifier::ResourceTypeScope;
pub use uri::compute_parent_uris;
pub use value_parser::{
    EMPTY_VALUE_REASON, has_empty_value, modifier_requires_terminology, param_requires_terminology,
    parse_typed_values, split_unescaped_commas, validate_modifier, validate_value_presence,
};
pub use writer::SearchIndexWriter;

/// Whether `type_name` is a resource type of `version` (exact, case-sensitive).
fn is_resource_type_of(version: helios_fhir::FhirVersion, type_name: &str) -> bool {
    use helios_fhir::FhirResourceTypeProvider as _;
    match version {
        #[cfg(feature = "R4")]
        helios_fhir::FhirVersion::R4 => helios_fhir::r4::Resource::is_resource_type(type_name),
        #[cfg(feature = "R4B")]
        helios_fhir::FhirVersion::R4B => helios_fhir::r4b::Resource::is_resource_type(type_name),
        #[cfg(feature = "R5")]
        helios_fhir::FhirVersion::R5 => helios_fhir::r5::Resource::is_resource_type(type_name),
        #[cfg(feature = "R6")]
        helios_fhir::FhirVersion::R6 => helios_fhir::r6::Resource::is_resource_type(type_name),
    }
}

/// Adds to a registry loaded for the server's `default` release the spec
/// SearchParameters of every other enabled release — for the resource types
/// `default` does not have (R4B's SubscriptionTopic, SubscriptionStatus,
/// Citation, … next to R4), so an endpoint of that release (FHIR server
/// manager) can search them. Types both releases have keep `default`'s
/// definitions, so the default release searches exactly as before. Returns
/// the number of parameters added; a missing spec file adds none.
pub fn register_other_release_params(
    registry: &mut SearchParameterRegistry,
    data_dir: &std::path::Path,
    default: helios_fhir::FhirVersion,
) -> usize {
    let mut added = 0;
    for &version in helios_fhir::FhirVersion::enabled_versions() {
        if version == default {
            continue;
        }
        let loader = SearchParameterLoader::new(version);
        let params = match loader.load_from_spec_file(data_dir) {
            Ok(params) => params,
            Err(e) => {
                tracing::debug!(release = %version, error = %e, "no spec SearchParameters for this release");
                continue;
            }
        };
        for mut param in params {
            param
                .base
                .retain(|t| !is_resource_type_of(default, t) && is_resource_type_of(version, t));
            if param.base.is_empty() {
                continue;
            }
            if registry.register(param).is_ok() {
                added += 1;
            }
        }
    }
    added
}

/// The base registry of one release: its embedded fallbacks, its spec
/// SearchParameters and the custom definitions of `data_dir` — what a
/// backend loads for its default release, for an endpoint of another
/// release (an R5 endpoint next to the R4 default) to index and search with
/// its own release's expressions.
pub fn build_release_registry(
    version: helios_fhir::FhirVersion,
    data_dir: &std::path::Path,
) -> SearchParameterRegistry {
    let loader = SearchParameterLoader::new(version);
    let mut registry = SearchParameterRegistry::new();
    let mut count = 0usize;
    for params in [
        loader.load_embedded().ok(),
        loader.load_from_spec_file(data_dir).ok(),
        loader
            .load_custom_from_directory_with_files(data_dir)
            .ok()
            .map(|(p, _)| p),
    ]
    .into_iter()
    .flatten()
    {
        for mut param in params {
            // R5's multi-base canonical parameters (`CanonicalResource-url`,
            // 34 bases) overlap the embedded per-type fallbacks
            // (`Library-url`): keep the fallback for those bases and register
            // the rest, rather than losing `url` / `version` everywhere.
            loop {
                match registry.register(param.clone()) {
                    Ok(()) => {
                        count += 1;
                        break;
                    }
                    Err(RegistryError::DuplicateCode { base, .. }) if param.base.len() > 1 => {
                        param.base.retain(|b| *b != base);
                    }
                    Err(_) => break,
                }
            }
        }
    }
    tracing::info!(
        release = %version,
        params = count,
        "SearchParameter registry of an endpoint release initialized"
    );
    registry
}

/// A [`ReleaseBaseBuilder`] over [`build_release_registry`] for `data_dir`.
pub fn release_base_builder(data_dir: std::path::PathBuf) -> ReleaseBaseBuilder {
    std::sync::Arc::new(move |version| build_release_registry(version, &data_dir))
}

#[cfg(all(test, feature = "R5"))]
mod release_registry_tests {
    /// The R5 registry holds R5's definitions of shared and R5-only types,
    /// including the multi-base canonical-resource parameters.
    #[test]
    fn the_r5_registry_has_r5_definitions() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let reg = super::build_release_registry(helios_fhir::FhirVersion::R5, &data);
        for (base, code) in [
            ("CodeSystem", "url"),
            ("ActorDefinition", "url"),
            ("ActorDefinition", "type"),
            ("CodeSystem", "version"),
            ("Subscription", "topic"),
        ] {
            assert!(reg.get_param(base, code).is_some(), "{base}?{code}");
        }
        let code = reg.get_param("MedicationRequest", "code").unwrap();
        assert!(
            code.expression.contains("medication.concept"),
            "{}",
            code.expression
        );
    }
}
