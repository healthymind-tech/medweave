//! Trait definition for FHIR CodeSystem operations.
//!
//! Backends implement [`CodeSystemOperations`] to provide concept lookup,
//! code validation, and subsumption testing over their stored code systems.
#![allow(dead_code)]

use async_trait::async_trait;
use helios_persistence::tenant::TenantContext;

use crate::error::HtsError;
use crate::types::{
    LookupRequest, LookupResponse, PropertyValue, ResourceSearchQuery, SubsumesRequest,
    SubsumesResponse, ValidateCodeRequest, ValidateCodeResponse,
};

/// Operations on FHIR CodeSystem resources.
///
/// Backends implement this trait to provide `$lookup`, `$validate-code`,
/// and `$subsumes` over their stored code systems.
#[async_trait]
pub trait CodeSystemOperations: Send + Sync {
    /// Look up a concept by code within a named code system.
    ///
    /// Returns the concept display, properties, and designations.
    /// Returns [`HtsError::NotFound`] if the code system or code does not exist.
    async fn lookup(
        &self,
        ctx: &TenantContext,
        req: LookupRequest,
    ) -> Result<LookupResponse, HtsError>;

    /// Check whether a code is valid in a code system.
    ///
    /// Returns `result = true` with display on success, or `result = false`
    /// with a diagnostic message when the code is absent.
    async fn validate_code(
        &self,
        ctx: &TenantContext,
        req: ValidateCodeRequest,
    ) -> Result<ValidateCodeResponse, HtsError>;

