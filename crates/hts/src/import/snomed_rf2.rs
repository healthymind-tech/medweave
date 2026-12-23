//! SNOMED CT RF2 importer.
//!
//! Reads a SNOMED CT RF2 distribution ZIP and imports active concepts,
//! preferred terms, and `Is-a` hierarchy edges into the HTS normalized schema.
//!
//! All active descriptions — in every language present in the archive,
//! including per-language description files shipped by national editions —
//! are imported as FHIR `concept.designation` entries tagged with the RF2
//! `languageCode` and a `use` Coding carrying the SNOMED description type
//! (FSN / synonym). Language reference sets are consulted to pick the
//! preferred synonym for the concept `display` (US English, then GB English)
//! and to emit `preferredForLanguage` designations for every
//! refset-preferred synonym — tagged with the synonym's bare RF2 language
//! and, for the known national-edition refsets, a BCP-47 dialect tag
//! (`en-US`, `da-DK`, `fr-CA`, …) — so `displayLanguage` /
//! `Accept-Language` requests resolve to the right term in any language.
//!
//! The imported language set can be restricted via [`LanguageFilter`]
//! (`HTS_IMPORT_LANGUAGES` / `--languages`); excluded per-language
//! Description and Language-refset files are skipped without being parsed,
//! and English is always retained.
//!
//! # ⚠️  LICENSE REQUIRED
//!
//! Real SNOMED CT data requires a license from SNOMED International.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

use helios_persistence::tenant::TenantContext;
use zip::ZipArchive;

use crate::error::HtsError;
use crate::import::BundleImportBackend;
use crate::import::ImportStats;
use crate::import::LanguageFilter;
use crate::import::bundle_builder::{
    BuilderConcept, BuilderDesignation, BuilderProperty, CodeSystemMeta, build_parsed_code_system,
};

// ── SNOMED CT constants ───────────────────────────────────────────────────────

pub(crate) const SNOMED_URL: &str = "http://snomed.info/sct";
pub(crate) const SNOMED_ID: &str = "snomed-ct";
/// Prefix of the canonical URL of an association-refset ConceptMap; the
/// refset id follows it.
pub(crate) const SNOMED_ASSOC_MAP_URL_PREFIX: &str = "http://snomed.info/sct?fhir_cm=";
/// Prefix of the id of an association-refset ConceptMap; the refset id
/// follows it.
pub(crate) const SNOMED_ASSOC_MAP_ID_PREFIX: &str = "snomed-assoc-";
const SNOMED_NAME: &str = "SNOMED_CT";
const SNOMED_TITLE: &str = "SNOMED CT";

const TYPE_FSN: &str = "900000000000003001";
const TYPE_SYNONYM: &str = "900000000000013009";
const IS_A_TYPE: &str = "116680003";

/// Language refset acceptability: preferred.
const ACCEPTABILITY_PREFERRED: &str = "900000000000548007";
/// US English language refset.
const REFSET_EN_US: &str = "900000000000509007";
/// GB English language refset.
const REFSET_EN_GB: &str = "900000000000508004";
/// Known language refsets with their BCP-47 dialect tags, covering the
/// published national-edition refsets. SCTIDs follow the dialect map shipped
/// by SNOMED International's Snowstorm server (`search.dialect.config.*`).
/// Refsets whose tag would add nothing over the description's own RF2
/// `languageCode` (e.g. the bare-`de` German refset) are intentionally
/// absent — every refset-preferred synonym already receives a
/// `preferredForLanguage` designation in its bare language.
const LANG_REFSET_DIALECTS: &[(&str, &str)] = &[
    (REFSET_EN_US, "en-US"),
    (REFSET_EN_GB, "en-GB"),
    ("554461000005103", "da-DK"),
    ("32570271000036106", "en-AU"),
    ("19491000087109", "en-CA"),
    ("21000220103", "en-IE"),
    ("271000210107", "en-NZ"),
    ("5641000179103", "es-UY"),
    ("71000181105", "et-EE"),
    ("21000172104", "fr-BE"),
    ("20581000087109", "fr-CA"),
    ("10031000315102", "fr-FR"),
    ("61000202103", "nb-NO"),
    ("91000202106", "nn-NO"),
    ("31000172101", "nl-BE"),
    ("31000146106", "nl-NL"),
    ("46011000052107", "sv-SE"),
];

/// FHIR designation-use system for `preferredForLanguage` (matches the
/// coding the `$expand` displayLanguage swap emits).
const HL7_TERM_MAINT_INFRA: &str = "http://terminology.hl7.org/CodeSystem/hl7TermMaintInfra";

/// Map from concept code to a list of `(type_id, destination_code)` pairs.
type RoleProps = HashMap<String, Vec<(String, String)>>;

/// Known SNOMED association refset IDs with their FHIR equivalence codes.
/// Each entry is (refset_id, fhir_equivalence, label_for_logging).
const ASSOC_REFSET_EQUIVALENCES: &[(&str, &str, &str)] = &[
    ("900000000000526001", "replaced-by", "REPLACED_BY"),
    ("900000000000527005", "equal", "SAME_AS"),
    ("900000000000528000", "wider", "WAS_A"),
    ("900000000000523009", "inexact", "POSSIBLY_EQUIVALENT_TO"),
];

// ── Public entry point ────────────────────────────────────────────────────────

/// One active RF2 description row.
#[derive(Debug, Clone)]
struct ParsedDescription {
    desc_id: String,
    concept_id: String,
    language: String,
    type_id: String,
    term: String,
}

/// Owned designation, converted to a borrowed [`BuilderDesignation`] per batch.
#[derive(Debug, Clone)]
struct OwnedDesignation {
    /// BCP-47 tag — RF2 `languageCode` (`en`, `de`, …) or a dialect tag
    /// (`en-US`) for language-refset-preferred synonyms.
    language: String,
    use_system: &'static str,
    /// SNOMED description type id, or `preferredForLanguage`.
    use_code: String,
    value: String,
}

/// Display term plus designations for one concept.
#[derive(Debug, Clone, Default)]
struct ConceptTerms {
    display: String,
    designations: Vec<OwnedDesignation>,
}

#[derive(Debug)]
struct SnomedParseResult {
    /// What the in-memory concept model is built from.
    model: crate::snomed::ModelImport,
    /// concept id → display term + designations.
    concept_terms: HashMap<String, ConceptTerms>,
    /// Ids of the inactive concepts among `concept_terms`.
    inactive_concepts: HashSet<String>,
    /// (child, parent) is-a edges.
    is_a_edges: Vec<(String, String)>,
    /// source_concept_id → Vec<(type_id, destination_concept_id)> for non-IS_A relationships.
    role_relationships: RoleProps,
    /// refset_id → Vec<(source_concept_id, target_concept_id)> from association refset files.
    association_refsets: RoleProps,
    /// Active Simple refset members as `(refset_id, referenced_component_id)`.
    refset_members: Vec<(String, String)>,
    release_version: Option<String>,
    parse_errors: Vec<String>,
}

