//! ElementDefinition-id → nested tree reconstruction.
//!
//! Each ElementDefinition is applied by navigating its `id` absolutely from
//! the root, segment by segment (`name` or `name:sliceName`), creating empty
//! intermediate nodes as needed — which is what makes sparse differentials
//! work without snapshot generation. Choice (`foo[x]`) expansion also lives
//! here: the `[x]` element becomes a `choices` declarer plus one `choiceOf`
//! branch element per type.

use super::{Ed, EdConstraint, EdDiscriminator, EdType};
use crate::schema::{Binding, Constraint, FhirSchema};
use indexmap::IndexMap;
use std::sync::Arc;

/// One `id` step: an element name plus an optional slice name.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Segment {
    pub name: String,
    pub slice: Option<String>,
}

/// Most segments an ElementDefinition id may have below its root. The tree
/// built from the ids, and every walk over it (finalizing it, validating
/// against the schema, dropping it), is as deep as the longest id, and one
/// id string is not bounded by JSON's nesting limit. The deepest element
/// paths in the core specification have about a dozen segments.
pub(super) const MAX_ID_SEGMENTS: usize = 64;

/// Parse an ElementDefinition id into segments, dropping the root segment.
/// `"Patient.identifier:mrn.system"` → `[identifier:mrn, system]`.
pub(super) fn parse_segments(id: &str) -> Result<Vec<Segment>, String> {
    let mut parts = id.split('.');
    let root = parts.next().ok_or("empty id")?;
    if root.is_empty() {
        return Err("empty root segment".to_string());
    }
    let mut segments = Vec::new();
    for part in parts {
        if segments.len() == MAX_ID_SEGMENTS {
            return Err(format!("more than {MAX_ID_SEGMENTS} segments"));
        }
        if part.is_empty() {
            return Err("empty segment".to_string());
        }
        match part.split_once(':') {
            Some((name, slice)) if !name.is_empty() && !slice.is_empty() => {
                segments.push(Segment {
                    name: name.to_string(),
                    slice: Some(slice.to_string()),
                });
            }
            Some(_) => {
                let shown: String = part.chars().take(200).collect();
                return Err(format!("malformed slice segment '{shown}'"));
            }
            None => segments.push(Segment {
                name: part.to_string(),
                slice: None,
            }),
        }
    }
    Ok(segments)
}

/// A node of the element tree under construction.
#[derive(Debug, Default)]
pub(super) struct Node {
    /// The element name this node sits under (used for extension-sugar
    /// detection on `extension`/`modifierExtension`).
    pub element_name: String,
    /// Accumulated element-level keywords. Boxed so that [`finalize`], which
    /// recurses once per id segment and twice per slice segment, moves a
    /// pointer through each frame and not the schema itself.
    pub schema: Box<FhirSchema>,
    pub children: IndexMap<String, Node>,
    pub slices: IndexMap<String, SliceNode>,
    /// Slicing declaration from the sliced element's own ED.
    pub discriminators: Vec<EdDiscriminator>,
    pub slicing_rules: Option<String>,
    pub slicing_ordered: Option<bool>,
    /// `max: "0"` — the element is prohibited; recorded on the parent's
    /// `excluded` and the subtree is dropped.
    pub dead: bool,
    /// The ED's `type[].code`s, for `type` slice discriminators.
    pub type_codes: Vec<String>,
    /// The ED's `type[].profile`s, for `profile` slice discriminators.
    pub type_profiles: Vec<String>,
    /// The ED's `type[].targetProfile`s, for `type`/`profile` slice
    /// discriminators through `resolve()`.
    pub type_target_profiles: Vec<String>,
    /// `(profile, element id)` of type profiles that name an element of
    /// the profile (`elementdefinition-profile-element`).
    pub profile_elements: Vec<(String, String)>,
}