    /// Search for CodeSystem resources matching the given query parameters.
    ///
    /// Returns a list of FHIR CodeSystem JSON values (full resource if available,
    /// otherwise a minimal synthetic resource built from the stored columns).
    /// Returns an empty `Vec` when no resources match.
    async fn search(
        &self,
        ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError>;

    /// [`Self::search`] for an operation that needs the stored CodeSystem it
    /// works on. One request asks for the same resource several times, so a
    /// backend may answer from memory, as fresh as its other caches.
    async fn find_stored(
        &self,
        ctx: &TenantContext,
        query: ResourceSearchQuery,
    ) -> Result<Vec<serde_json::Value>, HtsError> {
        self.search(ctx, query).await
    }

    /// Count the CodeSystem resources matching `query`, ignoring `_count` and
    /// `_offset`. Used for `Bundle.total` and `_summary=count`.
    async fn count(&self, ctx: &TenantContext, query: ResourceSearchQuery)
    -> Result<u64, HtsError>;

    /// Test the subsumption relationship between two codes.
    ///
    /// Returns one of: `equivalent`, `subsumes`, `subsumed-by`, `not-subsumed`.
    /// Returns [`HtsError::NotSupported`] if the backend does not implement
    /// hierarchy navigation (e.g., when hierarchy data was not imported).
    async fn subsumes(
        &self,
        ctx: &TenantContext,
        req: SubsumesRequest,
    ) -> Result<SubsumesResponse, HtsError>;

    /// Return the stored `version` value for the CodeSystem with the given URL.
    ///
    /// Used by `$expand` to populate `expansion.parameter[].used-codesystem`
    /// entries with the canonical `<url>|<version>` form. Returns `Ok(None)`
    /// when the system is unknown or carries no version.
    async fn code_system_version_for_url(
        &self,
        ctx: &TenantContext,
        url: &str,
    ) -> Result<Option<String>, HtsError>;

    /// Cheap existence check for a CodeSystem by canonical URL.
    ///
    /// Hot-path helper for `$validate-code`: previously this fact was
    /// derived from a `search(url=Some(url), count=Some(1))` call which
    /// pulls the entire `resource_json` blob (multi-MB for SNOMED/LOINC)
    /// just to read `.is_empty()`. The default implementation preserves
    /// that legacy behaviour so backends that do not override the method
    /// keep working; high-throughput backends should override with a
    /// `SELECT EXISTS(...)` query and a per-instance cache (see the SQLite
    /// implementation).
    async fn code_system_exists(&self, ctx: &TenantContext, url: &str) -> Result<bool, HtsError> {
        let hits = self
            .search(
                ctx,
                ResourceSearchQuery {
                    url: Some(url.to_string()),
                    count: Some(1),
                    ..Default::default()
                },
            )
            .await?;
        Ok(!hits.is_empty())
    }

    /// Return the stored `language` value for the CodeSystem with the given URL.
    ///
    /// Hot-path helper for `$lookup`: previously this fact was extracted via a
    /// full `search()` call that read and parsed the entire `resource_json`
    /// blob (multi-MB for SNOMED/LOINC). This method runs a single
    /// `json_extract(resource_json, '$.language')` query and the result is
    /// memoised in a process-wide cache that is invalidated whenever the
    /// `code_systems` table is written. Returns `Ok(None)` when the system
    /// is unknown or carries no `language` field.
    async fn code_system_language(
        &self,
        ctx: &TenantContext,
        url: &str,
    ) -> Result<Option<String>, HtsError> {
        let _ = (ctx, url);
        Ok(None)
    }

    /// Return `true` when the CodeSystem at `url` (optionally pinned to
    /// `version`) declares `hierarchyMeaning = "is-a"` AND actually carries
    /// parent/child edges.
    ///
    /// Drives `$expand`'s default-nesting decision: when a request omits both
    /// `excludeNested` and `hierarchical`, the FHIR default is a tree-shaped
    /// expansion mirroring the CodeSystem's is-a hierarchy (tx.fhir.org
    /// behaviour, pinned by the IG `version/vs-expand-versionless` fixture).
    /// We only auto-nest for genuine is-a hierarchies; code systems whose
    /// nesting means something else (`grouped-by`, `part-of`, or an absent
    /// `hierarchyMeaning`) stay flat. Returns `Ok(false)` for unknown systems.
    /// The default implementation returns `Ok(false)` so backends that don't
    /// model hierarchy degrade to flat expansions.
    async fn code_system_is_hierarchical(
        &self,
        ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
    ) -> Result<bool, HtsError> {
        let _ = (ctx, url, version);
        Ok(false)
    }

    /// The stored spelling of `code` in the CodeSystem `url` (at `version`),
    /// when that system is case-insensitive (`caseSensitive: false`) and
    /// defines the code in another case. `None` otherwise; only asked once
    /// the code as given was not found.
    async fn stored_spelling(
        &self,
        ctx: &TenantContext,
        url: &str,
        version: Option<&str>,
        code: &str,
    ) -> Result<Option<String>, HtsError> {
        let _ = (ctx, url, version, code);
        Ok(None)
    }

    /// `$hm-explore` (HealthyMind): the console explorers' paged reads
    /// (see [`crate::explore`]). The default answers 501.
    async fn explore(
        &self,
        _ctx: &TenantContext,
        _req: &crate::explore::ExploreRequest,
    ) -> Result<serde_json::Value, HtsError> {
        Err(HtsError::NotSupported(
            "$hm-explore is not implemented by this backend".into(),
        ))
    }

    /// The in-memory SNOMED CT concept model of `url` (at `version`, the
    /// latest when unpinned), built on first use; `None` when the system has
    /// no stored concept model. The default has none.
    async fn snomed_model(
        &self,
        _ctx: &TenantContext,
        _url: &str,
        _version: Option<&str>,
    ) -> Result<Option<std::sync::Arc<crate::snomed::SnomedModel>>, HtsError> {
        Ok(None)
    }

    /// The stored SNOMED CT concept rows of `codes` (status, definition
    /// status, effective time, module, description terms). The default has
    /// none.
    async fn snomed_concepts(
        &self,
        _ctx: &TenantContext,
        _url: &str,
        _version: Option<&str>,
        _codes: &[String],
    ) -> Result<std::collections::HashMap<String, crate::snomed::ConceptInfo>, HtsError> {
        Ok(std::collections::HashMap::new())
    }

    /// A read of the NDC tables ([`crate::ndc::store`]). The default keeps
    /// none.
    async fn ndc_query(
        &self,
        _ctx: &TenantContext,
        _q: crate::ndc::NdcQuery,
    ) -> Result<crate::ndc::NdcAnswer, HtsError> {
        Ok(crate::ndc::NdcAnswer::NoStore)
    }

    /// Batch-fetch designations for a list of concept codes in the given
    /// CodeSystem URL. Returns a map from code → list of designations. Codes
    /// with no designations may be omitted from the result. Used by `$expand`
    /// to populate `expansion.contains[].designation` when the caller asks
    /// for `includeDesignations=true`.
    async fn concept_designations(
        &self,
        ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<ConceptDesignation>>, HtsError>;

    /// Batch-fetch values of named properties for a list of concept codes.
    /// Used by `$expand` to populate `expansion.contains[].property[]` when
    /// the caller passed a `property` parameter naming which properties to
    /// surface. Returns typed properties grouped by concept code.
    async fn concept_property_values(
        &self,
        ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
        properties: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<PropertyValue>>, HtsError>;

    /// Look up the `(is_abstract, inactive)` flags for a batch of concept codes
    /// in the given CodeSystem URL.
    ///
    /// Used by `$expand` to populate `expansion.contains[].abstract` (driven
    /// by the FHIR `notSelectable` concept-property) and
    /// `expansion.contains[].inactive` (driven by the `status` property having
    /// the value `retired` or `inactive`). Note that `deprecated` codes are
    /// NOT inactive — per the FHIR concept-properties IG they're discouraged
    /// but still selectable.
    ///
    /// Returns a map from code → flags. Codes with neither flag set may be
    /// omitted from the result.
    async fn concept_expansion_flags(
        &self,
        ctx: &TenantContext,
        system_url: &str,
        codes: &[String],
    ) -> Result<std::collections::HashMap<String, ConceptExpansionFlags>, HtsError>;

    /// Resolve a supplement CS canonical URL to the (system_url, version)
    /// pair stored on the supplement resource itself.
    ///
    /// Returns `Ok(Some((url, Some(version))))` when the supplement is stored
    /// and is a `content=supplement` CodeSystem, `Ok(None)` when no such
    /// supplement exists. The default implementation returns `Ok(None)` so
    /// backends without supplement support degrade silently.
    async fn supplement_target(
        &self,
        _ctx: &TenantContext,
        _supplement_url: &str,
    ) -> Result<Option<SupplementInfo>, HtsError> {
        Ok(None)
    }

    /// Every stored supplement (`content=supplement`) whose `supplements`
    /// field names `system_url` (bare or `|version`-qualified), one entry per
    /// supplement canonical URL (the preferred version when several are
    /// stored). Drives the automatic supplement application in `$lookup` /
    /// `$expand` (`HTS_AUTO_SUPPLEMENTS`).
    ///
    /// Default implementation returns an empty list.
    async fn supplements_for_system(
        &self,
        _ctx: &TenantContext,
        _system_url: &str,
    ) -> Result<Vec<SupplementInfo>, HtsError> {
        Ok(Vec::new())
    }

    /// Batch-fetch designations contributed by named CodeSystem supplements.
    ///
    /// Mirrors [`Self::concept_designations`] but reads from CSes whose URLs
    /// are listed in `supplement_urls`. Each returned designation is tagged
    /// with `source = "url|version"` so callers can emit the FHIR
    /// `designation.source` part on `$lookup` responses (per IG fixture
    /// `parameters-lookup-supplement-good`).
    ///
    /// Default implementation returns an empty map so backends without
    /// supplement support behave as if no supplement data exists.
    async fn supplement_designations(
        &self,
        _ctx: &TenantContext,
        _supplement_urls: &[String],
        _codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<ConceptDesignation>>, HtsError> {
        Ok(std::collections::HashMap::new())
    }

    /// Batch-fetch concept-property values contributed by named CodeSystem
    /// supplements. Mirrors [`Self::concept_property_values`] but for
    /// supplement CodeSystems. Returns typed properties grouped by concept
    /// code, preserving each supplement's stored value type.
    async fn supplement_property_values(
        &self,
        _ctx: &TenantContext,
        _supplement_urls: &[String],
        _codes: &[String],
        _properties: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<PropertyValue>>, HtsError> {
        Ok(std::collections::HashMap::new())
    }

    /// Fetch the raw `concept[]` JSON entries for a list of codes from the
    /// base CodeSystem identified by `system_url`. Returns the entries as
    /// stored in the CodeSystem's `resource_json` so callers can read
    /// `extension[]`, `designation[].extension[]`, and `property[]` arrays
    /// that aren't otherwise broken out into the schema.
    ///
    /// Default implementation returns an empty map so backends without
    /// resource_json access degrade silently.
    async fn concept_resource_entries(
        &self,
        _ctx: &TenantContext,
        _system_url: &str,
        _codes: &[String],
    ) -> Result<std::collections::HashMap<String, serde_json::Value>, HtsError> {
        Ok(std::collections::HashMap::new())
    }

    /// Same as [`Self::concept_resource_entries`] but for supplement
    /// CodeSystems. `supplement_urls` are the canonical URLs of stored
    /// `content=supplement` CodeSystems whose concept entries should be
    /// surfaced.
    ///
    /// Default implementation returns an empty map.
    async fn supplement_concept_entries(
        &self,
        _ctx: &TenantContext,
        _supplement_urls: &[String],
        _codes: &[String],
    ) -> Result<std::collections::HashMap<String, Vec<serde_json::Value>>, HtsError> {
        Ok(std::collections::HashMap::new())
    }
}

/// Resolved supplement metadata returned by
/// [`CodeSystemOperations::supplement_target`].
///
/// `target_url` is the URL of the base CodeSystem the supplement modifies
/// (read from the supplement's `CodeSystem.supplements` field).
/// `supplement_canonical` is the supplement's own canonical, ready to drop
/// into a `used-supplement` parameter (`"url|version"` when version is
/// available).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SupplementInfo {
    pub target_url: String,
    pub supplement_canonical: String,
    /// The version of the supplemented code system the supplement is
    /// pinned to (`CodeSystem.supplements` = `url|version`), if any.
    pub target_version: Option<String>,
    /// `codesystem-supplement-type` (`lang-pack`, `extension-codes`, …).
    pub kind: Option<String>,
    /// Used whether or not it is referenced: a `lang-pack` or
    /// `extension-codes` supplement with `codesystem-supplement-global`.
    pub global: bool,
    /// `CodeSystem.caseSensitive` as the supplement states it, if it does.
    pub case_sensitive: Option<bool>,
}

impl SupplementInfo {
    /// Fill the metadata read from the stored supplement: its `supplements`
    /// canonical, its `extension` array (JSON text) and its `caseSensitive`.
    pub fn with_meta(
        mut self,
        supplements: Option<&str>,
        extension_json: Option<&str>,
        case_sensitive: Option<bool>,
    ) -> Self {
        self.target_version = supplements
            .and_then(|s| s.split_once('|'))
            .map(|(_, v)| v.to_owned())
            .filter(|v| !v.is_empty());
        let ext: Vec<serde_json::Value> = extension_json
            .and_then(|t| serde_json::from_str(t).ok())
            .unwrap_or_default();
        let find = |url: &str| {
            ext.iter()
                .find(|e| e.get("url").and_then(|u| u.as_str()) == Some(url))
        };
        self.kind = find("http://hl7.org/fhir/StructureDefinition/codesystem-supplement-type")
            .and_then(|e| e.get("valueCode").or_else(|| e.get("valueString")))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        self.global = matches!(self.kind.as_deref(), Some("lang-pack" | "extension-codes"))
            && find("http://hl7.org/fhir/StructureDefinition/codesystem-supplement-global")
                .and_then(|e| e.get("valueBoolean"))
                .and_then(|v| v.as_bool())
                == Some(true);
        self.case_sensitive = case_sensitive;
        self
    }

    /// The supplement's own canonical URL, without `|version`.
    pub fn url(&self) -> &str {
        self.supplement_canonical
            .split('|')
            .next()
            .unwrap_or(&self.supplement_canonical)
    }
}

/// Per-concept flags surfaced in `expansion.contains[]`.
///
/// Both fields default to `false`; `Some(true)` means the flag should appear.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ConceptExpansionFlags {
    pub is_abstract: bool,
    pub inactive: bool,
}

/// A single designation row for a concept (translation or alternate label).
///
/// `source` is the CodeSystem URL (with optional `|version`) that contributed
/// this designation. For designations defined in the base CodeSystem itself
/// `source` is left as `None`; for designations supplied by an applied
/// CodeSystem supplement (`useSupplement`) `source` is set so the operations
/// layer can emit a `designation.source` part on `$lookup` responses (per IG
/// fixture `parameters-lookup-supplement-good`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConceptDesignation {
    pub language: Option<String>,
    pub use_system: Option<String>,
    pub use_code: Option<String>,
    pub value: String,
    /// CodeSystem URL (`url|version` when known) of the CS row that produced
    /// this designation. `None` for the base CodeSystem; populated when the
    /// designation comes from an applied supplement.
    pub source: Option<String>,
}