/// Import a SNOMED CT RF2 distribution ZIP through the given backend.
///
/// `languages` restricts which description languages are ingested as
/// designations (see [`LanguageFilter`]). English descriptions are always
/// retained because concept display selection and the `en-US`/`en-GB`
/// preference chain depend on them.
pub async fn import_snomed_rf2(
    backend: &dyn BundleImportBackend,
    ctx: &TenantContext,
    path: &Path,
    batch_size: usize,
    dry_run: bool,
    languages: &LanguageFilter,
) -> Result<ImportStats, HtsError> {
    const FORMAT: &str = "snomed-rf2";
    let batch_size = batch_size.max(1);

    let path_owned = path.to_path_buf();
    let languages = languages.clone();
    let parsed = tokio::task::spawn_blocking(move || -> Result<SnomedParseResult, HtsError> {
        let Rf2Paths {
            concepts: concept_paths,
            descriptions: desc_paths,
            relationships: rel_paths,
            association_refsets: assoc_refset_paths,
            language_refsets: lang_refset_paths,
            simple_refsets: simple_refset_paths,
            module_dependencies,
            concrete_values,
            mrcm_domain,
            mrcm_range,
            other_refsets,
            identifiers,
        } = find_rf2_paths(&path_owned, &languages)?;

        tracing::info!(
            concept_files = ?concept_paths,
            description_files = desc_paths.len(),
            relationship_files = ?rel_paths,
            assoc_refset_files = assoc_refset_paths.len(),
            lang_refset_files = lang_refset_paths.len(),
            simple_refset_files = simple_refset_paths.len(),
            "Located RF2 files in archive"
        );

        let mut parse_errors: Vec<String> = Vec::new();
        let mut modules: HashMap<String, u64> = HashMap::new();

        // An edition can carry its extension's content in files of its own next
        // to the International ones; every file is read, an extension's state
        // of a concept winning over the International one (`extensions_last`).
        let (active_concepts, inactive_concepts) = {
            let mut active: HashSet<String> = HashSet::new();
            let mut inactive: HashSet<String> = HashSet::new();
            for concept_path in &concept_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(concept_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open concept file: {e}"))
                })?;
                let (a, i) = parse_concepts(BufReader::new(entry), &mut parse_errors, &mut modules);
                for id in &a {
                    inactive.remove(id);
                }
                for id in &i {
                    active.remove(id);
                }
                active.extend(a);
                inactive.extend(i);
            }
            (active, inactive)
        };
        // Inactive concepts are imported too (marked inactive) so a retired
        // code is reported as inactive rather than unknown; they take part in
        // no relationship.
        let known_concepts: HashSet<String> =
            active_concepts.union(&inactive_concepts).cloned().collect();

        let concept_terms = {
            let mut by_desc_id: HashMap<String, (usize, ParsedDescription)> = HashMap::new();
            let mut next_order = 0usize;
            for desc_path in &desc_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(desc_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open description file: {e}"))
                })?;
                parse_descriptions(
                    BufReader::new(entry),
                    &known_concepts,
                    &languages,
                    &mut next_order,
                    &mut by_desc_id,
                    &mut parse_errors,
                );
            }

            let mut preferred_in: HashMap<String, HashSet<String>> = HashMap::new();
            for refset_path in &lang_refset_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(refset_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open language refset file: {e}"))
                })?;
                parse_language_refsets(BufReader::new(entry), &mut preferred_in, &mut parse_errors);
            }

            build_concept_terms(by_desc_id, &preferred_in, &known_concepts)
        };

        let (is_a_edges, role_relationships) = {
            let mut edges: Vec<(String, String)> = Vec::new();
            let mut roles: RoleProps = HashMap::new();
            for rel_path in &rel_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(rel_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open relationship file: {e}"))
                })?;
                let (e, r) =
                    parse_relationships(BufReader::new(entry), &active_concepts, &mut parse_errors);
                edges.extend(e);
                for (source, props) in r {
                    roles.entry(source).or_default().extend(props);
                }
            }
            if rel_paths.len() > 1 {
                let mut seen: HashSet<(String, String)> = HashSet::with_capacity(edges.len());
                edges.retain(|e| seen.insert(e.clone()));
            }
            (edges, roles)
        };

        let association_refsets = {
            let mut merged: RoleProps = HashMap::new();
            for refset_path in &assoc_refset_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(refset_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open association refset file: {e}"))
                })?;
                let partial = parse_association_refsets(BufReader::new(entry), &mut parse_errors);
                for (refset_id, mappings) in partial {
                    merged.entry(refset_id).or_default().extend(mappings);
                }
            }
            merged
        };

        let refset_members = {
            let mut latest: HashMap<String, RefsetMemberRow> = HashMap::new();
            for refset_path in &simple_refset_paths {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(refset_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open simple refset file: {e}"))
                })?;
                parse_simple_refsets(BufReader::new(entry), &mut latest, &mut parse_errors);
            }
            active_members(latest)
        };

        let edition_module = {
            let mut dependencies = ModuleDependencies::default();
            for md_path in &module_dependencies {
                let mut zip = open_zip(&path_owned)?;
                let entry = zip.by_name(md_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open module dependency file: {e}"))
                })?;
                dependencies.read(BufReader::new(entry));
            }
            dependencies.edition_module()
        };
        // Descriptions, member rows and alternate identifiers for the
        // constraints that look at them (`crate::snomed::extras`).
        let mut components = crate::snomed::rf2_components::Rf2Components::default();
        {
            let read = |p: &str| -> Result<Vec<u8>, HtsError> {
                let mut zip = open_zip(&path_owned)?;
                let mut entry = zip.by_name(p).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open RF2 file {p}: {e}"))
                })?;
                let mut buf = Vec::new();
                std::io::Read::read_to_end(&mut entry, &mut buf)
                    .map_err(|e| HtsError::InvalidRequest(format!("Cannot read {p}: {e}")))?;
                Ok(buf)
            };
            for p in &desc_paths {
                components.read_descriptions(read(p)?.as_slice());
            }
            for p in &lang_refset_paths {
                components.read_language(read(p)?.as_slice());
            }
            for p in simple_refset_paths
                .iter()
                .chain(&assoc_refset_paths)
                .chain(&mrcm_domain)
                .chain(&mrcm_range)
                .chain(&other_refsets)
            {
                components.read_members(p, read(p)?.as_slice());
            }
            for p in &identifiers {
                components.read_identifiers(read(p)?.as_slice());
            }
        }
        let mut refset_members = refset_members;
        refset_members.extend(components.concept_members(&known_concepts));
        refset_members.sort();
        refset_members.dedup();
        let model = {
            let open = |_: &str| open_zip(&path_owned);
            let mut metas = HashMap::new();
            for concept_path in &concept_paths {
                let mut zip = open(concept_path)?;
                let entry = zip.by_name(concept_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open concept file: {e}"))
                })?;
                metas.extend(parse_concept_meta(BufReader::new(entry)));
            }
            let mut terms: HashMap<String, (String, bool, String, String)> = HashMap::new();
            for desc_path in &desc_paths {
                let mut zip = open(desc_path)?;
                let entry = zip.by_name(desc_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open description file: {e}"))
                })?;
                parse_description_terms(BufReader::new(entry), &mut terms);
            }
            let mut relationships = Vec::new();
            for rel_path in &rel_paths {
                let mut zip = open(rel_path)?;
                let entry = zip.by_name(rel_path).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open relationship file: {e}"))
                })?;
                relationships.extend(parse_model_relationships(
                    BufReader::new(entry),
                    &active_concepts,
                    false,
                ));
            }
            for cv in &concrete_values {
                let mut zip = open(cv)?;
                let entry = zip.by_name(cv).map_err(|e| {
                    HtsError::InvalidRequest(format!("Cannot open concrete values file: {e}"))
                })?;
                relationships.extend(parse_model_relationships(
                    BufReader::new(entry),
                    &active_concepts,
                    true,
                ));
            }
            let mut mrcm = Vec::new();
            for (kind, paths) in [("domain", &mrcm_domain), ("range", &mrcm_range)] {
                for p in paths {
                    let mut zip = open(p)?;
                    let entry = zip.by_name(p).map_err(|e| {
                        HtsError::InvalidRequest(format!("Cannot open MRCM file: {e}"))
                    })?;
                    mrcm.extend(parse_mrcm(BufReader::new(entry), kind));
                }
            }
            let mut model = build_model_import(metas, terms, relationships, mrcm);
            model.components = components.into_components(&known_concepts);
            model
        };
        // The extension's file (read last) names and dates the edition.
        let edition_path = concept_paths.last().map(String::as_str).unwrap_or("");
        let release_version =
            extract_release_date(edition_path).map(|date| match &edition_module {
                Some(module) => edition_uri(module, &date),
                None => edition_version(edition_path, &modules, date),
            });

        Ok(SnomedParseResult {
            model,
            concept_terms,
            inactive_concepts,
            is_a_edges,
            role_relationships,
            association_refsets,
            refset_members,
            release_version,
            parse_errors,
        })
    })
    .await
    .map_err(|e| HtsError::Internal(format!("SNOMED parser panicked: {e}")))??;

    let SnomedParseResult {
        model,
        concept_terms,
        inactive_concepts,
        is_a_edges,
        role_relationships,
        association_refsets,
        refset_members,
        release_version,
        parse_errors,
    } = parsed;

    let concept_count = concept_terms.len() as u32;
    let edge_count = is_a_edges.len();
    let role_count: usize = role_relationships.values().map(|v| v.len()).sum();
    let assoc_count: usize = association_refsets.values().map(|v| v.len()).sum();

    let mut stats = ImportStats {
        code_systems: 1,
        errors: parse_errors,
        ..Default::default()
    };

    if dry_run {
        stats.concepts = concept_count;
        eprintln!(
            "[{FORMAT}] dry-run — would import {concept_count} concepts, {edge_count} Is-a edges, \
             {role_count} role relationships, {assoc_count} association refset mappings, \
             {} simple refset members",
            refset_members.len()
        );
        return Ok(stats);
    }

    // Build child → parents map.
    let mut parents_of: HashMap<String, Vec<String>> = HashMap::new();
    for (child, parent) in &is_a_edges {
        parents_of
            .entry(child.clone())
            .or_default()
            .push(parent.clone());
    }

    let meta_version = release_version.clone().unwrap_or_else(|| "current".into());
    let meta = CodeSystemMeta {
        id: SNOMED_ID,
        url: SNOMED_URL,
        version: Some(&meta_version),
        name: Some(SNOMED_NAME),
        title: Some(SNOMED_TITLE),
        status: "active",
        content: "complete",
    };

    // Probe once before loading: a SNOMED edition is overwhelmingly the largest
    // designation source, so skipping the per-concept delete-before-reinsert on
    // a fresh load is the biggest single import win. Probe by canonical URL —
    // when no concepts exist yet this is a first-time load and every concept is
    // brand-new. A re-import (or a second edition sharing the URL) keeps the
    // safe replacement path. Probe failure falls back to the safe path.
    let fresh_load = !backend
        .code_system_has_concepts(ctx, SNOMED_URL)
        .await
        .unwrap_or(true);

    // Seed empty CodeSystem.
    let mut seed = build_parsed_code_system(&meta, &[]);
    seed.chunked = true;
    let seed_stats = backend.import_parsed(ctx, seed).await?;
    stats.code_systems = seed_stats.code_systems;
    stats.take_errors(seed_stats);

    let concept_list: Vec<(String, ConceptTerms)> = concept_terms.into_iter().collect();
    let total = concept_list.len();
    let total_batches = total.div_ceil(batch_size).max(1);

    for (i, chunk) in concept_list.chunks(batch_size).enumerate() {
        let extras_per: Vec<Vec<BuilderProperty<'_>>> = chunk
            .iter()
            .map(|(code, _)| {
                // Additional parent edges (beyond the first, which goes in parent_code).
                let parent_extras = parents_of
                    .get(code)
                    .map(|parents| {
                        parents
                            .iter()
                            .skip(1)
                            .map(|p| BuilderProperty {
                                code: "parent",
                                value_key: "valueCode",
                                value: p.as_str(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();

                // Non-IS_A role relationships stored as concept properties.
                let role_extras = role_relationships
                    .get(code)
                    .map(|roles| {
                        roles
                            .iter()
                            .map(|(type_id, dest_id)| BuilderProperty {
                                code: type_id.as_str(),
                                value_key: "valueCode",
                                value: dest_id.as_str(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();

                let inactive_extra = inactive_concepts.contains(code).then_some(BuilderProperty {
                    code: "inactive",
                    value_key: "valueBoolean",
                    value: "true",
                });

                [
                    parent_extras,
                    role_extras,
                    inactive_extra.into_iter().collect(),
                ]
                .concat()
            })
            .collect();

        let desig_sets: Vec<Vec<BuilderDesignation<'_>>> = chunk
            .iter()
            .map(|(_, terms)| {
                terms
                    .designations
                    .iter()
                    .map(|d| BuilderDesignation {
                        language: Some(d.language.as_str()),
                        use_system: Some(d.use_system),
                        use_code: Some(d.use_code.as_str()),
                        value: d.value.as_str(),
                    })
                    .collect()
            })
            .collect();

        let builder: Vec<BuilderConcept<'_>> = chunk
            .iter()
            .enumerate()
            .map(|(idx, (code, terms))| BuilderConcept {
                code: code.as_str(),
                display: Some(terms.display.as_str()).filter(|s| !s.is_empty()),
                parent_code: parents_of
                    .get(code)
                    .and_then(|p| p.first().map(|s| s.as_str())),
                extra_properties: extras_per[idx].as_slice(),
                designations: desig_sets[idx].as_slice(),
                ..Default::default()
            })
            .collect();

        let mut parsed = build_parsed_code_system(&meta, &builder);
        parsed.fresh_load = fresh_load;
        parsed.chunked = true;
        let chunk_stats = backend.import_parsed(ctx, parsed).await?;
        stats.take_errors(chunk_stats);
        stats.concepts += chunk.len() as u32;

        crate::import::progress::report_batch(i + 1, total_batches);
        eprintln!(
            "[{FORMAT}] concept batch {}/{total_batches} — +{} concepts (total: {})",
            i + 1,
            chunk.len(),
            stats.concepts
        );
    }

    // Simple reference set membership (ECL `^`, `?fhir_vs=refset/<id>`), and
    // the referenced components of the association reference sets (members
    // too: `^ 900000000000526001 |REPLACED BY|`).
    // Written even when empty so a re-import that drops a refset clears it.
    let mut refset_members = refset_members;
    for (refset_id, mappings) in &association_refsets {
        refset_members.extend(
            mappings
                .iter()
                .map(|(src, _)| (refset_id.clone(), src.clone())),
        );
    }
    let member_count = refset_members.len();
    let written = backend
        .import_refset_members(ctx, SNOMED_URL, Some(&meta_version), refset_members)
        .await?;
    if written > 0 || member_count > 0 {
        eprintln!("[{FORMAT}] imported {written} simple refset members");
    }

    // The concept model tables (relationship groups, concrete values, MRCM,
    // definition status, description terms).
    let model_rows = backend
        .import_snomed_model(ctx, SNOMED_URL, Some(&meta_version), model)
        .await?;
    eprintln!("[{FORMAT}] stored {model_rows} concept model rows");

    // Import association refsets as ConceptMap resources.
    if !association_refsets.is_empty() {
        eprintln!(
            "[{FORMAT}] importing {} association refset(s) as ConceptMaps…",
            association_refsets.len()
        );
        for (refset_id, mappings) in &association_refsets {
            let equivalence = ASSOC_REFSET_EQUIVALENCES
                .iter()
                .find(|(id, _, _)| *id == refset_id.as_str())
                .map(|(_, eq, _)| *eq)
                .unwrap_or("related-to");

            let bytes = build_assoc_refset_concept_map_bundle(
                refset_id,
                equivalence,
                mappings,
                &meta_version,
            );
            let cm_stats = backend.import_native_bundle(ctx, &bytes, false).await?;
            stats.concept_maps += cm_stats.concept_maps;
            stats.take_errors(cm_stats);
            eprintln!(
                "[{FORMAT}] imported ConceptMap for refset {refset_id} ({} mappings, equivalence={equivalence})",
                mappings.len()
            );
        }
    }

    Ok(stats)
}

// ── Concept model rows ────────────────────────────────────────────────────────

/// One concept file row: `(id, effective time, active, module, primitive)`,
/// the latest per id.
fn parse_concept_meta(reader: impl BufRead) -> HashMap<String, (String, bool, String, bool)> {
    let mut out: HashMap<String, (String, bool, String, bool)> = HashMap::new();
    for line in reader.lines().skip(1).map_while(Result::ok) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 5 {
            continue;
        }
        let row = (
            f[1].trim().to_string(),
            f[2].trim() == "1",
            f[3].trim().to_string(),
            f[4].trim() == crate::snomed::model::PRIMITIVE,
        );
        match out.get(f[0].trim()) {
            Some(prev) if prev.0 > row.0 => {}
            _ => {
                out.insert(f[0].trim().to_string(), row);
            }
        }
    }
    out
}

/// Description rows by id (latest wins): `(effective time, active, concept,
/// term)`.
fn parse_description_terms(
    reader: impl BufRead,
    out: &mut HashMap<String, (String, bool, String, String)>,
) {
    for line in reader.lines().skip(1).map_while(Result::ok) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 8 {
            continue;
        }
        let row = (
            f[1].trim().to_string(),
            f[2].trim() == "1",
            f[4].trim().to_string(),
            f[7].to_string(),
        );
        match out.get(f[0].trim()) {
            Some(prev) if prev.0 > row.0 => {}
            _ => {
                out.insert(f[0].trim().to_string(), row);
            }
        }
    }
}

/// Active relationships between active concepts as `(source, group, type,
/// value, concrete)`; a concrete values file when `concrete`.
fn parse_model_relationships(
    reader: impl BufRead,
    active: &HashSet<String>,
    concrete: bool,
) -> Vec<(String, i32, String, String, bool)> {
    let mut out = Vec::new();
    for line in reader.lines().skip(1).map_while(Result::ok) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 8 || f[2].trim() != "1" {
            continue;
        }
        let (src, value, group, ty) = (f[4].trim(), f[5].trim(), f[6].trim(), f[7].trim());
        if !active.contains(src) || (!concrete && !active.contains(value)) {
            continue;
        }
        out.push((
            src.to_string(),
            group.parse().unwrap_or(0),
            ty.to_string(),
            value.to_string(),
            concrete,
        ));
    }
    out
}

/// MRCM rule content types that apply to post-coordinated expressions:
/// all SNOMED CT content and post-coordinated content.
const MRCM_CONTENT_TYPES: [&str; 2] = ["723596005", "723595009"];

/// Active MRCM attribute domain / range rows for expressions.
fn parse_mrcm(
    reader: impl BufRead,
    kind: &str,
) -> Vec<(String, String, String, String, String, String)> {
    let mut out = Vec::new();
    for line in reader.lines().skip(1).map_while(Result::ok) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 6 || f[2].trim() != "1" {
            continue;
        }
        let content_type = f.last().map(|s| s.trim()).unwrap_or_default();
        if !MRCM_CONTENT_TYPES.contains(&content_type) {
            continue;
        }
        let attr = f[5].trim().to_string();
        let row = match kind {
            // domainId, grouped, attributeCardinality, attributeInGroupCardinality
            "domain" if f.len() >= 10 => (f[6], f[7], f[8], f[9]),
            // rangeConstraint, attributeRule
            "range" if f.len() >= 8 => (f[6], f[7], "", ""),
            _ => continue,
        };
        out.push((
            kind.to_string(),
            attr,
            row.0.trim().to_string(),
            row.1.trim().to_string(),
            row.2.trim().to_string(),
            row.3.trim().to_string(),
        ));
    }
    out
}

fn build_model_import(
    metas: HashMap<String, (String, bool, String, bool)>,
    terms: HashMap<String, (String, bool, String, String)>,
    relationships: Vec<(String, i32, String, String, bool)>,
    mrcm: Vec<(String, String, String, String, String, String)>,
) -> crate::snomed::ModelImport {
    // Terms per concept in description id order (numeric).
    let mut by_concept: HashMap<String, Vec<(u64, bool, String)>> = HashMap::new();
    for (id, (_, active, concept, term)) in terms {
        by_concept
            .entry(concept)
            .or_default()
            .push((id.parse().unwrap_or(u64::MAX), active, term));
    }
    let mut concepts: Vec<crate::snomed::ConceptRow> = metas
        .into_iter()
        .map(|(code, (effective, active, module, primitive))| {
            let mut list = by_concept.remove(&code).unwrap_or_default();
            list.sort_by_key(|(id, _, _)| *id);
            let mut terms = Vec::new();
            let mut inactive_terms = Vec::new();
            for (_, a, t) in list {
                if a {
                    terms.push(t);
                } else {
                    inactive_terms.push(t);
                }
            }
            inactive_terms.retain(|t| !terms.contains(t));
            crate::snomed::ConceptRow {
                code,
                active,
                primitive,
                effective_time: Some(effective).filter(|s| !s.is_empty()),
                module: Some(module).filter(|s| !s.is_empty()),
                terms,
                inactive_terms,
            }
        })
        .collect();
    concepts.sort_by(|a, b| a.code.cmp(&b.code));
    crate::snomed::ModelImport {
        concepts,
        relationships,
        mrcm,
        components: Vec::new(),
    }
}

// ── ZIP helpers ───────────────────────────────────────────────────────────────

fn open_zip(path: &Path) -> Result<ZipArchive<std::fs::File>, HtsError> {
    let file = std::fs::File::open(path)
        .map_err(|e| HtsError::InvalidRequest(format!("Cannot open {}: {e}", path.display())))?;
    ZipArchive::new(file)
        .map_err(|e| HtsError::InvalidRequest(format!("Not a valid ZIP archive: {e}")))
}

/// When an archive carries Full/Snapshot/Delta variants of the same content
/// (the standard RF2 distribution layout), keep only the Snapshot files so a
/// component's state is read exactly once.
fn prefer_snapshot(paths: Vec<String>) -> Vec<String> {
    let snapshots: Vec<String> = paths
        .iter()
        .filter(|p| p.to_lowercase().contains("snapshot"))
        .cloned()
        .collect();
    if snapshots.is_empty() {
        paths
    } else {
        snapshots
    }
}

/// The files of one kind an import reads: the Snapshot variants, the
/// International ones (`…_INT_<date>.txt`) first and an extension's after
/// them, so an extension's restatement of a component wins.
fn extensions_last(paths: Vec<String>) -> Vec<String> {
    let mut paths = prefer_snapshot(paths);
    paths.sort_by_key(|p| {
        let international = file_name_of(p).to_lowercase().contains("_int_");
        (!international, p.clone())
    });
    paths
}

/// `true` when descriptions in RF2 language `tag` should be imported under
/// `filter`. English always passes — display selection and the
/// `en-US`/`en-GB` preference chain depend on the English descriptions and
/// language refsets.
fn language_retained(filter: &LanguageFilter, tag: &str) -> bool {
    crate::language::lang_matches("en", tag) || filter.allows(tag)
}

/// Extract the language tag from an RF2 Description / Language-refset file
/// name, e.g. `sct2_Description_Snapshot-en_INT_20240101.txt` → `en`,
/// `der2_cRefset_LanguageSnapshot-da_DK1000005_20240331.txt` → `da`.
/// Returns `None` when the name carries no recognizable tag (such files are
/// kept and filtered row-by-row instead).
fn rf2_filename_language(path: &str) -> Option<String> {
    let fname = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    for marker in ["snapshot-", "full-", "delta-"] {
        if let Some(pos) = fname.find(marker) {
            let tag: String = fname[pos + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphabetic() || *c == '-')
                .collect();
            if !tag.is_empty() {
                return Some(tag);
            }
        }
    }
    None
}

/// Drop files whose filename language tag is excluded by `filter`. Files
/// without a recognizable tag are kept (their rows are filtered during
/// parsing instead).
fn retain_languages(paths: Vec<String>, filter: &LanguageFilter) -> Vec<String> {
    if filter.allows_all() {
        return paths;
    }
    paths
        .into_iter()
        .filter(|p| {
            let keep = rf2_filename_language(p)
                .map(|tag| language_retained(filter, &tag))
                .unwrap_or(true);
            if !keep {
                tracing::info!(file = %p, "skipping RF2 file excluded by language filter");
            }
            keep
        })
        .collect()
}

/// The RF2 files an import reads from a distribution ZIP.
struct Rf2Paths {
    /// Every Concept file, the International ones first.
    concepts: Vec<String>,
    descriptions: Vec<String>,
    relationships: Vec<String>,
    association_refsets: Vec<String>,
    language_refsets: Vec<String>,
    /// `der2_Refset_Simple*` files: Simple reference set membership.
    simple_refsets: Vec<String>,
    /// The Module Dependency reference sets (name the edition's module).
    module_dependencies: Vec<String>,
    /// Concrete-valued relationships (`sct2_RelationshipConcreteValues_…`).
    concrete_values: Vec<String>,
    /// MRCM attribute domain and range reference sets.
    mrcm_domain: Vec<String>,
    mrcm_range: Vec<String>,
    /// Every other reference set whose members are components (map
    /// reference sets, …): their member rows are kept for ECL.
    other_refsets: Vec<String>,
    /// Alternate identifiers (`sct2_Identifier_…`).
    identifiers: Vec<String>,
}

fn find_rf2_paths(path: &Path, languages: &LanguageFilter) -> Result<Rf2Paths, HtsError> {
    let mut zip = open_zip(path)?;

    let mut concept_paths: Vec<String> = Vec::new();
    let mut desc_paths: Vec<String> = Vec::new();
    let mut rel_paths: Vec<String> = Vec::new();
    let mut assoc_refset_paths: Vec<String> = Vec::new();
    let mut lang_refset_paths: Vec<String> = Vec::new();
    let mut simple_refset_paths: Vec<String> = Vec::new();
    let mut module_dependency_paths: Vec<String> = Vec::new();
    let mut concrete_paths: Vec<String> = Vec::new();
    let mut mrcm_domain_paths: Vec<String> = Vec::new();
    let mut mrcm_range_paths: Vec<String> = Vec::new();
    let mut other_refset_paths: Vec<String> = Vec::new();
    let mut identifier_paths: Vec<String> = Vec::new();

    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| HtsError::InvalidRequest(format!("ZIP entry error: {e}")))?;
        let name = entry
            .name()
            .map_err(|e| HtsError::InvalidRequest(format!("ZIP entry name error: {e}")))?
            .into_owned();

        if !name.ends_with(".txt") {
            continue;
        }
        let lower = name.to_lowercase();
        if lower.contains("refset") {
            if lower.contains("moduledependency") {
                module_dependency_paths.push(name);
            } else if lower.contains("mrcmattributedomain") {
                mrcm_domain_paths.push(name);
            } else if lower.contains("mrcmattributerange") {
                mrcm_range_paths.push(name);
            } else if lower.contains("association") {
                assoc_refset_paths.push(name);
            } else if lower.contains("language") {
                lang_refset_paths.push(name);
            } else if file_name_of(&lower).starts_with("der2_refset_simple") {
                // `der2_Refset_SimpleSnapshot_…`; not `…SimpleMap…`, whose
                // file name carries an `sRefset` pattern prefix.
                simple_refset_paths.push(name);
            } else if file_name_of(&lower).starts_with("der2_") {
                other_refset_paths.push(name);
            }
            continue;
        }

        if file_name_of(&lower).starts_with("sct2_identifier_") {
            identifier_paths.push(name);
        } else if lower.contains("relationshipconcretevalues") {
            concrete_paths.push(name);
        } else if lower.contains("concept_") {
            concept_paths.push(name);
        } else if lower.contains("description_") {
            desc_paths.push(name);
        } else if lower.contains("relationship_") && !lower.contains("statedrelationship") {
            rel_paths.push(name);
        }
    }

    // National editions ship one Description file per language; sort for a
    // deterministic read order across platforms. Files in languages excluded
    // by the import filter are dropped here so they are never parsed.
    let mut desc_paths = retain_languages(prefer_snapshot(desc_paths), languages);
    desc_paths.sort();
    let mut lang_refset_paths = retain_languages(prefer_snapshot(lang_refset_paths), languages);
    lang_refset_paths.sort();
    let mut assoc_refset_paths = prefer_snapshot(assoc_refset_paths);
    assoc_refset_paths.sort();
    let mut simple_refset_paths = prefer_snapshot(simple_refset_paths);
    simple_refset_paths.sort();

    if desc_paths.is_empty() {
        return Err(HtsError::InvalidRequest(
            "No Description RF2 file found. Expected a file containing 'Description_' in its path."
                .into(),
        ));
    }

    if concept_paths.is_empty() {
        return Err(HtsError::InvalidRequest(
            "No Concept RF2 file found. Expected a file containing 'Concept_' in its path.".into(),
        ));
    }
    if rel_paths.is_empty() {
        return Err(HtsError::InvalidRequest(
            "No Relationship RF2 file found. Expected a file containing 'Relationship_' in its path."
                .into(),
        ));
    }

    Ok(Rf2Paths {
        concepts: extensions_last(concept_paths),
        descriptions: desc_paths,
        relationships: extensions_last(rel_paths),
        association_refsets: assoc_refset_paths,
        language_refsets: lang_refset_paths,
        simple_refsets: simple_refset_paths,
        module_dependencies: extensions_last(module_dependency_paths),
        concrete_values: extensions_last(concrete_paths),
        mrcm_domain: prefer_snapshot(mrcm_domain_paths),
        mrcm_range: prefer_snapshot(mrcm_range_paths),
        other_refsets: extensions_last(other_refset_paths),
        identifiers: extensions_last(identifier_paths),
    })
}

/// The last path segment.
fn file_name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// ── RF2 parsers ───────────────────────────────────────────────────────────────

/// The `(active, inactive)` concept ids of a Concept file (last row of an id
/// wins), counting the active concepts per `moduleId` (column 4) into
/// `modules`, from which [`edition_version`] tells an extension edition from
/// the International one.
fn parse_concepts(
    reader: impl BufRead,
    errors: &mut Vec<String>,
    modules: &mut HashMap<String, u64>,
) -> (HashSet<String>, HashSet<String>) {
    let mut active = HashSet::new();
    let mut inactive = HashSet::new();

    for (line_num, line_result) in reader.lines().enumerate() {
        let line = match line_result {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line_num == 0 || line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.splitn(6, '\t').collect();
        if parts.len() < 3 {
            errors.push(format!(
                "Concept RF2 line {}: expected ≥3 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }

        let id = parts[0].trim().to_string();
        let is_active = parts[2].trim() == "1";

        if is_active {
            if let Some(module) = parts.get(3) {
                *modules.entry(module.trim().to_string()).or_default() += 1;
            }
            inactive.remove(&id);
            active.insert(id);
        } else {
            active.remove(&id);
            inactive.insert(id);
        }
    }
    (active, inactive)
}

/// Parse one RF2 Description file into `by_desc_id`, keyed on description id
/// so re-stated rows (Full files, overlapping releases) keep last-state-wins
/// semantics. Inactive rows remove any earlier state. `next_order` preserves
/// first-seen file order for stable designation ordering.
fn parse_descriptions(
    reader: impl BufRead,
    active_concepts: &HashSet<String>,
    languages: &LanguageFilter,
    next_order: &mut usize,
    by_desc_id: &mut HashMap<String, (usize, ParsedDescription)>,
    errors: &mut Vec<String>,
) {
    for (line_num, line_result) in reader.lines().enumerate() {
        let line = match line_result {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line_num == 0 || line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.splitn(10, '\t').collect();
        if parts.len() < 9 {
            errors.push(format!(
                "Description RF2 line {}: expected ≥9 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }

        let desc_id = parts[0].trim();
        let active = parts[2].trim() == "1";
        let concept_id = parts[4].trim();
        let language = parts[5].trim();
        let type_id = parts[6].trim();
        let term = parts[7].trim();

        if !active {
            by_desc_id.remove(desc_id);
            continue;
        }
        if !active_concepts.contains(concept_id) || term.is_empty() {
            continue;
        }
        // Row-level language gate for mixed-language Description files
        // (file-level filtering already dropped per-language files whose
        // name carries an excluded tag).
        if !language_retained(languages, language) {
            continue;
        }

        let desc = ParsedDescription {
            desc_id: desc_id.to_string(),
            concept_id: concept_id.to_string(),
            language: language.to_string(),
            type_id: type_id.to_string(),
            term: term.to_string(),
        };
        match by_desc_id.entry(desc_id.to_string()) {
            std::collections::hash_map::Entry::Occupied(mut e) => {
                e.get_mut().1 = desc;
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert((*next_order, desc));
                *next_order += 1;
            }
        }
    }
}

/// Parse an RF2 Language refset file, recording which descriptions are
/// *preferred* in which language refset.
///
/// Columns: `id effectiveTime active moduleId refsetId referencedComponentId
/// acceptabilityId`.
fn parse_language_refsets(
    reader: impl BufRead,
    preferred_in: &mut HashMap<String, HashSet<String>>,
    errors: &mut Vec<String>,
) {
    for (line_num, line_result) in reader.lines().enumerate() {
        let line = match line_result {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line_num == 0 || line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.splitn(8, '\t').collect();
        if parts.len() < 7 {
            errors.push(format!(
                "Language refset line {}: expected ≥7 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }

        let active = parts[2].trim() == "1";
        let refset_id = parts[4].trim();
        let desc_id = parts[5].trim();
        let acceptability = parts[6].trim();

        if desc_id.is_empty() || refset_id.is_empty() {
            continue;
        }
        let entry = preferred_in.entry(desc_id.to_string()).or_default();
        if active && acceptability == ACCEPTABILITY_PREFERRED {
            entry.insert(refset_id.to_string());
        } else {
            // Inactive or demoted-to-acceptable rows revoke a previously
            // recorded preference (last-state-wins across Full files).
            entry.remove(refset_id);
        }
    }
}

/// Assemble per-concept display + designations from parsed descriptions.
///
/// Display selection: US-preferred English synonym → GB-preferred → any
/// refset-preferred English synonym → first English synonym → English FSN →
/// first synonym in any language → first FSN in any language.
///
/// Designations carry every active description (all languages), synonyms
/// before FSNs and refset-preferred terms first within each group, so
/// language-keyed first-match lookups resolve to the preferred term.
/// Every refset-preferred synonym additionally gets a `preferredForLanguage`
/// designation in its bare RF2 language, plus dialect-tagged copies
/// (`en-US`, `da-DK`, `fr-CA`, …) for refsets in [`LANG_REFSET_DIALECTS`].
fn build_concept_terms(
    by_desc_id: HashMap<String, (usize, ParsedDescription)>,
    preferred_in: &HashMap<String, HashSet<String>>,
    active_concepts: &HashSet<String>,
) -> HashMap<String, ConceptTerms> {
    let is_preferred_in = |desc: &ParsedDescription, refset: &str| {
        preferred_in
            .get(&desc.desc_id)
            .is_some_and(|s| s.contains(refset))
    };
    let is_preferred_any = |desc: &ParsedDescription| {
        preferred_in
            .get(&desc.desc_id)
            .is_some_and(|s| !s.is_empty())
    };

    // Group by concept, preserving file order.
    let mut by_concept: HashMap<String, Vec<(usize, ParsedDescription)>> = HashMap::new();
    for (_, (order, desc)) in by_desc_id {
        by_concept
            .entry(desc.concept_id.clone())
            .or_default()
            .push((order, desc));
    }

    let mut terms: HashMap<String, ConceptTerms> = HashMap::with_capacity(active_concepts.len());
    for (concept_id, mut descs) in by_concept {
        // Synonyms before FSNs before anything else; refset-preferred first
        // within each group; original file order as the tie-breaker.
        descs.sort_by_key(|(order, d)| {
            let type_rank = match d.type_id.as_str() {
                TYPE_SYNONYM => 0u8,
                TYPE_FSN => 1,
                _ => 2,
            };
            (type_rank, u8::from(!is_preferred_any(d)), *order)
        });

        let en_synonym = |pred: &dyn Fn(&ParsedDescription) -> bool| {
            descs
                .iter()
                .find(|(_, d)| d.language == "en" && d.type_id == TYPE_SYNONYM && pred(d))
                .map(|(_, d)| d.term.clone())
        };
        let first_term = |pred: &dyn Fn(&ParsedDescription) -> bool| {
            descs
                .iter()
                .find(|(_, d)| pred(d))
                .map(|(_, d)| d.term.clone())
        };

        let display = en_synonym(&|d| is_preferred_in(d, REFSET_EN_US))
            .or_else(|| en_synonym(&|d| is_preferred_in(d, REFSET_EN_GB)))
            .or_else(|| en_synonym(&|d| is_preferred_any(d)))
            .or_else(|| en_synonym(&|_| true))
            .or_else(|| first_term(&|d| d.language == "en" && d.type_id == TYPE_FSN))
            .or_else(|| first_term(&|d| d.type_id == TYPE_SYNONYM))
            .or_else(|| first_term(&|d| d.type_id == TYPE_FSN))
            .unwrap_or_default();

        let mut designations: Vec<OwnedDesignation> = Vec::with_capacity(descs.len());
        for (_, d) in &descs {
            designations.push(OwnedDesignation {
                language: d.language.clone(),
                use_system: SNOMED_URL,
                use_code: d.type_id.clone(),
                value: d.term.clone(),
            });
            if d.type_id == TYPE_SYNONYM && is_preferred_any(d) {
                // One `preferredForLanguage` per distinct BCP-47 tag: the
                // known-dialect tags of the refsets this synonym is preferred
                // in (sorted for determinism), plus the bare RF2
                // `languageCode` so preference stays queryable for editions
                // whose refset is not in the dialect table (German, Spanish,
                // Swiss, …).
                let mut tags: Vec<&str> = LANG_REFSET_DIALECTS
                    .iter()
                    .filter(|(refset_id, _)| is_preferred_in(d, refset_id))
                    .map(|(_, dialect)| *dialect)
                    .collect();
                tags.push(d.language.as_str());
                tags.sort_unstable();
                tags.dedup();
                for tag in tags {
                    designations.push(OwnedDesignation {
                        language: tag.to_string(),
                        use_system: HL7_TERM_MAINT_INFRA,
                        use_code: "preferredForLanguage".to_string(),
                        value: d.term.clone(),
                    });
                }
            }
        }

        terms.insert(
            concept_id,
            ConceptTerms {
                display,
                designations,
            },
        );
    }

    // Concepts without any description keep an (empty-display) entry.
    for concept_id in active_concepts {
        terms.entry(concept_id.clone()).or_default();
    }
    terms
}

/// Parse the RF2 Relationship file, returning both IS_A edges and role relationships.
///
/// Returns `(is_a_edges, role_props)` where:
/// - `is_a_edges`: Vec of `(child_code, parent_code)` for active IS_A relationships.
/// - `role_props`: Map of `source_code → Vec<(type_id, destination_code)>` for all
///   other active relationships where both endpoints are active concepts.
fn parse_relationships(
    reader: impl BufRead,
    active_concepts: &HashSet<String>,
    errors: &mut Vec<String>,
) -> (Vec<(String, String)>, RoleProps) {
    let mut is_a_edges: Vec<(String, String)> = Vec::new();
    let mut is_a_seen: HashSet<(String, String)> = HashSet::new();
    let mut role_props: RoleProps = HashMap::new();

    for (line_num, line_result) in reader.lines().enumerate() {
        let line = match line_result {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line_num == 0 || line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.splitn(11, '\t').collect();
        if parts.len() < 9 {
            errors.push(format!(
                "Relationship RF2 line {}: expected ≥9 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }

        let active = parts[2].trim() == "1";
        let source = parts[4].trim();
        let destination = parts[5].trim();
        let type_id = parts[7].trim();

        if !active || !active_concepts.contains(source) || !active_concepts.contains(destination) {
            continue;
        }

        if type_id == IS_A_TYPE {
            let edge = (source.to_string(), destination.to_string());
            if is_a_seen.insert(edge.clone()) {
                is_a_edges.push(edge);
            }
        } else {
            role_props
                .entry(source.to_string())
                .or_default()
                .push((type_id.to_string(), destination.to_string()));
        }
    }

    (is_a_edges, role_props)
}

/// Parse an RF2 association refset file (7-column format).
///
/// Returns a map of `refset_id → Vec<(source_concept_id, target_concept_id)>`
/// for all active entries.
fn parse_association_refsets(reader: impl BufRead, errors: &mut Vec<String>) -> RoleProps {
    let mut result: RoleProps = HashMap::new();

    for (line_num, line_result) in reader.lines().enumerate() {
        let line = match line_result {
            Ok(l) => l,
            Err(_) => continue,
        };
        if line_num == 0 || line.is_empty() {
            continue;
        }

        // Columns: id effectiveTime active moduleId refsetId referencedComponentId targetComponentId
        let parts: Vec<&str> = line.splitn(8, '\t').collect();
        if parts.len() < 7 {
            errors.push(format!(
                "Association refset line {}: expected ≥7 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }

        let active = parts[2].trim() == "1";
        let refset_id = parts[4].trim();
        let source_id = parts[5].trim();
        let target_id = parts[6].trim();

        if !active || source_id.is_empty() || target_id.is_empty() {
            continue;
        }

        result
            .entry(refset_id.to_string())
            .or_default()
            .push((source_id.to_string(), target_id.to_string()));
    }

    result
}

/// Latest state of one RF2 refset member row (`id` keyed).
#[derive(Debug)]
struct RefsetMemberRow {
    effective_time: String,
    active: bool,
    refset_id: String,
    referenced_component_id: String,
}

/// Parse a Simple refset file (`der2_Refset_Simple…`), keeping the latest
/// row per member `id`: a Snapshot has one row per member, a Full file one
/// per change.
///
/// Columns: `id effectiveTime active moduleId refsetId referencedComponentId`.
fn parse_simple_refsets(
    reader: impl BufRead,
    latest: &mut HashMap<String, RefsetMemberRow>,
    errors: &mut Vec<String>,
) {
    for (line_num, line_result) in reader.lines().enumerate() {
        let Ok(line) = line_result else { continue };
        if line_num == 0 || line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.trim_end_matches('\r').split('\t').collect();
        if parts.len() < 6 {
            errors.push(format!(
                "Simple refset line {}: expected ≥6 fields, got {} — skipped",
                line_num + 1,
                parts.len()
            ));
            continue;
        }
        let (id, effective_time) = (parts[0].trim(), parts[1].trim());
        let (refset_id, referenced) = (parts[4].trim(), parts[5].trim());
        if id.is_empty() || refset_id.is_empty() || referenced.is_empty() {
            continue;
        }
        let row = RefsetMemberRow {
            effective_time: effective_time.to_string(),
            active: parts[2].trim() == "1",
            refset_id: refset_id.to_string(),
            referenced_component_id: referenced.to_string(),
        };
        match latest.get(id) {
            Some(prev) if prev.effective_time > row.effective_time => {}
            _ => {
                latest.insert(id.to_string(), row);
            }
        }
    }
}

/// The active members, as sorted, de-duplicated `(refset_id, code)` pairs.
fn active_members(latest: HashMap<String, RefsetMemberRow>) -> Vec<(String, String)> {
    let mut members: Vec<(String, String)> = latest
        .into_values()
        .filter(|r| r.active)
        .map(|r| (r.refset_id, r.referenced_component_id))
        .collect();
    members.sort();
    members.dedup();
    members
}

/// Build a FHIR Bundle containing a ConceptMap for a SNOMED association refset.
///
/// The ConceptMap URL follows the FHIR implicit pattern:
/// `http://snomed.info/sct?fhir_cm=<refset_id>`
fn build_assoc_refset_concept_map_bundle(
    refset_id: &str,
    equivalence: &str,
    mappings: &[(String, String)],
    version: &str,
) -> Vec<u8> {
    use serde_json::json;

    let url = format!("{SNOMED_ASSOC_MAP_URL_PREFIX}{refset_id}");
    let id = format!("{SNOMED_ASSOC_MAP_ID_PREFIX}{refset_id}");

    let elements: Vec<serde_json::Value> = mappings
        .iter()
        .map(|(source, target)| {
            json!({
                "code": source,
                "target": [{"code": target, "equivalence": equivalence}]
            })
        })
        .collect();

    let cm = json!({
        "resourceType": "ConceptMap",
        "id": id,
        "url": url,
        "version": version,
        "status": "active",
        "group": [{
            "source": SNOMED_URL,
            "target": SNOMED_URL,
            "element": elements
        }]
    });

    let bundle = json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": [{"resource": cm}]
    });

    serde_json::to_vec(&bundle).expect("serialise ConceptMap bundle")
}

/// The International edition's own modules (SNOMED CT core, model
/// component): every edition carries concepts in them.
const INTERNATIONAL_MODULES: [&str; 2] = ["900000000000207008", "900000000000012004"];

/// The CodeSystem version a release is stored under. The International
/// edition (`sct2_Concept_Snapshot_INT_<date>.txt`) keeps the plain release
/// date, which the API reports as
/// `http://snomed.info/sct/900000000000207008/version/<date>`. Any other
/// edition (`…_US1000124_<date>.txt`, a national extension) is stored as its
/// edition URI `http://snomed.info/sct/<module>/version/<date>`, the module
/// being the one holding most of its active concepts outside the
/// International modules — otherwise it would be reported, and pinned, as
/// an International release.
fn edition_version(concept_path: &str, modules: &HashMap<String, u64>, date: String) -> String {
    let stem = concept_path.rsplit('/').next().unwrap_or(concept_path);
    let tag = stem.rsplit('_').nth(1).unwrap_or_default();
    if tag.eq_ignore_ascii_case("INT") {
        return date;
    }
    let edition = modules
        .iter()
        .filter(|(m, _)| !INTERNATIONAL_MODULES.contains(&m.as_str()))
        .max_by(|(ma, a), (mb, b)| a.cmp(b).then_with(|| mb.cmp(ma)))
        .map(|(m, _)| m.clone());
    match edition {
        Some(module) => format!("{SNOMED_URL}/{module}/version/{date}"),
        None => date,
    }
}

/// The modules the Module Dependency reference sets of a distribution name,
/// each with the modules it depends on.
#[derive(Default)]
struct ModuleDependencies {
    sources: HashSet<String>,
    targets: HashSet<String>,
}

impl ModuleDependencies {
    fn read(&mut self, reader: impl BufRead) {
        for (n, line) in reader.lines().enumerate() {
            let Ok(line) = line else { continue };
            if n == 0 {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            // id effectiveTime active moduleId refsetId referencedComponentId …
            if parts.len() < 6 || parts[2].trim() != "1" {
                continue;
            }
            let (source, target) = (parts[3].trim(), parts[5].trim());
            self.sources.insert(source.to_string());
            // A module may list itself; that is not a dependency on it.
            if source != target {
                self.targets.insert(target.to_string());
            }
        }
    }

    /// The edition module: the one that depends on others and nothing depends
    /// on, the International modules aside (the International release's own top
    /// modules, 449080006 etc., are not editions). `None` for the
    /// International edition, or when no single module stands out.
    fn edition_module(self) -> Option<String> {
        let mut tops: Vec<String> = self
            .sources
            .into_iter()
            // An extension module is a long-form SCTID (partition 10): the
            // International modules (900000000000207008, 449080006, …) are not.
            .filter(|m| {
                !self.targets.contains(m) && m.len() > 10 && m.as_bytes()[m.len() - 3] == b'1'
            })
            .collect();
        (tops.len() == 1).then(|| tops.remove(0))
    }
}

/// The edition URI of a release of `module`. Editions in the SNOMED test
/// namespace (1000003) are experimental: `http://snomed.info/xsct/…`.
fn edition_uri(module: &str, date: &str) -> String {
    // A long-form SCTID: item, 7-digit namespace, 2-digit partition, check digit.
    let namespace = (module.len() > 10).then(|| &module[module.len() - 10..module.len() - 3]);
    let scheme = if namespace == Some("1000003") {
        "http://snomed.info/xsct"
    } else {
        SNOMED_URL
    };
    format!("{scheme}/{module}/version/{date}")
}

fn extract_release_date(path: &str) -> Option<String> {
    let stem = path.rsplit('/').next().unwrap_or(path);
    let without_ext = stem.strip_suffix(".txt")?;
    let date_part = without_ext.rsplit('_').next()?;
    if date_part.len() == 8 && date_part.chars().all(|c| c.is_ascii_digit()) {
        Some(date_part.to_string())
    } else {
        None
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    fn parse_concepts_active(
        reader: impl std::io::BufRead,
        errors: &mut Vec<String>,
        modules: &mut std::collections::HashMap<String, u64>,
    ) -> std::collections::HashSet<String> {
        super::parse_concepts(reader, errors, modules).0
    }

    use super::*;
    use crate::backends::SqliteTerminologyBackend;
    use std::io::Write;
    use tempfile::NamedTempFile;

    const CONCEPT_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\r\n\
123456001\t20240101\t1\t900000000000207008\t900000000000074008\r\n\
789012001\t20240101\t1\t900000000000207008\t900000000000074008\r\n\
999999001\t20240101\t0\t900000000000207008\t900000000000074008\r\n";

    const DESCRIPTION_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
111001\t20240101\t1\t900000000000207008\t123456001\ten\t900000000000013009\tFoo disorder\t900000000000448009\r\n\
111002\t20240101\t1\t900000000000207008\t123456001\ten\t900000000000003001\tFoo disorder (disorder)\t900000000000448009\r\n\
111003\t20240101\t1\t900000000000207008\t789012001\ten\t900000000000003001\tBar finding (finding)\t900000000000448009\r\n\
111004\t20240101\t1\t900000000000207008\t999999001\ten\t900000000000013009\tInactive concept\t900000000000448009\r\n\
111005\t20240101\t1\t900000000000207008\t123456001\ten\t900000000000013009\tFoo malady\t900000000000448009\r\n";

    /// Per-language Description file as shipped by national editions.
    const DESCRIPTION_DE_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
211001\t20240101\t1\t900000000000207008\t123456001\tde\t900000000000013009\tFoo Erkrankung\t900000000000448009\r\n\
211002\t20240101\t1\t900000000000207008\t789012001\tde\t900000000000003001\tBar Befund (Befund)\t900000000000448009\r\n";

    /// `Foo malady` (111005) is US-preferred; `Foo disorder` (111001) is
    /// GB-preferred — display selection must pick the US term despite file order.
    const LANGUAGE_REFSET_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\tacceptabilityId\r\n\
L1\t20240101\t1\t900000000000207008\t900000000000509007\t111005\t900000000000548007\r\n\
L2\t20240101\t1\t900000000000207008\t900000000000508004\t111001\t900000000000548007\r\n";

    const RELATIONSHIP_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tsourceId\tdestinationId\trelationshipGroup\ttypeId\tcharacteristicTypeId\tmodifierId\r\n\
444001\t20240101\t1\t900000000000207008\t789012001\t123456001\t0\t116680003\t900000000000011006\t900000000000451002\r\n";

    fn make_test_rf2_zip() -> NamedTempFile {
        let tmp = NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file(
                "Snapshot/Terminology/sct2_Concept_Snapshot_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(CONCEPT_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Snapshot/Terminology/sct2_Description_Snapshot-en_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(DESCRIPTION_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Snapshot/Terminology/sct2_Description_Snapshot-de_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(DESCRIPTION_DE_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Snapshot/Refset/Language/der2_cRefset_LanguageSnapshot-en_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(LANGUAGE_REFSET_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Snapshot/Terminology/sct2_Relationship_Snapshot_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(RELATIONSHIP_TSV.as_bytes()).unwrap();

            zip.finish().unwrap();
        }
        tmp
    }

    /// Like [`make_test_rf2_zip`], but the archive also carries `Full/`
    /// variants (as production RF2 distributions do) whose extra rows would
    /// corrupt the import if they were parsed alongside the Snapshot files.
    fn make_full_and_snapshot_rf2_zip() -> NamedTempFile {
        // Poison rows: an extra concept, description, and relationship that
        // exist only in the Full files.
        const FULL_CONCEPT_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\r\n\
123456001\t20240101\t1\t900000000000207008\t900000000000074008\r\n\
789012001\t20240101\t1\t900000000000207008\t900000000000074008\r\n\
555555001\t20230101\t1\t900000000000207008\t900000000000074008\r\n";
        const FULL_DESCRIPTION_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
311001\t20230101\t1\t900000000000207008\t123456001\ten\t900000000000013009\tStale full-file term\t900000000000448009\r\n";
        const FULL_RELATIONSHIP_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tsourceId\tdestinationId\trelationshipGroup\ttypeId\tcharacteristicTypeId\tmodifierId\r\n\
444001\t20230101\t1\t900000000000207008\t123456001\t789012001\t0\t116680003\t900000000000011006\t900000000000451002\r\n";

        let tmp = make_test_rf2_zip();
        {
            let mut zip = zip::ZipWriter::new_append(tmp.reopen().unwrap()).unwrap();
            let opts = zip::write::SimpleFileOptions::default();

            zip.start_file("Full/Terminology/sct2_Concept_Full_INT_20240101.txt", opts)
                .unwrap();
            zip.write_all(FULL_CONCEPT_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Full/Terminology/sct2_Description_Full-en_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(FULL_DESCRIPTION_TSV.as_bytes()).unwrap();

            zip.start_file(
                "Full/Terminology/sct2_Relationship_Full_INT_20240101.txt",
                opts,
            )
            .unwrap();
            zip.write_all(FULL_RELATIONSHIP_TSV.as_bytes()).unwrap();

            zip.finish().unwrap();
        }
        tmp
    }

    /// Run the description/refset parsing pipeline over the test fixtures.
    fn parse_fixture_terms() -> HashMap<String, ConceptTerms> {
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());

        let mut by_desc_id = HashMap::new();
        let mut next_order = 0;
        parse_descriptions(
            DESCRIPTION_TSV.as_bytes(),
            &active,
            &LanguageFilter::default(),
            &mut next_order,
            &mut by_desc_id,
            &mut errors,
        );
        parse_descriptions(
            DESCRIPTION_DE_TSV.as_bytes(),
            &active,
            &LanguageFilter::default(),
            &mut next_order,
            &mut by_desc_id,
            &mut errors,
        );

        let mut preferred_in = HashMap::new();
        parse_language_refsets(
            LANGUAGE_REFSET_TSV.as_bytes(),
            &mut preferred_in,
            &mut errors,
        );

        assert!(errors.is_empty(), "unexpected parse errors: {errors:?}");
        build_concept_terms(by_desc_id, &preferred_in, &active)
    }

    fn count_rows(backend: &SqliteTerminologyBackend, table: &str) -> i64 {
        let conn = backend.pool().get().unwrap();
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap_or(0)
    }

    // ── Parser unit tests ─────────────────────────────────────────────────────

    #[test]
    fn parse_active_concepts_returns_only_active_ids() {
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());
        assert!(active.contains("123456001"));
        assert!(active.contains("789012001"));
        assert!(!active.contains("999999001"));
        assert!(errors.is_empty());
    }

    #[test]
    fn edition_module_comes_from_the_module_dependency_refset() {
        let md = "id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\n\
a\t20250801\t1\t449080006\t900000000000534007\t900000000000012004\n\
b\t20250801\t1\t900000000000207008\t900000000000534007\t900000000000012004\n\
c\t20250909\t1\t31000003106\t900000000000534007\t449080006\n\
d\t20250909\t1\t31000003106\t900000000000534007\t31000003106\n";
        let edition_module = |text: &str| {
            let mut dependencies = super::ModuleDependencies::default();
            dependencies.read(text.as_bytes());
            dependencies.edition_module()
        };
        let module = edition_module(md);
        assert_eq!(module.as_deref(), Some("31000003106"));
        assert_eq!(
            edition_uri("31000003106", "20250909"),
            "http://snomed.info/xsct/31000003106/version/20250909"
        );
        assert_eq!(
            edition_uri("731000124108", "20250301"),
            "http://snomed.info/sct/731000124108/version/20250301"
        );
        // The International release alone names no edition.
        let int: String = md.lines().take(3).map(|l| format!("{l}\n")).collect();
        assert_eq!(edition_module(&int), None);
    }

    #[test]
    fn inactive_concepts_are_kept_apart() {
        let mut errors = Vec::new();
        let (active, inactive) =
            super::parse_concepts(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());
        assert!(inactive.contains("999999001"));
        assert!(!active.contains("999999001"));
    }

    #[test]
    fn display_prefers_us_preferred_synonym_then_gb_then_fsn() {
        let terms = parse_fixture_terms();

        // 111005 "Foo malady" is US-preferred and must win over the
        // GB-preferred "Foo disorder" that appears earlier in the file.
        assert_eq!(terms.get("123456001").unwrap().display, "Foo malady");
        // No synonym at all → FSN fallback.
        assert_eq!(
            terms.get("789012001").unwrap().display,
            "Bar finding (finding)"
        );
        assert!(!terms.contains_key("999999001"));
    }

    #[test]
    fn display_without_language_refsets_keeps_first_synonym() {
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());
        let mut by_desc_id = HashMap::new();
        let mut next_order = 0;
        parse_descriptions(
            DESCRIPTION_TSV.as_bytes(),
            &active,
            &LanguageFilter::default(),
            &mut next_order,
            &mut by_desc_id,
            &mut errors,
        );
        let terms = build_concept_terms(by_desc_id, &HashMap::new(), &active);

        assert_eq!(terms.get("123456001").unwrap().display, "Foo disorder");
    }

    #[test]
    fn descriptions_in_all_languages_become_designations() {
        let terms = parse_fixture_terms();
        let foo = terms.get("123456001").unwrap();

        // German synonym from the per-language description file.
        let de: Vec<_> = foo
            .designations
            .iter()
            .filter(|d| d.language == "de")
            .collect();
        assert_eq!(de.len(), 1);
        assert_eq!(de[0].value, "Foo Erkrankung");
        assert_eq!(de[0].use_system, SNOMED_URL);
        assert_eq!(de[0].use_code, TYPE_SYNONYM);

        // English FSN retained as a designation with the FSN type code.
        assert!(foo.designations.iter().any(|d| d.language == "en"
            && d.use_code == TYPE_FSN
            && d.value == "Foo disorder (disorder)"));

        // Dialect-preferred synonyms get en-US / en-GB preferredForLanguage rows.
        assert!(foo.designations.iter().any(|d| d.language == "en-US"
            && d.use_code == "preferredForLanguage"
            && d.use_system == HL7_TERM_MAINT_INFRA
            && d.value == "Foo malady"));
        assert!(
            foo.designations
                .iter()
                .any(|d| d.language == "en-GB" && d.value == "Foo disorder")
        );
    }

    #[test]
    fn refset_preferred_synonym_ordered_before_other_designations_per_language() {
        let terms = parse_fixture_terms();
        let foo = terms.get("123456001").unwrap();

        // First "en" designation must be a refset-preferred synonym, and all
        // synonyms must precede the FSN (language-keyed lookups take the
        // first match in stored order).
        let first_en = foo
            .designations
            .iter()
            .find(|d| d.language == "en")
            .unwrap();
        assert_eq!(first_en.use_code, TYPE_SYNONYM);
        assert!(["Foo malady", "Foo disorder"].contains(&first_en.value.as_str()));

        let fsn_pos = foo
            .designations
            .iter()
            .position(|d| d.use_code == TYPE_FSN)
            .unwrap();
        let last_syn_pos = foo
            .designations
            .iter()
            .rposition(|d| d.use_code == TYPE_SYNONYM)
            .unwrap();
        assert!(last_syn_pos < fsn_pos, "synonyms must precede the FSN");
    }

    #[test]
    fn inactive_description_row_revokes_earlier_state() {
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());

        // Full-file style: the synonym is later inactivated.
        let full_tsv = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
111001\t20240101\t1\t900000000000207008\t123456001\ten\t900000000000013009\tFoo disorder\t900000000000448009\r\n\
111001\t20250101\t0\t900000000000207008\t123456001\ten\t900000000000013009\tFoo disorder\t900000000000448009\r\n";
        let mut by_desc_id = HashMap::new();
        let mut next_order = 0;
        parse_descriptions(
            full_tsv.as_bytes(),
            &active,
            &LanguageFilter::default(),
            &mut next_order,
            &mut by_desc_id,
            &mut errors,
        );

        assert!(by_desc_id.is_empty());
    }

    #[test]
    fn parse_relationships_returns_correct_is_a_pairs() {
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(CONCEPT_TSV.as_bytes(), &mut errors, &mut HashMap::new());
        let (edges, roles) = parse_relationships(RELATIONSHIP_TSV.as_bytes(), &active, &mut errors);

        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0], ("789012001".to_string(), "123456001".to_string()));
        assert!(
            roles.is_empty(),
            "no role relationships expected in test data"
        );
    }

    #[test]
    fn parse_concept_malformed_line_recorded_in_errors() {
        let concept_data = "\
id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\r\n\
123456001\t20240101\t1\t900000000000207008\t900000000000074008\r\n\
BADLINE\r\n";
        let mut errors = Vec::new();
        let active =
            parse_concepts_active(concept_data.as_bytes(), &mut errors, &mut HashMap::new());
        assert_eq!(active.len(), 1);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("line 3"));
    }

    #[test]
    fn extract_release_date_parses_standard_rf2_filename() {
        assert_eq!(
            extract_release_date("Snapshot/Terminology/sct2_Concept_Snapshot_INT_20240101.txt"),
            Some("20240101".to_string())
        );
    }

    #[test]
    fn extension_editions_are_stored_under_their_edition_uri() {
        let modules: HashMap<String, u64> = [
            ("900000000000207008".to_string(), 350_000),
            ("900000000000012004".to_string(), 500),
            ("731000124108".to_string(), 12_000),
            ("5991000124107".to_string(), 30),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            edition_version(
                "Snapshot/Terminology/sct2_Concept_Snapshot_US1000124_20250301.txt",
                &modules,
                "20250301".into()
            ),
            "http://snomed.info/sct/731000124108/version/20250301"
        );
        // The International edition keeps the plain date, whatever modules.
        assert_eq!(
            edition_version(
                "Snapshot/Terminology/sct2_Concept_Snapshot_INT_20250601.txt",
                &modules,
                "20250601".into()
            ),
            "20250601"
        );
        // An extension file with only International modules: plain date.
        let core: HashMap<String, u64> = [("900000000000207008".to_string(), 10)]
            .into_iter()
            .collect();
        assert_eq!(
            edition_version(
                "sct2_Concept_Snapshot_XX_20250101.txt",
                &core,
                "20250101".into()
            ),
            "20250101"
        );
        // Module counting reads column 4 of active rows only.
        let mut counts = HashMap::new();
        let mut errors = Vec::new();
        let rf2 = "id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\n\
                   1\t20250301\t1\t731000124108\t900000000000074008\n\
                   2\t20250301\t0\t731000124108\t900000000000074008\n\
                   3\t20250301\t1\t900000000000207008\t900000000000074008\n";
        let active = parse_concepts_active(rf2.as_bytes(), &mut errors, &mut counts);
        assert_eq!(active.len(), 2);
        assert_eq!(counts.get("731000124108"), Some(&1));
        assert_eq!(counts.get("900000000000207008"), Some(&1));
    }

    #[test]
    fn extract_release_date_returns_none_for_unknown_format() {
        assert_eq!(extract_release_date("random_file.txt"), None);
    }

    // ── Importer integration tests ────────────────────────────────────────────

    #[tokio::test]
    async fn import_snomed_rf2_dry_run_does_not_write_to_db() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            true,
            &LanguageFilter::default(),
        )
        .await
        .expect("dry-run should succeed");

        assert_eq!(stats.code_systems, 1);
        assert_eq!(stats.concepts, 3); // includes the inactive concept 999999001

        assert_eq!(count_rows(&backend, "code_systems"), 0);
        assert_eq!(count_rows(&backend, "concepts"), 0);
        assert_eq!(count_rows(&backend, "concept_hierarchy"), 0);
    }

    /// An edition that ships its extension in files of its own next to the
    /// International ones: both are read, and the extension's state of an
    /// International concept wins.
    #[tokio::test]
    async fn import_snomed_rf2_reads_the_extension_files_too() {
        const EXTENSION_CONCEPTS: &str = "\
id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\r\n\
555001\t20240601\t1\t11000181102\t900000000000074008\r\n\
789012001\t20240601\t0\t11000181102\t900000000000074008\r\n";
        const EXTENSION_RELATIONSHIPS: &str = "\
id\teffectiveTime\tactive\tmoduleId\tsourceId\tdestinationId\trelationshipGroup\ttypeId\tcharacteristicTypeId\tmodifierId\r\n\
9001\t20240601\t1\t11000181102\t555001\t123456001\t0\t116680003\t900000000000011006\t900000000000451002\r\n";
        let zip_file = make_test_rf2_zip();
        {
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(zip_file.path())
                .unwrap();
            let mut zip = zip::ZipWriter::new_append(file).unwrap();
            let opts = zip::write::SimpleFileOptions::default();
            for (kind, rows) in [
                ("Concept", EXTENSION_CONCEPTS),
                ("Relationship", EXTENSION_RELATIONSHIPS),
            ] {
                let name =
                    format!("Snapshot/Terminology/sct2_{kind}_Snapshot_EE1000181_20240601.txt");
                zip.start_file(name, opts).unwrap();
                zip.write_all(rows.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();
        assert_eq!(stats.concepts, 4);
        let conn = backend.pool().get().unwrap();
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            count("SELECT COUNT(*) FROM concept_hierarchy WHERE child_code = '555001'"),
            1
        );
        assert_eq!(
            count(
                "SELECT COUNT(*) FROM concept_properties p JOIN concepts c ON c.id = p.concept_id
                 WHERE c.code = '789012001' AND p.property = 'inactive' AND p.value = 'true'"
            ),
            1
        );
    }

    #[tokio::test]
    async fn import_snomed_rf2_live_writes_concepts_and_hierarchy() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .expect("live import should succeed");

        assert_eq!(stats.code_systems, 1);
        assert_eq!(stats.concepts, 3); // includes the inactive concept 999999001

        assert_eq!(count_rows(&backend, "code_systems"), 1);
        assert_eq!(count_rows(&backend, "concepts"), 3);
        assert_eq!(count_rows(&backend, "concept_hierarchy"), 1);
    }

    /// An inactive concept (SNOMED 58108001 in the HL7 validator test case
    /// patient-animal) is imported and validates as a known code, not as an
    /// unknown one.
    #[tokio::test]
    async fn import_snomed_rf2_inactive_concepts_validate_as_inactive() {
        use crate::traits::CodeSystemOperations;
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();
        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .expect("live import should succeed");
        let resp = backend
            .validate_code(
                &ctx,
                crate::types::ValidateCodeRequest {
                    system: Some("http://snomed.info/sct".into()),
                    code: "999999001".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(resp.result, "{resp:?}");
        assert_eq!(resp.display.as_deref(), Some("Inactive concept"));
        assert!(
            !resp.issues.iter().any(|i| i.tx_code == "invalid-code"),
            "{resp:?}"
        );
    }

    #[tokio::test]
    async fn import_snomed_rf2_ignores_full_files_when_snapshot_present() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_full_and_snapshot_rf2_zip();

        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .expect("import should succeed");

        // Identical to the snapshot-only archive: the Full files' poison rows
        // (extra concept 555555001, stale description, duplicate edge) must
        // not be parsed.
        assert_eq!(stats.concepts, 3); // includes the inactive concept 999999001
        assert_eq!(count_rows(&backend, "concepts"), 3);
        assert_eq!(count_rows(&backend, "concept_hierarchy"), 1);
        assert_eq!(count_rows(&backend, "concept_designations"), 11); // the inactive concept's term too
    }

    #[tokio::test]
    async fn import_snomed_rf2_writes_multilingual_designations() {
        use crate::traits::CodeSystemOperations;
        use crate::types::LookupRequest;

        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();

        // 123456001: en×2 + FSN + de = 4 descriptions, plus per preferred
        // synonym a bare-`en` and a dialect preferredForLanguage row
        // (111005 → en + en-US, 111001 → en + en-GB) = 8;
        // 789012001: en FSN + de FSN = 2.
        assert_eq!(count_rows(&backend, "concept_designations"), 11); // includes the inactive concept 999999001

        // displayLanguage=de resolves the German synonym as the display.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    display_language: Some("de".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo Erkrankung"));

        // Without displayLanguage the US-preferred English synonym wins.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo malady"));

        // Dialect-tagged lookup resolves the en-GB preferred term.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    display_language: Some("en-GB".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo disorder"));

        // A region-qualified request falls back to the bare RF2 language
        // tag (RFC 4647 truncation: de-DE → de) — what a browser's
        // Accept-Language header typically produces.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    display_language: Some("de-DE".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo Erkrankung"));
    }

    /// `--languages en` drops the German per-language Description file while
    /// leaving all English content (including `preferredForLanguage` rows)
    /// intact.
    #[tokio::test]
    async fn import_snomed_rf2_language_filter_drops_excluded_languages() {
        use crate::traits::CodeSystemOperations;
        use crate::types::LookupRequest;

        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::parse("en"),
        )
        .await
        .unwrap();

        // Full import yields 10 designation rows (see
        // import_snomed_rf2_writes_multilingual_designations); the 2 German
        // synonyms/FSNs from the per-language Description file are dropped.
        assert_eq!(count_rows(&backend, "concept_designations"), 9); // includes the inactive concept 999999001

        // English lookups behave exactly as without a filter.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo malady"));
        assert!(
            resp.designations
                .iter()
                .all(|d| d.language.as_deref() != Some("de"))
        );
    }

    /// English is always retained even when the filter names only other
    /// languages — display selection depends on it.
    #[tokio::test]
    async fn import_snomed_rf2_language_filter_always_keeps_english() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::parse("de"),
        )
        .await
        .unwrap();

        // en is force-retained alongside the requested de, so the result is
        // identical to an unfiltered import.
        assert_eq!(count_rows(&backend, "concept_designations"), 11); // includes the inactive concept 999999001
    }

    #[test]
    fn rf2_filename_language_extraction() {
        assert_eq!(
            rf2_filename_language(
                "Snapshot/Terminology/sct2_Description_Snapshot-en_INT_20240101.txt"
            )
            .as_deref(),
            Some("en")
        );
        assert_eq!(
            rf2_filename_language(
                "Snapshot/Refset/Language/der2_cRefset_LanguageSnapshot-da_DK1000005_20240331.txt"
            )
            .as_deref(),
            Some("da")
        );
        assert_eq!(
            rf2_filename_language("Full/Terminology/sct2_Description_Full-en-gb_INT_20240101.txt")
                .as_deref(),
            Some("en-gb")
        );
        // Concept/Relationship files carry no language tag.
        assert_eq!(
            rf2_filename_language("Snapshot/Terminology/sct2_Concept_Snapshot_INT_20240101.txt"),
            None
        );
    }

    /// A national-edition style archive with no English content at all:
    /// Danish synonyms preferred via the Danish language refset (which is in
    /// the dialect table → tagged `da-DK` + `da`) and German synonyms
    /// preferred via the German refset (not in the table → bare `de` only).
    #[tokio::test]
    async fn import_snomed_rf2_national_edition_languages() {
        use crate::traits::CodeSystemOperations;
        use crate::types::LookupRequest;

        const NE_CONCEPT_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tdefinitionStatusId\r\n\
123456001\t20240101\t1\t900000000000207008\t900000000000074008\r\n";
        const NE_DESCRIPTION_DA_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
411001\t20240101\t1\t900000000000207008\t123456001\tda\t900000000000013009\tFoo sygdom\t900000000000448009\r\n";
        const NE_DESCRIPTION_DE_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tconceptId\tlanguageCode\ttypeId\tterm\tcaseSignificanceId\r\n\
411002\t20240101\t1\t900000000000207008\t123456001\tde\t900000000000013009\tFoo Erkrankung\t900000000000448009\r\n";
        // 554461000005103 = Danish language refset (in LANG_REFSET_DIALECTS),
        // 722130004 = German language refset (deliberately not in the table).
        const NE_LANGUAGE_REFSET_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\tacceptabilityId\r\n\
N1\t20240101\t1\t900000000000207008\t554461000005103\t411001\t900000000000548007\r\n\
N2\t20240101\t1\t900000000000207008\t722130004\t411002\t900000000000548007\r\n";
        const NE_RELATIONSHIP_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\tsourceId\tdestinationId\trelationshipGroup\ttypeId\tcharacteristicTypeId\tmodifierId\r\n";

        let tmp = NamedTempFile::new().unwrap();
        {
            let mut zip = zip::ZipWriter::new(tmp.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in [
                (
                    "Snapshot/Terminology/sct2_Concept_Snapshot_NE_20240101.txt",
                    NE_CONCEPT_TSV,
                ),
                (
                    "Snapshot/Terminology/sct2_Description_Snapshot-da_NE_20240101.txt",
                    NE_DESCRIPTION_DA_TSV,
                ),
                (
                    "Snapshot/Terminology/sct2_Description_Snapshot-de_NE_20240101.txt",
                    NE_DESCRIPTION_DE_TSV,
                ),
                (
                    "Snapshot/Refset/Language/der2_cRefset_LanguageSnapshot-da_NE_20240101.txt",
                    NE_LANGUAGE_REFSET_TSV,
                ),
                (
                    "Snapshot/Terminology/sct2_Relationship_Snapshot_NE_20240101.txt",
                    NE_RELATIONSHIP_TSV,
                ),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }

        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        import_snomed_rf2(
            &backend,
            &ctx,
            tmp.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();

        // Danish refset is in the dialect table: a region-qualified request
        // resolves via the da-DK preferredForLanguage designation.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    display_language: Some("da-DK".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo sygdom"));
        assert!(resp.designations.iter().any(|d| {
            d.language.as_deref() == Some("da-DK")
                && d.use_code.as_deref() == Some("preferredForLanguage")
        }));
        assert!(
            resp.designations
                .iter()
                .any(|d| d.language.as_deref() == Some("da"))
        );

        // German refset is not in the dialect table: preference is still
        // recorded under the bare RF2 language, and a region-qualified
        // request reaches it via RFC 4647 truncation (de-DE → de).
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    display_language: Some("de-DE".into()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(resp.display.as_deref(), Some("Foo Erkrankung"));
        assert!(resp.designations.iter().any(|d| {
            d.language.as_deref() == Some("de")
                && d.use_code.as_deref() == Some("preferredForLanguage")
        }));

        // No English anywhere: the display falls back to a preferred
        // synonym in a non-English language instead of coming up empty.
        let resp = backend
            .lookup(
                &ctx,
                LookupRequest {
                    system: SNOMED_URL.into(),
                    code: "123456001".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(resp.display.is_some());
    }

    /// Simple refset rows: 123456001 is an active member of R1; 789012001 was
    /// a member but its latest row (20240101) retires it.
    const SIMPLE_REFSET_FULL_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\r\n\
m1\t20230101\t1\t900000000000207008\t723264001\t123456001\r\n\
m2\t20230101\t1\t900000000000207008\t723264001\t789012001\r\n\
m2\t20240101\t0\t900000000000207008\t723264001\t789012001\r\n";

    fn make_rf2_zip_with_simple_refset(extra: &[(&str, &str)]) -> NamedTempFile {
        let tmp = make_test_rf2_zip();
        {
            let mut zip = zip::ZipWriter::new_append(tmp.reopen().unwrap()).unwrap();
            let opts = zip::write::SimpleFileOptions::default();
            for (name, body) in extra {
                zip.start_file(*name, opts).unwrap();
                zip.write_all(body.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }
        tmp
    }

    #[test]
    fn parse_simple_refsets_keeps_latest_row_per_member() {
        let mut latest = HashMap::new();
        let mut errors = Vec::new();
        parse_simple_refsets(SIMPLE_REFSET_FULL_TSV.as_bytes(), &mut latest, &mut errors);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(
            active_members(latest),
            vec![("723264001".to_string(), "123456001".to_string())]
        );
    }

    /// The Simple refset file is imported into `refset_members` (and so is
    /// the SimpleMap file next to it: ECL `^` works on any reference set of
    /// concepts), a re-import replaces the rows, and ECL `^` reads them.
    #[tokio::test]
    async fn import_snomed_rf2_writes_simple_refset_members() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_rf2_zip_with_simple_refset(&[
            (
                "Full/Refset/Content/der2_Refset_SimpleFull_INT_20240101.txt",
                SIMPLE_REFSET_FULL_TSV,
            ),
            (
                "Snapshot/Refset/Map/der2_sRefset_SimpleMapSnapshot_INT_20240101.txt",
                "id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\tmapTarget\r\n\
                 x1\t20240101\t1\t900000000000207008\t446608001\t789012001\tC00\r\n",
            ),
        ]);
        for _ in 0..2 {
            import_snomed_rf2(
                &backend,
                &ctx,
                zip_file.path(),
                500,
                false,
                &LanguageFilter::default(),
            )
            .await
            .expect("import should succeed");
        }
        assert_eq!(count_rows(&backend, "refset_members"), 2);

        let conn = backend.pool().get().unwrap();
        let members = crate::ecl::parse_and_evaluate(&conn, "snomed-ct|20240101", "^ 723264001")
            .expect("ECL ^ evaluates");
        assert_eq!(
            members.iter().map(|c| c.code.as_str()).collect::<Vec<_>>(),
            ["123456001"]
        );
    }

    /// The concept model tables: concept metadata and description terms in
    /// id order, every relationship with its group (concrete values
    /// marked), and the MRCM rules that apply to expressions; the model is
    /// built from them.
    #[tokio::test]
    async fn import_snomed_rf2_writes_the_concept_model() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_rf2_zip_with_simple_refset(&[
            (
                "Snapshot/Terminology/sct2_RelationshipConcreteValues_Snapshot_INT_20240101.txt",
                "id\teffectiveTime\tactive\tmoduleId\tsourceId\tvalue\trelationshipGroup\ttypeId\tcharacteristicTypeId\tmodifierId\r\n\
                 c1\t20240101\t1\t900000000000207008\t789012001\t#5\t1\t123456001\t900000000000011006\t900000000000451002\r\n",
            ),
            (
                "Snapshot/Refset/Metadata/der2_cissccRefset_MRCMAttributeDomainSnapshot_INT_20240101.txt",
                "id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\tdomainId\tgrouped\tattributeCardinality\tattributeInGroupCardinality\truleStrengthId\tcontentTypeId\r\n\
                 d1\t20240101\t1\t900000000000012004\t723561005\t123456001\t789012001\t1\t0..*\t0..1\t723597001\t723596005\r\n\
                 d2\t20240101\t1\t900000000000012004\t723561005\t123456001\t789012001\t1\t0..*\t0..1\t723597001\t723594008\r\n",
            ),
        ]);
        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .expect("import should succeed");
        assert_eq!(count_rows(&backend, "snomed_concepts"), 3);
        assert_eq!(count_rows(&backend, "snomed_relationships"), 2);
        // The precoordinated-only rule (723594008) is left out.
        assert_eq!(count_rows(&backend, "snomed_mrcm"), 1);
        let conn = backend.pool().get().unwrap();
        let rows = crate::snomed::store::concepts_sqlite(
            &conn,
            "snomed-ct|20240101",
            &["123456001".to_string()],
        )
        .unwrap();
        let row = &rows["123456001"].row;
        assert_eq!(
            row.terms,
            [
                "Foo disorder",
                "Foo disorder (disorder)",
                "Foo malady",
                "Foo Erkrankung"
            ]
        );
        assert_eq!(row.effective_time.as_deref(), Some("20240101"));
        assert!(row.active && row.primitive);
        let model = crate::snomed::store::load_sqlite(&conn, "snomed-ct|20240101")
            .unwrap()
            .expect("a model");
        let bar = model.idx("789012001").unwrap();
        assert_eq!(
            model.parents[bar as usize],
            [model.idx("123456001").unwrap()]
        );
        assert_eq!(model.rels[bar as usize].len(), 1);
        assert_eq!(model.rels[bar as usize][0].group, 1);
        assert_eq!(model.domains.len(), 1);
    }

    #[tokio::test]
    async fn import_snomed_rf2_idempotent_reimport() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();
        import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();

        assert_eq!(count_rows(&backend, "code_systems"), 1);
        assert_eq!(count_rows(&backend, "concepts"), 3); // includes the inactive concept 999999001
        assert_eq!(count_rows(&backend, "concept_hierarchy"), 1);
    }

    #[tokio::test]
    async fn import_snomed_rf2_batching_preserves_all_concepts() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = make_test_rf2_zip();

        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            1,
            false,
            &LanguageFilter::default(),
        )
        .await
        .unwrap();

        assert_eq!(stats.concepts, 3); // includes the inactive concept 999999001
        assert_eq!(count_rows(&backend, "concepts"), 3);
    }

    const ASSOCIATION_REFSET_TSV: &str = "\
id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\ttargetComponentId\r\n\
A1\t20240101\t1\t900000000000207008\t900000000000526001\t999999001\t123456001\r\n";

    #[test]
    fn association_map_prefixes_follow_the_snomed_url() {
        assert_eq!(
            SNOMED_ASSOC_MAP_URL_PREFIX,
            format!("{SNOMED_URL}?fhir_cm=")
        );
    }

    #[tokio::test]
    async fn import_snomed_rf2_ranks_association_concept_maps_as_owner() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();
        let zip_file = NamedTempFile::with_suffix(".zip").unwrap();
        {
            let mut zip = zip::ZipWriter::new(zip_file.reopen().unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in [
                (
                    "Snapshot/Terminology/sct2_Concept_Snapshot_INT_20240101.txt",
                    CONCEPT_TSV,
                ),
                (
                    "Snapshot/Terminology/sct2_Description_Snapshot-en_INT_20240101.txt",
                    DESCRIPTION_TSV,
                ),
                (
                    "Snapshot/Terminology/sct2_Relationship_Snapshot_INT_20240101.txt",
                    RELATIONSHIP_TSV,
                ),
                (
                    "Snapshot/Refset/Content/der2_cRefset_AssociationSnapshot_INT_20240101.txt",
                    ASSOCIATION_REFSET_TSV,
                ),
            ] {
                zip.start_file(name, opts).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }

        let stats = import_snomed_rf2(
            &backend,
            &ctx,
            zip_file.path(),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await
        .expect("live import should succeed");
        assert_eq!(stats.concept_maps, 1, "{:?}", stats.errors);

        let map_url = format!("{SNOMED_ASSOC_MAP_URL_PREFIX}900000000000526001");
        let stored = |backend: &SqliteTerminologyBackend| -> (String, Option<i32>, String) {
            let conn = backend.pool().get().unwrap();
            conn.query_row(
                "SELECT m.id, m.authority_rank, e.target_code
                   FROM concept_maps m JOIN concept_map_elements e ON e.map_id = m.id
                  WHERE m.url = ?1",
                [&map_url],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap()
        };
        assert_eq!(
            stored(&backend),
            (
                format!("{SNOMED_ASSOC_MAP_ID_PREFIX}900000000000526001"),
                Some(crate::import::bundle_parser::AUTHORITY_OWNER),
                "123456001".to_string()
            )
        );

        // The fork stores one ConceptMap row per (url, version), so an import
        // replaces the importer's map only when it names the same version; a
        // version-less copy would be stored next to it as another version
        // (upstream keys maps on the url alone). The replacement therefore
        // carries the version the importer wrote.
        let owned_version: Option<String> = backend
            .pool()
            .get()
            .unwrap()
            .query_row(
                "SELECT version FROM concept_maps WHERE url = ?1",
                [&map_url],
                |row| row.get(0),
            )
            .unwrap();
        assert!(owned_version.is_some(), "the importer versions its maps");
        let replacement = serde_json::json!({
            "resourceType": "Bundle",
            "type": "collection",
            "entry": [{"resource": {
                "resourceType": "ConceptMap",
                "id": "replacement",
                "url": map_url,
                "version": owned_version,
                "status": "active",
                "group": [{
                    "source": SNOMED_URL,
                    "target": SNOMED_URL,
                    "element": [{
                        "code": "999999001",
                        "target": [{"code": "789012001", "equivalence": "equivalent"}]
                    }]
                }]
            }}]
        });
        let refused = backend
            .import_bundle(&ctx, &serde_json::to_vec(&replacement).unwrap())
            .await
            .unwrap();
        assert_eq!(refused.concept_maps, 0);
        assert_eq!(refused.errors.len(), 1, "{:?}", refused.errors);
        assert!(
            refused.errors[0].contains("authoritative source"),
            "{:?}",
            refused.errors
        );
        assert_eq!(
            stored(&backend),
            (
                format!("{SNOMED_ASSOC_MAP_ID_PREFIX}900000000000526001"),
                Some(crate::import::bundle_parser::AUTHORITY_OWNER),
                "123456001".to_string()
            )
        );
    }

    #[tokio::test]
    async fn import_snomed_rf2_missing_file_returns_error() {
        let backend = SqliteTerminologyBackend::in_memory().unwrap();
        let ctx = TenantContext::system();

        let result = import_snomed_rf2(
            &backend,
            &ctx,
            Path::new("/nonexistent/snomed.zip"),
            500,
            false,
            &LanguageFilter::default(),
        )
        .await;
        assert!(result.is_err());
    }
}