impl Node {
    pub(super) fn new(element_name: String) -> Self {
        Self {
            element_name,
            ..Default::default()
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct SliceNode {
    pub node: Node,
    pub min: Option<u64>,
    pub max: Option<u64>,
    /// `type[0] == Extension` with a profile: compiles to the parent-level
    /// `extensions` sugar instead of raw slicing.
    pub extension_profile: Option<String>,
}

/// Apply one ElementDefinition at its navigated position.
pub(super) fn apply(root: &mut Node, segments: &[Segment], ed: &Ed, warnings: &mut Vec<String>) {
    let Some((last, parents)) = segments.split_last() else {
        return;
    };
    apply_below(root, parents, last, ed, warnings);
}

/// Navigate `parents` from `node`, then apply the ED at `last`.
///
/// A `foo[x]` step does not name an element of the data: the children a
/// snapshot lists under `value[x]` (`value[x].system`, `value[x].code`)
/// constrain the concrete branch (`valueQuantity`). A step written as a type
/// slice (`value[x]:valueQuantity`) names its branch directly; a bare
/// `foo[x]` step resolves through the choice declarer when it allows a
/// single type. Before, these children landed under a literal `value[x]`
/// element no data key ever matches, so the fixed `system`/`code` of the
/// core blood-pressure components were never checked.
fn apply_below(
    node: &mut Node,
    parents: &[Segment],
    last: &Segment,
    ed: &Ed,
    warnings: &mut Vec<String>,
) {
    if node.dead {
        return;
    }
    let Some((seg, rest)) = parents.split_first() else {
        apply_last(node, last, ed, warnings);
        return;
    };
    if let Some(base_name) = seg.name.strip_suffix("[x]") {
        let branch = match &seg.slice {
            Some(slice) => Some(slice.clone()),
            None => node
                .children
                .get(base_name)
                .and_then(|declarer| declarer.schema.choices.as_ref())
                .filter(|choices| choices.len() == 1)
                .map(|choices| choices[0].clone()),
        };
        if let Some(branch) = branch {
            let child = node
                .children
                .entry(branch.clone())
                .or_insert_with(|| Node::new(branch));
            apply_below(child, rest, last, ed, warnings);
            return;
        }
    }
    let child = descend(node, seg);
    apply_below(child, rest, last, ed, warnings);
}

/// Apply an ED whose final id segment is `last` under `node`.
fn apply_last(node: &mut Node, last: &Segment, ed: &Ed, warnings: &mut Vec<String>) {
    // Explicit choice-branch constraint: `value[x]:valueQuantity`.
    if let (true, Some(slice)) = (last.name.ends_with("[x]"), &last.slice) {
        let branch = node
            .children
            .entry(slice.clone())
            .or_insert_with(|| Node::new(slice.clone()));
        apply_element_content(branch, ed, warnings);
        return;
    }

    // Slice definition: `identifier:mrn`.
    if let Some(slice_name) = &last.slice {
        let element = node
            .children
            .entry(last.name.clone())
            .or_insert_with(|| Node::new(last.name.clone()));
        let slice = element.slices.entry(slice_name.clone()).or_default();
        slice.min = ed.min;
        slice.max = parse_numeric_max(ed.max.as_deref());
        if matches!(
            element.element_name.as_str(),
            "extension" | "modifierExtension"
        ) && let Some(first) = ed.types.first()
            && first.code == "Extension"
            && let Some(profile) = first.profile.first()
        {
            slice.extension_profile = Some(profile.clone());
        }
        record_types(&mut slice.node, ed);
        // Value-level keywords on the slice ED itself apply to the slice
        // schema (shape/cardinality were consumed above as slice bounds).
        apply_value_keywords(&mut slice.node.schema, ed, warnings);
        return;
    }

    // Choice element: `deceased[x]` — declarer + one branch per type.
    if let Some(base_name) = last.name.strip_suffix("[x]") {
        apply_choice(node, base_name, ed, warnings);
        return;
    }

    // Plain element.
    let name = last.name.clone();
    if ed.max.as_deref() == Some("0") {
        push_unique(&mut node.schema.excluded, &name);
        let element = node
            .children
            .entry(name.clone())
            .or_insert_with(|| Node::new(name.clone()));
        element.dead = true;
        return;
    }
    if ed.min.unwrap_or(0) >= 1 {
        push_unique(&mut node.schema.required, &name);
    }
    let element = node
        .children
        .entry(name.clone())
        .or_insert_with(|| Node::new(name));
    if let Some(slicing) = &ed.slicing {
        element.discriminators = slicing.discriminator.clone();
        element.slicing_rules = slicing.rules.clone();
        element.slicing_ordered = slicing.ordered;
    }
    apply_shape(element, ed);
    apply_informational(element, ed);
    apply_element_content(element, ed, warnings);
}

/// The informational mirrors (never enforced): `mustSupport`, `isModifier`,
/// `isSummary`, and the `short` human label.
fn apply_informational(element: &mut Node, ed: &Ed) {
    if ed.must_support == Some(true) {
        element.schema.must_support = Some(true);
    }
    if ed.is_modifier == Some(true) {
        element.schema.modifier = Some(true);
    }
    if ed.is_summary == Some(true) {
        element.schema.summary = Some(true);
    }
    if element.schema.short.is_none() {
        element.schema.short = ed.short.clone();
    }
}

fn descend<'a>(node: &'a mut Node, seg: &Segment) -> &'a mut Node {
    let child = node
        .children
        .entry(seg.name.clone())
        .or_insert_with(|| Node::new(seg.name.clone()));
    match &seg.slice {
        Some(slice) => &mut child.slices.entry(slice.clone()).or_default().node,
        None => child,
    }
}

/// Array-ness comes from `base.max` when present (profiles constrain the
/// count, not the shape), else the ED's own `max`/`min`.
fn apply_shape(element: &mut Node, ed: &Ed) {
    let shape_max = ed
        .base
        .as_ref()
        .and_then(|b| b.max.as_deref())
        .or(ed.max.as_deref());
    let is_array = match shape_max {
        Some("*") => true,
        Some(n) => n.parse::<u64>().map(|n| n > 1).unwrap_or(false),
        None => ed.min.unwrap_or(0) > 1,
    };
    if is_array {
        element.schema.array = Some(true);
        if let Some(min) = ed.min
            && min > 0
        {
            element.schema.min = Some(min);
        }
        if let Some(max) = parse_numeric_max(ed.max.as_deref()) {
            element.schema.max = Some(max);
        }
    }
}

/// Remember an ED's type codes and type profiles on its node: `type` and
/// `profile` slice discriminators read them (they never reach the schema).
fn record_types(node: &mut Node, ed: &Ed) {
    if ed.types.is_empty() {
        return;
    }
    node.type_codes = ed.types.iter().map(EdType::effective_code).collect();
    node.type_profiles = ed
        .types
        .iter()
        .flat_map(|t| t.profile.iter().cloned())
        .collect();
    node.type_target_profiles = ed
        .types
        .iter()
        .flat_map(|t| t.target_profile.iter().cloned())
        .collect();
    node.profile_elements = ed.types.iter().flat_map(EdType::profile_elements).collect();
}

/// Type reference, contentReference, and the value-level keywords.
fn apply_element_content(element: &mut Node, ed: &Ed, warnings: &mut Vec<String>) {
    record_types(element, ed);
    match ed.types.len() {
        0 => {
            if let Some(reference) = &ed.content_reference {
                match parse_content_reference(reference) {
                    Some(segments) => element.schema.element_reference = Some(segments),
                    None => warnings.push(format!(
                        "{}: unparseable contentReference '{reference}'",
                        ed.path
                    )),
                }
            }
        }
        1 => {
            let t = &ed.types[0];
            // `Element.id`-derived elements are `string`, not the `id` the
            // (inconsistent) fhir-type extension may claim (#424).
            element.schema.type_ = Some(
                ed.value_type_override()
                    .map(str::to_string)
                    .unwrap_or_else(|| t.effective_code()),
            );
            if !t.target_profile.is_empty() {
                element.schema.refers = Some(t.target_profile.clone());
            }
            if !t.profile.is_empty() && t.effective_code() != "Extension" {
                element.schema.type_profiles = Some(t.profile.clone());
            }
        }
        _ if is_resource_slot(ed) => {
            // A resource slot narrowed to several resource types, each with
            // its own profile (DTR's `Parameters.parameter:order.resource`:
            // Appointment | Encounter | … | ServiceRequest). The element stays
            // `Resource` (its schema follows the data's `resourceType`) and
            // the profiles of every listed type apply to a resource of that
            // type only (see `with_type_profiles`). Taking the first type
            // judged a ServiceRequest as an Appointment.
            element.schema.type_ = Some("Resource".to_string());
            let profiles: Vec<String> = ed
                .types
                .iter()
                .flat_map(|t| t.profile.iter().cloned())
                .collect();
            if !profiles.is_empty() {
                element.schema.type_profiles = Some(profiles);
            }
        }
        _ => {
            // Multiple types without `[x]` should not occur; take the first.
            warnings.push(format!(
                "{}: multiple types without [x]; using the first",
                ed.path
            ));
            element.schema.type_ = Some(
                ed.value_type_override()
                    .map(str::to_string)
                    .unwrap_or_else(|| ed.types[0].effective_code()),
            );
        }
    }
    apply_value_keywords(&mut element.schema, ed, warnings);
}

/// An element holding a resource (`….resource`, `….contained`) whose types
/// are all resource types.
fn is_resource_slot(ed: &Ed) -> bool {
    let last = ed.path.rsplit('.').next().unwrap_or_default();
    matches!(last, "resource" | "contained")
        && ed.types.iter().all(|t| {
            t.effective_code()
                .starts_with(|c: char| c.is_ascii_uppercase())
        })
}

/// Binding, constraints, fixed/pattern — the keywords that apply to a value
/// wherever the ED lands (plain element, choice branch, or slice schema).
fn apply_value_keywords(schema: &mut FhirSchema, ed: &Ed, _warnings: &mut Vec<String>) {
    if let Some(binding) = &ed.binding
        && let Some(value_set) = &binding.value_set
    {
        schema.binding = Some(Binding {
            value_set: value_set.clone(),
            strength: binding.strength.clone(),
        });
    }
    // A required additional binding on a binding that is not itself
    // enforced (example/preferred) is the one to check.
    if let Some(binding) = &ed.binding
        && !matches!(binding.strength.as_deref(), Some("required" | "extensible"))
        && let Some(value_set) = binding.required_additional()
    {
        schema.binding = Some(Binding {
            value_set,
            strength: Some("required".to_string()),
        });
    }
    apply_constraints(schema, &ed.constraint, false);
    for (key, value) in &ed.rest {
        if let Some(rest) = key.strip_prefix("fixed")
            && !rest.is_empty()
            && !key.starts_with('_')
        {
            schema.fixed = Some(value.clone());
        } else if let Some(rest) = key.strip_prefix("pattern")
            && !rest.is_empty()
            && !key.starts_with('_')
        {
            schema.pattern = Some(value.clone());
        } else if let Some(rest) = key.strip_prefix("minValue")
            && !rest.is_empty()
        {
            schema.min_value = Some(value.clone());
        } else if let Some(rest) = key.strip_prefix("maxValue")
            && !rest.is_empty()
        {
            schema.max_value = Some(value.clone());
        } else if key == "maxLength" {
            schema.max_length = value.as_u64().filter(|n| *n > 0);
        } else if key == "mustHaveValue" {
            schema.must_have_value = value.as_bool().filter(|b| *b);
        } else if key == "valueAlternatives" {
            let urls: Vec<String> = value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            if !urls.is_empty() {
                schema.value_alternatives = Some(urls);
            }
        } else if key == "extension" {
            for ext in value.as_array().into_iter().flatten() {
                if ext.get("url").and_then(serde_json::Value::as_str)
                    == Some("http://hl7.org/fhir/StructureDefinition/minLength")
                {
                    schema.min_length = ext.get("valueInteger").and_then(serde_json::Value::as_u64);
                }
                let url = ext.get("url").and_then(serde_json::Value::as_str);
                if url
                    == Some(
                        "http://hl7.org/fhir/5.0/StructureDefinition/extension-ElementDefinition.mustHaveValue",
                    )
                    && ext.get("valueBoolean").and_then(serde_json::Value::as_bool) == Some(true)
                {
                    schema.must_have_value = Some(true);
                }
                if url
                    == Some(
                        "http://hl7.org/fhir/5.0/StructureDefinition/extension-ElementDefinition.valueAlternatives",
                    )
                    && let Some(alt) = ext
                        .get("valueCanonical")
                        .and_then(serde_json::Value::as_str)
                {
                    schema
                        .value_alternatives
                        .get_or_insert_with(Vec::new)
                        .push(alt.to_string());
                }
                if ext.get("url").and_then(serde_json::Value::as_str)
                    == Some("http://hl7.org/fhir/StructureDefinition/maxSize")
                {
                    schema.max_size = ext
                        .get("valueDecimal")
                        .or_else(|| ext.get("valueInteger"))
                        .and_then(serde_json::Value::as_f64)
                        .map(|n| n as u64);
                }
            }
        }
    }
}

/// Carry FHIRPath constraints. On non-root elements the ubiquitous inherited
/// invariants (`ele-1` on every element, `ext-1` on every extension) are
/// dropped — they are enforced once via the `Element`/`Extension` type
/// schemas that join every relevant cooperative set, and carrying them
/// per-element would bloat packs and the deferred-effects list enormously.
pub(super) fn apply_constraints(schema: &mut FhirSchema, constraints: &[EdConstraint], root: bool) {
    for c in constraints {
        if !root && matches!(c.key.as_str(), "ele-1" | "ext-1") {
            continue;
        }
        let Some(expression) = &c.expression else {
            continue; // xpath-only constraint
        };
        schema
            .constraints
            .get_or_insert_with(IndexMap::new)
            .entry(c.key.clone())
            .or_insert_with(|| Constraint {
                expression: expression.clone(),
                severity: c.severity.clone(),
                human: c.human.clone(),
            });
    }
}

/// Expand `foo[x]`: parent gets a `choices` declarer plus one branch element
/// per type, each carrying the value-level keywords of the `[x]` ED.
fn apply_choice(parent: &mut Node, base_name: &str, ed: &Ed, warnings: &mut Vec<String>) {
    if ed.max.as_deref() == Some("0") {
        push_unique(&mut parent.schema.excluded, base_name);
        return;
    }
    if ed.min.unwrap_or(0) >= 1 {
        push_unique(&mut parent.schema.required, base_name);
    }

    let mut branch_names = Vec::new();
    for t in &ed.types {
        let code = t.effective_code();
        let branch_name = format!("{base_name}{}", capitalize(&code));
        branch_names.push(branch_name.clone());

        let branch = parent
            .children
            .entry(branch_name.clone())
            .or_insert_with(|| Node::new(branch_name));
        branch.schema.type_ = Some(code);
        branch.schema.choice_of = Some(base_name.to_string());
        if !t.target_profile.is_empty() {
            branch.schema.refers = Some(t.target_profile.clone());
        }
        if !t.profile.is_empty() && t.effective_code() != "Extension" {
            branch.schema.type_profiles = Some(t.profile.clone());
        }
        apply_value_keywords(&mut branch.schema, ed, warnings);
    }

    let declarer = parent
        .children
        .entry(base_name.to_string())
        .or_insert_with(|| Node::new(base_name.to_string()));
    record_types(declarer, ed);
    // A differential `foo[x]` without `type` (a binding or constraint added
    // to `Observation.value[x]`) keeps the base's types: it declares no
    // branches (an empty `choices` list restricts nothing) and its keywords
    // ride on the declarer, which joins whichever branch the data uses.
    if ed.types.is_empty() {
        apply_value_keywords(&mut declarer.schema, ed, warnings);
    }
    match &mut declarer.schema.choices {
        Some(existing) => {
            for name in branch_names {
                if !existing.contains(&name) {
                    existing.push(name);
                }
            }
        }
        None => declarer.schema.choices = Some(branch_names),
    }
}

/// Recursively turn a tree node into a schema, pruning empty nodes.
///
/// The schema stays on the heap from the node to the returned box: a frame
/// of this function is on the stack once per id segment and twice per slice
/// segment, so [`MAX_ID_SEGMENTS`] bounds the stack only while a frame is
/// small.
pub(super) fn finalize(node: Node, warnings: &mut Vec<String>) -> Option<Box<FhirSchema>> {
    let Node {
        element_name: _,
        mut schema,
        children,
        slices,
        discriminators,
        slicing_rules,
        slicing_ordered,
        dead,
        type_codes: _,
        type_profiles: _,
        type_target_profiles: _,
        profile_elements: _,
    } = node;

    if dead {
        return None;
    }

    // Slices on this node (non-sugar) become a slicing definition.
    if !slices.is_empty() {
        let sugar: Vec<&String> = slices
            .iter()
            .filter(|(_, s)| s.extension_profile.is_some())
            .map(|(n, _)| n)
            .collect();
        debug_assert!(
            sugar.is_empty(),
            "extension-sugar slices are lifted by the parent"
        );
        let slicing = super::slicing::build_slicing(
            slices,
            &discriminators,
            slicing_rules,
            slicing_ordered,
            warnings,
        );
        if let Some(slicing) = slicing {
            schema.slicing = Some(slicing);
        }
    }

    // Children: lift extension-sugar slices into our `extensions` map, then
    // finalize the rest into `elements`.
    let mut elements: IndexMap<String, Arc<FhirSchema>> = IndexMap::new();
    for (name, mut child) in children {
        // Extension sugar: slices on an extension child with a type profile
        // become entries in *this* schema's `extensions` map.
        if matches!(
            child.element_name.as_str(),
            "extension" | "modifierExtension"
        ) {
            let mut remaining: IndexMap<String, SliceNode> = IndexMap::new();
            for (slice_name, slice) in std::mem::take(&mut child.slices) {
                match &slice.extension_profile {
                    Some(profile) => {
                        let mut entry = finalize(slice.node, warnings).unwrap_or_default();
                        entry.url = Some(profile.clone());
                        entry.min = slice.min;
                        entry.max = slice.max;
                        schema
                            .extensions
                            .get_or_insert_with(IndexMap::new)
                            .insert(slice_name, Arc::from(entry));
                    }
                    None => {
                        remaining.insert(slice_name, slice);
                    }
                }
            }
            child.slices = remaining;
        }
        if let Some(child_schema) = finalize(child, warnings) {
            elements.insert(name, Arc::from(child_schema));
        }
    }
    if !elements.is_empty() {
        schema.elements = Some(elements);
    }

    if is_empty(&schema) {
        None
    } else {
        Some(schema)
    }
}

/// Whether nothing was recorded on `schema`. Kept out of line so the default
/// schema it compares against is not part of [`finalize`]'s frame.
#[inline(never)]
fn is_empty(schema: &FhirSchema) -> bool {
    *schema == FhirSchema::default()
}

fn parse_numeric_max(max: Option<&str>) -> Option<u64> {
    match max {
        Some("*") | None => None,
        Some(n) => n.parse().ok(),
    }
}

fn parse_content_reference(reference: &str) -> Option<Vec<String>> {
    // `#A.b` names an element of the base type `A`; `<canonical>#A.b` (as the
    // SQL on FHIR ViewDefinition uses) names one of that canonical's schema.
    let (canonical, path) = reference.split_once('#')?;
    let mut parts = path.split('.');
    let root = parts.next()?;
    if root.is_empty() {
        return None;
    }
    let root = if canonical.is_empty() {
        root
    } else {
        canonical
    };
    let mut segments = vec![root.to_string()];
    for part in parts {
        if part.is_empty() {
            return None;
        }
        segments.push("elements".to_string());
        segments.push(part.to_string());
    }
    if segments.len() == 1 {
        return None; // reference to a whole root — not an element reference
    }
    Some(segments)
}

fn push_unique(list: &mut Option<Vec<String>>, value: &str) {
    let list = list.get_or_insert_with(Vec::new);
    if !list.iter().any(|v| v == value) {
        list.push(value.to_string());
    }
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod content_reference_tests {
    #[test]
    fn canonical_content_references_parse() {
        let local = super::parse_content_reference("#Bundle.link");
        assert_eq!(
            local,
            Some(vec!["Bundle".into(), "elements".into(), "link".into()])
        );
        // Upstream #410 form: the canonical names the schema the path is in
        // (resolved by URL in the registry), not the path's first segment.
        assert_eq!(
            super::parse_content_reference(
                "http://hl7.org/fhir/StructureDefinition/Bundle#Bundle.link"
            ),
            Some(vec![
                "http://hl7.org/fhir/StructureDefinition/Bundle".into(),
                "elements".into(),
                "link".into()
            ])
        );
        assert_eq!(super::parse_content_reference("Bundle.link"), None);
    }
}
