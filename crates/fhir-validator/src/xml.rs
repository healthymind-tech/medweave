//! Lossless FHIR XML → JSON conversion, driven by the schema registry
//! (feature `xml`).
//!
//! The typed `helios-fhir` models parse XML leniently: unknown elements and
//! attributes vanish, an empty `url=""` disappears, a value the model cannot
//! hold fails the whole parse. Validation then judges something other than
//! what the client sent. This converter follows the FHIR JSON
//! representation rules instead and keeps everything, so the validator sees
//! the instance as written:
//!
//! - element names map to JSON keys one-to-one (choice branches such as
//!   `valueQuantity` included); repeating elements (`array` in any schema of
//!   the element) become arrays;
//! - a primitive's `value` attribute becomes the JSON value — booleans and
//!   numbers typed by the element's FHIR type, a value that does not parse
//!   kept as a string so the validator reports it — and its `id` /
//!   `extension` go to the `_name` sidecar, aligned with `null`s in arrays;
//! - attributes naming an element of the type (`Extension.url`,
//!   `Element.id`) become those elements; any other attribute is kept as
//!   `@name`, which the validator reports as an unknown element;
//! - `Narrative.div` (type `xhtml`) is the XHTML source text;
//! - resource-typed elements (`contained`, `Bundle.entry.resource`) wrap a
//!   resource element, which converts with its own `resourceType`;
//! - an element the schemas do not know is converted structurally (value
//!   attribute or children) under its own name, so it is reported unknown;
//! - non-whitespace text inside a FHIR element is kept as `#text`.
//!
//! The conversion loses one thing XML has and JSON does not: element order.
//! FHIR XML requires the children of an element in the order the
//! definitions give them, so [`read_xml`] checks it while converting and
//! returns the violations next to the JSON, worded as the HL7 validator
//! words them ("As specified by profile …, Element 'x' is out of order
//! (found after y)", error). As in the HL7 validator, each child is
//! compared with the previous child that has a definition (unknown elements
//! are skipped, an id or extension `url` attribute is not an element), so a
//! child placed too early reports once, on the child after it. The order is
//! the order of the definitions' elements, base type first: the packs list
//! each type's elements in StructureDefinition order. The schemas behind
//! the check are the core definitions of the release being read, so a
//! profile cannot change it (profiles cannot reorder elements).

use crate::engine::{ErrorKind, ValidationError};
use crate::resolver::SchemaResolver;
use crate::schema::FhirSchema;
use indexmap::IndexMap;
use serde_json::{Map, Number, Value};
use std::cell::RefCell;
use std::sync::Arc;

const FHIR_NS: &str = "http://hl7.org/fhir";
const XHTML_NS: &str = "http://www.w3.org/1999/xhtml";
/// Depth bound for the schema base/type chains (cycles are malformed packs).
const MAX_CHAIN: usize = 16;

/// A FHIR XML resource read by [`read_xml`].
#[derive(Debug, Clone)]
pub struct XmlResource {
    /// The resource in its JSON form.
    pub resource: Value,
    /// What only the XML form can get wrong: elements out of order
    /// ([`ErrorKind::ElementOrder`], error severity), in document order.
    /// Paths are the validator's dotted paths into `resource`
    /// (`Patient.name.0`, `Bundle.entry.0.resource.name.0`).
    pub issues: Vec<ValidationError>,
}

/// Convert a FHIR XML resource into its JSON form. Errors only on XML that
/// is not well-formed or whose root is not a FHIR element.
pub fn xml_to_json(xml: &str, resolver: &dyn SchemaResolver) -> Result<Value, String> {
    read_xml(xml, resolver).map(|read| read.resource)
}

/// [`xml_to_json`], also reporting the elements out of the order their
/// definitions give (see the module documentation).
pub fn read_xml(xml: &str, resolver: &dyn SchemaResolver) -> Result<XmlResource, String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(xml, options)
        .map_err(|e| format!("XML is not well-formed: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().namespace() != Some(FHIR_NS) {
        return Err(format!(
            "root element '{}' is not in the FHIR namespace ({FHIR_NS})",
            root.tag_name().name()
        ));
    }
    let converter = Converter {
        resolver,
        xml,
        path: RefCell::new(vec![root.tag_name().name().to_string()]),
        issues: RefCell::new(Vec::new()),
    };
    let resource = converter.resource(root);
    Ok(XmlResource {
        resource,
        issues: converter.issues.into_inner(),
    })
}

struct Converter<'r> {
    resolver: &'r dyn SchemaResolver,
    xml: &'r str,
    /// The dotted path of the node being converted (indices only on
    /// repeating elements), for the order issues.
    path: RefCell<Vec<String>>,
    issues: RefCell<Vec<ValidationError>>,
}

/// Where a child's definition sits among its siblings': `(level, position)`
/// with level 0 the base-most schema declaring it (see [`Converter::rank`]).
type Rank = (usize, usize);

/// Element types whose children belong to the enclosing definition (a
/// backbone element's own elements), not to a type of their own.
fn is_backbone(fhir_type: Option<&str>) -> bool {
    matches!(fhir_type, None | Some("BackboneElement" | "Element"))
}

/// `url|version` of a definition, as the HL7 validator names a profile.
fn versioned_url(schema: &FhirSchema) -> Option<String> {
    let url = schema.url.as_deref()?;
    Some(match schema.version.as_deref() {
        Some(version) => format!("{url}|{version}"),
        None => url.to_string(),
    })
}

/// The JSON representation of a FHIR primitive type.
enum Json {
    Bool,
    Integer,
    Decimal,
    String,
}

fn json_kind(fhir_type: &str) -> Json {
    match fhir_type {
        "boolean" => Json::Bool,
        "integer" | "positiveInt" | "unsignedInt" | "integer64" => Json::Integer,
        "decimal" => Json::Decimal,
        _ => Json::String,
    }
}

/// Values collected for one JSON key of an object, in document order.
#[derive(Default)]
struct Slot {
    array: bool,
    primitive: bool,
    values: Vec<Value>,
    sidecars: Vec<Option<Value>>,
}

impl Converter<'_> {
    fn resource(&self, node: roxmltree::Node) -> Value {
        let resource_type = node.tag_name().name();
        let mut scope = Vec::new();
        if let Some(schema) = self.resolver.resolve(resource_type) {
            self.push_chain(&mut scope, schema);
        }
        let owner = scope.first().cloned();
        let mut obj = Map::new();
        obj.insert(
            "resourceType".to_string(),
            Value::String(resource_type.to_string()),
        );
        self.fill(node, &scope, owner.as_deref(), &mut obj);
        Value::Object(obj)
    }

    /// The position of the child `name` among the children `scope`
    /// describes: its declaration in the base-most schema of `scope` that
    /// declares it (`id` and `extension` come from `Element`, a resource's
    /// `text` from `DomainResource`), a choice branch (`valueString`) at its
    /// choice group (`value`). `None` for a name no schema declares.
    fn rank(scope: &[Arc<FhirSchema>], name: &str) -> Option<Rank> {
        scope.iter().enumerate().rev().find_map(|(i, schema)| {
            let elements = schema.elements.as_ref()?;
            let (position, _, element) = elements.get_full(name)?;
            let position = element
                .choice_of
                .as_deref()
                .and_then(|group| elements.get_index_of(group))
                .unwrap_or(position);
            Some((scope.len() - 1 - i, position))
        })
    }

    /// The definition that owns the children of an element of `elements`'
    /// type: the type's own (a datatype's, an extension's); `None` for a
    /// backbone element (or an unresolvable type), whose children the
    /// enclosing definition owns.
    fn child_owner(&self, elements: &[Arc<FhirSchema>]) -> Option<Arc<FhirSchema>> {
        let fhir_type = self.element_type(elements);
        if is_backbone(fhir_type.as_deref()) {
            return None;
        }
        self.resolver.resolve(fhir_type.as_deref()?)
    }

    /// Record the child `name` (index `segment`, empty when it does not
    /// repeat) of the current node as found after `previous`.
    fn out_of_order(&self, owner: Option<&FhirSchema>, name: &str, previous: &str, segment: &str) {
        let path = {
            let mut path = self.path.borrow().clone();
            path.push(name.to_string());
            if !segment.is_empty() {
                path.push(segment.to_string());
            }
            path.join(".")
        };
        let text = format!("Element '{name}' is out of order (found after {previous})");
        let message = match owner.and_then(versioned_url) {
            Some(profile) => format!("As specified by profile {profile}, {text}"),
            None => text,
        };
        self.issues
            .borrow_mut()
            .push(ValidationError::new(ErrorKind::ElementOrder, path, message));
    }

    /// Run `f` with `segments` appended to the current path.
    fn within<T>(&self, segments: &[&str], f: impl FnOnce() -> T) -> T {
        let depth = self.path.borrow().len();
        self.path.borrow_mut().extend(
            segments
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string()),
        );
        let out = f();
        self.path.borrow_mut().truncate(depth);
        out
    }

    /// `schema` and its `base` chain.
    fn push_chain(&self, scope: &mut Vec<Arc<FhirSchema>>, schema: Arc<FhirSchema>) {
        let mut current = Some(schema);
        let mut depth = 0;
        while let Some(schema) = current.take() {
            if depth > MAX_CHAIN || scope.iter().any(|s| Arc::ptr_eq(s, &schema)) {
                break;
            }
            depth += 1;
            current = schema
                .base
                .as_deref()
                .and_then(|b| self.resolver.resolve(b));
            scope.push(schema);
        }
    }

    /// The schemas that describe the children of an element: the element
    /// itself (backbone elements carry their children inline), what its
    /// `elementReference` points at, and its type with that type's bases.
    fn element_scope(&self, element: &Arc<FhirSchema>) -> Vec<Arc<FhirSchema>> {
        let mut scope = vec![Arc::clone(element)];
        if let Some(path) = &element.element_reference
            && let Some(target) = self.element_reference(path)
        {
            scope.push(Arc::clone(&target));
            if let Some(t) = target.type_.as_deref()
                && let Some(schema) = self.resolver.resolve(t)
            {
                self.push_chain(&mut scope, schema);
            }
        }
        if let Some(t) = element.type_.as_deref()
            && let Some(schema) = self.resolver.resolve(t)
        {
            self.push_chain(&mut scope, schema);
        }
        scope
    }

    fn element_reference(&self, segments: &[String]) -> Option<Arc<FhirSchema>> {
        let (root, rest) = segments.split_first()?;
        let mut current = self.resolver.resolve(root)?;
        let mut iter = rest.iter();
        while let Some(marker) = iter.next() {
            if marker != "elements" {
                return None;
            }
            let name = iter.next()?;
            let next = Arc::clone(current.elements.as_ref()?.get(name)?);
            current = next;
        }
        Some(current)
    }

    /// Every schema in `scope` declaring the child `name`.
    fn lookup(&self, scope: &[Arc<FhirSchema>], name: &str) -> Vec<Arc<FhirSchema>> {
        scope
            .iter()
            .filter_map(|s| s.elements.as_ref()?.get(name).cloned())
            .collect()
    }

    /// The element's FHIR type: the first declared one across the schemas
    /// (a referenced element's type when only a reference is given).
    fn element_type(&self, elements: &[Arc<FhirSchema>]) -> Option<String> {
        elements.iter().find_map(|e| e.type_.clone()).or_else(|| {
            elements.iter().find_map(|e| {
                self.element_reference(e.element_reference.as_ref()?)?
                    .type_
                    .clone()
            })
        })
    }

    fn is_primitive_type(&self, fhir_type: &str) -> bool {
        if fhir_type == "xhtml" {
            return false;
        }
        self.resolver
            .resolve(fhir_type)
            .is_some_and(|s| s.is_primitive())
            || fhir_type.starts_with("http://hl7.org/fhirpath/System.")
    }

    /// Convert the attributes and children of `node` into `obj`, checking
    /// the children's order against `scope`; `owner` is the definition the
    /// order issues name.
    fn fill(
        &self,
        node: roxmltree::Node,
        scope: &[Arc<FhirSchema>],
        owner: Option<&FhirSchema>,
        obj: &mut Map<String, Value>,
    ) {
        let mut slots: IndexMap<String, Slot> = IndexMap::new();
        // The last child with a definition: its rank and name.
        let mut last: Option<(Rank, &str)> = None;
        for attr in node.attributes() {
            if attr.namespace().is_some() {
                continue; // xsi:schemaLocation and friends
            }
            let name = attr.name();
            // Only `id` (Element.id) and an extension's `url` are attributes
            // in FHIR XML; any other element is a child element, so
            // `<identifier value="x"/>` keeps `@value` (reported unknown,
            // the HL7 validator's "Undefined attribute '@value'").
            let tag = node.tag_name().name();
            let as_element =
                name == "id" || (name == "url" && matches!(tag, "extension" | "modifierExtension"));
            if !as_element || self.lookup(scope, name).is_empty() {
                obj.insert(format!("@{name}"), Value::String(attr.value().to_string()));
            } else {
                obj.insert(name.to_string(), Value::String(attr.value().to_string()));
            }
        }
        let mut text = String::new();
        for child in node.children() {
            if child.is_text() {
                text.push_str(child.text().unwrap_or_default());
                continue;
            }
            if !child.is_element() {
                continue;
            }
            let name = child.tag_name().name();
            let elements = self.lookup(scope, name);
            let slot = slots.entry(name.to_string()).or_default();
            if elements.iter().any(|e| e.array == Some(true)) {
                slot.array = true;
            }
            // The child's index segment: repeating elements only, as the
            // validator's paths have it.
            let index = if slot.array {
                slot.values.len().to_string()
            } else {
                String::new()
            };
            if !elements.is_empty()
                && let Some(rank) = Self::rank(scope, name)
            {
                if let Some((last_rank, last_name)) = last
                    && rank < last_rank
                {
                    self.out_of_order(owner, name, last_name, &index);
                }
                last = Some((rank, name));
            }
            let fhir_type = self.element_type(&elements);
            match fhir_type.as_deref() {
                _ if elements.is_empty() => {
                    let value = self.within(&[name, &index], || self.unknown(child));
                    slot.values.push(value);
                }
                Some("xhtml") => slot.values.push(Value::String(self.xhtml(child))),
                Some("Resource" | "DomainResource") => {
                    let value = self.within(&[name, &index], || {
                        child
                            .children()
                            .find(|c| c.is_element())
                            .map(|r| self.resource(r))
                            .unwrap_or_else(|| Value::Object(Map::new()))
                    });
                    slot.values.push(value);
                }
                Some(t) if self.is_primitive_type(t) => {
                    slot.primitive = true;
                    let sidecar_key = format!("_{name}");
                    let (value, sidecar) =
                        self.within(&[&sidecar_key, &index], || self.primitive(child, t));
                    slot.values.push(value);
                    slot.sidecars.push(sidecar);
                }
                _ => {
                    let mut child_scope = Vec::new();
                    for e in &elements {
                        for s in self.element_scope(e) {
                            if !child_scope.iter().any(|c| Arc::ptr_eq(c, &s)) {
                                child_scope.push(s);
                            }
                        }
                    }
                    let child_owner = self.child_owner(&elements);
                    let child_owner = child_owner.as_deref().or(owner);
                    let mut child_obj = Map::new();
                    self.within(&[name, &index], || {
                        self.fill(child, &child_scope, child_owner, &mut child_obj)
                    });
                    slot.values.push(Value::Object(child_obj));
                }
            }
        }
        if !text.trim().is_empty() {
            obj.insert("#text".to_string(), Value::String(text.trim().to_string()));
        }
        for (name, slot) in slots {
            let as_array = slot.array || slot.values.len() > 1;
            if slot.primitive {
                let has_sidecar = slot.sidecars.iter().any(Option::is_some);
                if as_array {
                    // Values carried only by extensions: `_name` alone, as
                    // the published JSON writes it.
                    if slot.values.iter().any(|v| !v.is_null()) || !has_sidecar {
                        obj.insert(name.clone(), Value::Array(slot.values));
                    }
                    if has_sidecar {
                        let sidecars = slot
                            .sidecars
                            .into_iter()
                            .map(|s| s.unwrap_or(Value::Null))
                            .collect();
                        obj.insert(format!("_{name}"), Value::Array(sidecars));
                    }
                } else {
                    let value = slot.values.into_iter().next().unwrap_or(Value::Null);
                    let sidecar = slot.sidecars.into_iter().next().flatten();
                    if !value.is_null() || sidecar.is_none() {
                        obj.insert(name.clone(), value);
                    }
                    if let Some(sidecar) = sidecar {
                        obj.insert(format!("_{name}"), sidecar);
                    }
                }
            } else if as_array {
                obj.insert(name, Value::Array(slot.values));
            } else if let Some(value) = slot.values.into_iter().next() {
                obj.insert(name, value);
            }
        }
    }

    /// A primitive element: its JSON value (`Null` without a `value`
    /// attribute) and its sidecar (`id` / `extension`), if any.
    fn primitive(&self, node: roxmltree::Node, fhir_type: &str) -> (Value, Option<Value>) {
        let value = match node.attribute("value") {
            None => Value::Null,
            Some(raw) => typed(raw, fhir_type),
        };
        let mut sidecar = Map::new();
        for attr in node.attributes() {
            match attr.name() {
                "value" if attr.namespace().is_none() => {}
                "id" if attr.namespace().is_none() => {
                    sidecar.insert("id".to_string(), Value::String(attr.value().to_string()));
                }
                _ if attr.namespace().is_some() => {}
                other => {
                    sidecar.insert(format!("@{other}"), Value::String(attr.value().to_string()));
                }
            }
        }
        let mut scope = Vec::new();
        if let Some(element) = self.resolver.resolve("Element") {
            self.push_chain(&mut scope, element);
        }
        let owner = self.resolver.resolve(fhir_type);
        let mut children = Map::new();
        self.fill_children_only(node, &scope, owner.as_deref(), &mut children);
        sidecar.extend(children);
        let sidecar = if sidecar.is_empty() && !value.is_null() {
            None
        } else {
            Some(Value::Object(sidecar))
        };
        (value, sidecar)
    }

    /// [`Self::fill`] without the node's own attributes (a primitive's
    /// attributes are its value and id).
    fn fill_children_only(
        &self,
        node: roxmltree::Node,
        scope: &[Arc<FhirSchema>],
        owner: Option<&FhirSchema>,
        obj: &mut Map<String, Value>,
    ) {
        let mut tmp = Map::new();
        self.fill(node, scope, owner, &mut tmp);
        for (k, v) in tmp {
            if k.starts_with('@') {
                continue;
            }
            obj.insert(k, v);
        }
    }

    /// An element no schema declares: kept, structurally, so the validator
    /// reports it.
    fn unknown(&self, node: roxmltree::Node) -> Value {
        if node.children().all(|c| !c.is_element())
            && let Some(value) = node.attribute("value")
        {
            return Value::String(value.to_string());
        }
        if node.tag_name().namespace() == Some(FHIR_NS)
            && node
                .tag_name()
                .name()
                .starts_with(|c: char| c.is_ascii_uppercase())
            && self.resolver.resolve(node.tag_name().name()).is_some()
        {
            return self.resource(node);
        }
        let mut obj = Map::new();
        self.fill(node, &[], None, &mut obj);
        Value::Object(obj)
    }

    /// The XHTML source of a `div`, with the XHTML namespace declared on it
    /// when the document declared it further up.
    fn xhtml(&self, node: roxmltree::Node) -> String {
        let source = &self.xml[node.range()];
        let declares = source
            .split('>')
            .next()
            .is_some_and(|start| start.contains("xmlns"));
        if !declares && node.tag_name().namespace() == Some(XHTML_NS) {
            let name_end = source
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap_or(source.len());
            let mut out = String::with_capacity(source.len() + 40);
            out.push_str(&source[..name_end]);
            out.push_str(&format!(" xmlns=\"{XHTML_NS}\""));
            out.push_str(&source[name_end..]);
            return out;
        }
        source.to_string()
    }
}

/// A primitive `value` attribute in its JSON form.
fn typed(raw: &str, fhir_type: &str) -> Value {
    match json_kind(fhir_type) {
        Json::Bool => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(raw.to_string()),
        },
        // JSON's number grammar is FHIR's integer/decimal grammar: a value
        // it rejects (`01`, `+1`, `1.`) stays a string for the validator.
        Json::Integer => serde_json::from_str::<Number>(raw)
            .ok()
            .filter(|n| n.is_i64() || n.is_u64())
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(raw.to_string())),
        Json::Decimal => serde_json::from_str::<Number>(raw)
            .map(Value::Number)
            .unwrap_or_else(|_| Value::String(raw.to_string())),
        Json::String => Value::String(raw.to_string()),
    }
}

#[cfg(all(test, feature = "R4"))]
mod tests {
    use super::*;
    use crate::packs::core_registry;
    use helios_fhir::FhirVersion;
    use serde_json::json;

    fn convert(xml: &str) -> Value {
        xml_to_json(xml, core_registry(FhirVersion::R4).as_ref()).unwrap()
    }

    #[test]
    fn primitives_arrays_and_sidecars() {
        let v = convert(
            r#"<Patient xmlns="http://hl7.org/fhir">
                 <id value="p1"/>
                 <active value="true"/>
                 <name><given value="A"/><given id="g2"><extension url="http://x"><valueString value="y"/></extension></given></name>
                 <birthDate value="2000-01-01"/>
                 <multipleBirthInteger value="2"/>
               </Patient>"#,
        );
        assert_eq!(
            v,
            json!({"resourceType": "Patient", "id": "p1", "active": true,
                   "name": [{"given": ["A", null],
                             "_given": [null, {"id": "g2", "extension": [{"url": "http://x", "valueString": "y"}]}]}],
                   "birthDate": "2000-01-01", "multipleBirthInteger": 2})
        );
    }

    #[test]
    fn unknown_content_is_kept() {
        let v = convert(
            r#"<Patient xmlns="http://hl7.org/fhir" foo="1">
                 <gender value="xx"/><bogus value="1"/>
                 <extension url=""><valueString value="nothing"/></extension>
               </Patient>"#,
        );
        assert_eq!(v["@foo"], "1");
        assert_eq!(v["bogus"], "1");
        assert_eq!(v["gender"], "xx");
        assert_eq!(
            v["extension"],
            json!([{"url": "", "valueString": "nothing"}])
        );
    }

    #[test]
    fn narrative_contained_and_bundles() {
        let v = convert(
            r#"<Bundle xmlns="http://hl7.org/fhir"><type value="collection"/>
                 <entry><fullUrl value="urn:uuid:1"/><resource>
                   <Observation><text><status value="generated"/><div xmlns="http://www.w3.org/1999/xhtml"><p>x &amp; y</p></div></text>
                     <contained><Device><id value="d"/></Device></contained>
                     <status value="final"/><code><text value="t"/></code>
                     <valueQuantity><value value="1.50"/><unit value="mg"/></valueQuantity>
                   </Observation></resource></entry>
               </Bundle>"#,
        );
        let obs = &v["entry"][0]["resource"];
        assert_eq!(obs["resourceType"], "Observation");
        assert_eq!(
            obs["text"]["div"],
            r#"<div xmlns="http://www.w3.org/1999/xhtml"><p>x &amp; y</p></div>"#
        );
        assert_eq!(
            obs["contained"],
            json!([{"resourceType": "Device", "id": "d"}])
        );
        assert_eq!(obs["valueQuantity"]["value"].as_f64(), Some(1.5));
        assert_eq!(obs["valueQuantity"]["unit"], "mg");
    }

    #[test]
    fn recursive_elements_and_bad_values() {
        let v = convert(
            r#"<Questionnaire xmlns="http://hl7.org/fhir"><status value="active"/>
                 <item><linkId value="1"/><type value="group"/>
                   <item><linkId value="1.1"/><type value="boolean"/><required value="yes"/></item>
                 </item></Questionnaire>"#,
        );
        assert_eq!(v["item"][0]["item"][0]["linkId"], "1.1");
        // A value the type cannot hold stays a string for the validator.
        assert_eq!(v["item"][0]["item"][0]["required"], "yes");
    }

    /// Differences between two JSON trees, with numbers compared as f64;
    /// `meta` (rewritten in the JSON copies by the corpus' build script) and
    /// XHTML source text are not compared.
    fn diff(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                for (k, v) in x.iter().filter(|(k, _)| *k != "meta") {
                    match y.get(k) {
                        Some(w) => diff(&format!("{path}.{k}"), v, w, out),
                        None => out.push(format!("{path}.{k}: only in XML")),
                    }
                }
                for k in y.keys().filter(|k| *k != "meta" && !x.contains_key(*k)) {
                    out.push(format!("{path}.{k}: only in JSON"));
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (v, w)) in x.iter().zip(y).enumerate() {
                    diff(&format!("{path}[{i}]"), v, w, out);
                }
            }
            (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => {}
            // XHTML is carried as source text; the JSON copies were
            // re-serialised (entities, quoting, empty tags).
            (Value::String(_), Value::String(_)) if path.ends_with(".div") => {}
            _ if a == b => {}
            _ => out.push(format!("{path}: {a} vs {b}")),
        }
    }

    /// The R4 spec examples ship in both formats: converting the XML must
    /// give the published JSON (modulo number formatting and XHTML
    /// whitespace).
    #[test]
    fn r4_spec_examples_convert_to_their_json() {
        let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fhir/tests/data");
        let Ok(dir) = std::fs::read_dir(data.join("xml/R4")) else {
            return; // corpus not checked out
        };
        let registry = core_registry(FhirVersion::R4);
        let (mut compared, mut differing) = (0, Vec::new());
        for entry in dir.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let stem = name.trim_end_matches(".xml");
            let stem = stem.split('(').next().unwrap_or(stem);
            let Ok(json) = std::fs::read_to_string(data.join(format!("json/R4/{stem}.json")))
            else {
                continue;
            };
            let Ok(expected) = serde_json::from_str::<Value>(&json) else {
                continue;
            };
            let xml = std::fs::read_to_string(entry.path()).unwrap();
            let Ok(actual) = xml_to_json(&xml, registry.as_ref()) else {
                differing.push(format!("{name}: conversion failed"));
                continue;
            };
            compared += 1;
            let mut out = Vec::new();
            diff("", &actual, &expected, &mut out);
            if !out.is_empty() {
                differing.push(format!(
                    "{name}: {}",
                    out.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                ));
            }
        }
        assert!(compared > 500, "only {compared} pairs compared");
        assert!(
            differing.is_empty(),
            "{} of {compared} differ:\n{}",
            differing.len(),
            differing
                .iter()
                .take(60)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    /// Only `id` and an extension's `url` are element attributes: a
    /// `value` attribute on a complex element (`<identifier value="x"/>`,
    /// official case `specimendefinition-example-serum-plasma`) or a `url`
    /// attribute on an Attachment is kept as an unknown `@name`.
    #[test]
    fn only_id_and_extension_url_are_attributes() {
        let p = convert(
            r#"<Patient xmlns="http://hl7.org/fhir"><identifier id="i1" value="12345"/>
            <photo url="http://x"/>
            <extension url="http://e"><valueString value="v"/></extension></Patient>"#,
        );
        assert_eq!(p["identifier"][0]["id"], "i1", "{p}");
        assert_eq!(p["identifier"][0]["@value"], "12345", "{p}");
        assert!(p["identifier"][0].get("value").is_none(), "{p}");
        assert_eq!(p["photo"][0]["@url"], "http://x", "{p}");
        assert_eq!(p["extension"][0]["url"], "http://e", "{p}");
    }

    /// `(path, message)` of the order issues of reading `xml` as R4.
    fn order(xml: &str) -> Vec<(String, String)> {
        let read = read_xml(xml, core_registry(FhirVersion::R4).as_ref()).unwrap();
        assert!(
            read.issues
                .iter()
                .all(|i| i.kind == ErrorKind::ElementOrder)
        );
        read.issues
            .into_iter()
            .map(|i| (i.path, i.message))
            .collect()
    }

    fn issue(path: &str, profile: &str, name: &str, after: &str) -> (String, String) {
        (
            path.to_string(),
            format!(
                "As specified by profile http://hl7.org/fhir/StructureDefinition/{profile}|4.0.1, \
                 Element '{name}' is out of order (found after {after})"
            ),
        )
    }

    const P: &str = r#"<Patient xmlns="http://hl7.org/fhir">"#;

    /// Messages, paths and counts as the HL7 validator (7.0.10) reports
    /// them for the same documents.
    #[test]
    fn elements_out_of_order_are_reported_as_the_hl7_validator_does() {
        // Correct order: nothing.
        assert!(
            order(&format!(
                "{P}<id value=\"p\"/><meta><versionId value=\"1\"/></meta>\
                 <text><status value=\"generated\"/><div xmlns=\"http://www.w3.org/1999/xhtml\">x</div></text>\
                 <extension url=\"http://e\"><valueString value=\"v\"/></extension>\
                 <identifier><system value=\"urn:s\"/><value value=\"1\"/></identifier>\
                 <name><use value=\"official\"/><family value=\"D\"/><given value=\"J\"/><given value=\"K\"/></name>\
                 <name><family value=\"E\"/></name><gender value=\"male\"/>\
                 <contact><relationship><text value=\"r\"/></relationship><name><family value=\"X\"/></name></contact></Patient>"
            ))
            .is_empty()
        );
        // A resource's own elements; repeating elements carry an index.
        assert_eq!(
            order(&format!(
                "{P}<gender value=\"male\"/><name><family value=\"D\"/></name><telecom><value value=\"1\"/></telecom></Patient>"
            )),
            [issue("Patient.name.0", "Patient", "name", "gender")]
        );
        // Each child is compared with the one before it, out of order or not.
        assert_eq!(
            order(&format!(
                "{P}<birthDate value=\"2000-01-01\"/><gender value=\"male\"/><name><family value=\"D\"/></name><active value=\"true\"/></Patient>"
            )),
            [
                issue("Patient.gender", "Patient", "gender", "birthDate"),
                issue("Patient.name.0", "Patient", "name", "gender"),
                issue("Patient.active", "Patient", "active", "name"),
            ]
        );
        // A repeating element split by another one.
        assert_eq!(
            order(&format!(
                "{P}<name><family value=\"A\"/></name><gender value=\"male\"/><name><family value=\"B\"/></name><name><family value=\"C\"/></name></Patient>"
            )),
            [issue("Patient.name.1", "Patient", "name", "gender")]
        );
        // Inherited elements: `id` (Resource) after `meta`, `text`
        // (DomainResource) after `contained`, `extension` after a
        // Patient element and after `modifierExtension`.
        assert_eq!(
            order(&format!(
                "{P}<meta><versionId value=\"1\"/></meta><id value=\"p\"/></Patient>"
            )),
            [issue("Patient.id", "Patient", "id", "meta")]
        );
        assert_eq!(
            order(&format!(
                "{P}<contained><Practitioner/></contained><text><status value=\"generated\"/><div xmlns=\"http://www.w3.org/1999/xhtml\">x</div></text></Patient>"
            )),
            [issue("Patient.text", "Patient", "text", "contained")]
        );
        assert_eq!(
            order(&format!(
                "{P}<active value=\"true\"/><extension url=\"http://e\"><valueString value=\"v\"/></extension></Patient>"
            )),
            [issue(
                "Patient.extension.0",
                "Patient",
                "extension",
                "active"
            )]
        );
        assert_eq!(
            order(&format!(
                "{P}<modifierExtension url=\"http://m\"><valueString value=\"v\"/></modifierExtension><extension url=\"http://e\"><valueString value=\"v\"/></extension></Patient>"
            )),
            [issue(
                "Patient.extension.0",
                "Patient",
                "extension",
                "modifierExtension"
            )]
        );
        // An unknown element neither breaks nor resets the order.
        assert_eq!(
            order(&format!(
                "{P}<gender value=\"male\"/><foo value=\"x\"/><name><family value=\"D\"/></name></Patient>"
            )),
            [issue("Patient.name.0", "Patient", "name", "gender")]
        );
        assert!(
            order(&format!(
                "{P}<name><family value=\"A\"/></name><foo value=\"x\"/><name><family value=\"B\"/></name></Patient>"
            ))
            .is_empty()
        );
        // A single element given twice, around another one.
        assert_eq!(
            order(&format!(
                "{P}<gender value=\"male\"/><birthDate value=\"2000-01-01\"/><gender value=\"female\"/></Patient>"
            )),
            [issue("Patient.gender", "Patient", "gender", "birthDate")]
        );
    }

    #[test]
    fn nested_order_names_the_definition_owning_the_children() {
        // A datatype's children: its own definition, inherited `extension`
        // included.
        assert_eq!(
            order(&format!(
                "{P}<name><given value=\"J\"/><family value=\"D\"/></name></Patient>"
            )),
            [issue(
                "Patient.name.0.family",
                "HumanName",
                "family",
                "given"
            )]
        );
        assert_eq!(
            order(&format!(
                "{P}<name><family value=\"D\"/><extension url=\"http://e\"><valueString value=\"v\"/></extension></name></Patient>"
            )),
            [issue(
                "Patient.name.0.extension.0",
                "HumanName",
                "extension",
                "family"
            )]
        );
        // A backbone element's children: the resource's definition.
        assert_eq!(
            order(&format!(
                "{P}<contact><name><family value=\"X\"/></name><relationship><text value=\"r\"/></relationship></contact></Patient>"
            )),
            [issue(
                "Patient.contact.0.relationship.0",
                "Patient",
                "relationship",
                "name"
            )]
        );
        // An extension's children (`url` is an attribute, not an element).
        assert_eq!(
            order(&format!(
                "{P}<extension url=\"http://e\"><valueString value=\"a\"/><extension url=\"y\"><valueString value=\"b\"/></extension></extension></Patient>"
            )),
            [issue(
                "Patient.extension.0.extension.0",
                "Extension",
                "extension",
                "valueString"
            )]
        );
        // A primitive's extension is fine where it is.
        assert!(
            order(&format!(
                "{P}<birthDate value=\"2000-01-01\"><extension url=\"http://e\"><valueString value=\"a\"/></extension></birthDate></Patient>"
            ))
            .is_empty()
        );
        // Choice branches sit at their choice group; a choice-typed
        // datatype's children are its type's.
        assert_eq!(
            order(
                r#"<Observation xmlns="http://hl7.org/fhir"><status value="final"/><code><text value="x"/></code>
                   <valueString value="v"/><effectiveDateTime value="2020-01-01"/></Observation>"#
            ),
            [issue(
                "Observation.effectiveDateTime",
                "Observation",
                "effectiveDateTime",
                "valueString"
            )]
        );
        assert_eq!(
            order(
                r#"<Observation xmlns="http://hl7.org/fhir"><status value="final"/><code><text value="x"/></code>
                   <valueQuantity><unit value="kg"/><value value="1"/></valueQuantity></Observation>"#
            ),
            [issue(
                "Observation.valueQuantity.value",
                "Quantity",
                "value",
                "unit"
            )]
        );
        // Recursive backbone elements (`contentReference`).
        assert_eq!(
            order(
                r#"<Questionnaire xmlns="http://hl7.org/fhir"><status value="active"/>
                   <item><linkId value="1"/><type value="group"/>
                     <item><type value="string"/><linkId value="1.1"/></item></item></Questionnaire>"#
            ),
            [issue(
                "Questionnaire.item.0.item.0.linkId",
                "Questionnaire",
                "linkId",
                "type"
            )]
        );
    }

    #[test]
    fn resources_inside_resources_are_checked_with_their_own_definitions() {
        assert_eq!(
            order(&format!(
                "{P}<contained><Practitioner><id value=\"pr\"/><gender value=\"male\"/><name><family value=\"D\"/></name></Practitioner></contained></Patient>"
            )),
            [issue(
                "Patient.contained.0.name.0",
                "Practitioner",
                "name",
                "gender"
            )]
        );
        assert_eq!(
            order(
                r#"<Bundle xmlns="http://hl7.org/fhir"><type value="collection"/>
                   <entry><fullUrl value="urn:uuid:1"/><resource><Patient><gender value="male"/><name><family value="D"/></name></Patient></resource></entry>
                   <entry><resource><Patient><active value="true"/></Patient></resource><fullUrl value="urn:uuid:2"/></entry></Bundle>"#
            ),
            [
                issue(
                    "Bundle.entry.0.resource.name.0",
                    "Patient",
                    "name",
                    "gender"
                ),
                issue("Bundle.entry.1.fullUrl", "Bundle", "fullUrl", "resource"),
            ]
        );
    }

    #[test]
    fn non_fhir_roots_are_rejected() {
        assert!(xml_to_json("<Patient/>", core_registry(FhirVersion::R4).as_ref()).is_err());
        assert!(xml_to_json("<Patient", core_registry(FhirVersion::R4).as_ref()).is_err());
    }
}

/// No false positives: the spec's own XML examples are written in the order
/// the definitions give, so reading them must report no order issue.
#[cfg(test)]
mod spec_examples_in_order {
    use super::*;
    use crate::packs::core_registry;
    use helios_fhir::FhirVersion;

    #[allow(dead_code)]
    fn sweep(version: FhirVersion, dir: &str) {
        let data = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../fhir/tests/data/xml")
            .join(dir);
        let Ok(entries) = std::fs::read_dir(&data) else {
            return; // corpus not checked out
        };
        let registry = core_registry(version);
        let (mut read, mut reported) = (0, Vec::new());
        for entry in entries.flatten() {
            let Ok(xml) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let Ok(result) = read_xml(&xml, registry.as_ref()) else {
                continue;
            };
            read += 1;
            for issue in result.issues {
                reported.push(format!(
                    "{}: {} {}",
                    entry.file_name().to_string_lossy(),
                    issue.path,
                    issue.message
                ));
            }
        }
        assert!(read > 1000, "only {read} {dir} examples read");
        assert!(
            reported.is_empty(),
            "{} order issues in {read} {dir} examples:\n{}",
            reported.len(),
            reported
                .iter()
                .take(40)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    #[cfg(feature = "R4")]
    #[test]
    fn r4() {
        sweep(FhirVersion::R4, "R4");
    }

    #[cfg(feature = "R4B")]
    #[test]
    fn r4b() {
        sweep(FhirVersion::R4B, "R4B");
    }

    #[cfg(feature = "R5")]
    #[test]
    fn r5() {
        sweep(FhirVersion::R5, "R5");
    }
}
