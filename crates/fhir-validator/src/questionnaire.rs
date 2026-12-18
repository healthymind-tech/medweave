//! A `QuestionnaireResponse` checked against its `Questionnaire`, following
//! the HL7 validator's `QuestionnaireValidator` (org.hl7.fhir.core 7.0.10):
//! unknown, misplaced and repeated items, required and disabled questions,
//! answer types, answer options and value sets, and the limits the standard
//! extensions put on an answer. Messages are the HL7 validator's.
//!
//! The Questionnaire is a contained resource, another entry of the same
//! Bundle, or what [`QuestionnaireSource`] finds. One that cannot be found is
//! a warning: nothing was checked.
//!
//! Rules that need the terminology service or FHIRPath are handed back to the
//! caller ([`Findings::membership`]) or asked of [`Expressions`].

use crate::effects::CodedValue;
use crate::engine::{ErrorKind, Severity, ValidationError};
use async_trait::async_trait;
use rust_decimal::Decimal;
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::str::FromStr;

/// Finds the Questionnaire a response names.
#[async_trait]
pub trait QuestionnaireSource: Send + Sync {
    /// The Questionnaire with this canonical (`url` or `url|version`).
    /// `Ok(None)` when there is none; `Err` when it could not be looked up.
    async fn questionnaire(&self, canonical: &str) -> Result<Option<Value>, String>;
}

/// Evaluates the FHIRPath expressions a Questionnaire puts on its responses.
pub trait Expressions {
    /// The boolean value of `expression` (empty is `false`) with the node at
    /// `focus` as context, `%questionnaire`, `%qitem` (the item at `item`)
    /// and the named expressions in `variables`. `Err` says why it could not
    /// be evaluated.
    fn evaluate(
        &self,
        focus: &str,
        item: Option<&str>,
        variables: &[(String, String)],
        expression: &str,
    ) -> Result<bool, String>;
}

/// An answer that has to be in a value set.
#[derive(Debug, Clone)]
pub struct Membership {
    pub path: String,
    pub value: CodedValue,
    /// Canonical URL, or `#id` of a value set the Questionnaire contains.
    pub value_set: String,
    /// The issue when it is not a member.
    pub message: String,
}

/// What one response was found to be.
#[derive(Debug, Default)]
pub struct Findings {
    pub issues: Vec<ValidationError>,
    pub membership: Vec<Membership>,
}

const CORE_EXT: &str = "http://hl7.org/fhir/StructureDefinition/";
const SDC_EXT: &str = "http://hl7.org/fhir/uv/sdc/StructureDefinition/";
const FINNISH_ENABLE_WHEN: &str =
    "http://phr.kanta.fi/StructureDefinition/fiphr-ext-questionnaire-enablewhen";
const UCUM: &str = "http://unitsofmeasure.org";

/// Every QuestionnaireResponse in `resource` with its path.
pub(crate) fn responses(resource: &Value) -> Vec<(String, &Value)> {
    fn walk<'a>(value: &'a Value, path: String, out: &mut Vec<(String, &'a Value)>) {
        match value {
            Value::Object(map) => {
                if text(value, "resourceType") == Some("QuestionnaireResponse") {
                    out.push((path.clone(), value));
                }
                for (key, child) in map {
                    if child.is_object() || child.is_array() {
                        walk(child, format!("{path}.{key}"), out);
                    }
                }
            }
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    walk(item, format!("{path}.{i}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    let root = text(resource, "resourceType").unwrap_or_default();
    // Only these types hold other resources often enough to look through.
    if root == "QuestionnaireResponse"
        || root == "Bundle"
        || root == "Parameters"
        || resource.get("contained").is_some()
    {
        walk(resource, root.to_string(), &mut out);
    }
    out
}

/// The Questionnaire `canonical` names among the resources sent along: the
/// response's contained ones, or the entries of the surrounding Bundle.
pub(crate) fn local_questionnaire<'a>(
    root: &'a Value,
    response: &'a Value,
    canonical: &str,
) -> Option<&'a Value> {
    let is_questionnaire = |r: &&Value| text(r, "resourceType") == Some("Questionnaire");
    if let Some(id) = canonical.strip_prefix('#') {
        return list(response, "contained")
            .iter()
            .filter(is_questionnaire)
            .find(|r| text(r, "id") == Some(id));
    }
    let (url, version) = match canonical.split_once('|') {
        Some((url, version)) => (url, Some(version)),
        None => (canonical, None),
    };
    list(root, "entry")
        .iter()
        .filter_map(|e| e.get("resource"))
        .filter(is_questionnaire)
        .find(|r| {
            text(r, "url") == Some(url) && version.is_none_or(|v| text(r, "version") == Some(v))
        })
}

/// The canonical a response names its Questionnaire by.
pub(crate) fn canonical_of(response: &Value) -> Option<&str> {
    text(response, "questionnaire").filter(|c| !c.trim().is_empty())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// The `value[x]` of `element`: its type (`Coding`, `dateTime`) and value.
fn value_x(element: &Value) -> Option<(String, &Value, &str)> {
    element.as_object()?.iter().find_map(|(key, value)| {
        let name = key.strip_prefix("value")?;
        let first = name.chars().next().filter(char::is_ascii_uppercase)?;
        // The HL7 validator names primitive types in lower case.
        let primitive = !value.is_object();
        let type_name = if primitive {
            format!("{}{}", first.to_ascii_lowercase(), &name[1..])
        } else {
            name.to_string()
        };
        Some((type_name, value, key.as_str()))
    })
}

fn extensions<'a>(element: &'a Value, url: &'a str) -> impl Iterator<Item = &'a Value> {
    list(element, "extension")
        .iter()
        .filter(move |e| text(e, "url") == Some(url))
}

/// The value of the extension `name` of the core specification on `element`.
fn core_extension<'a>(element: &'a Value, name: &str) -> Option<&'a Value> {
    let url = format!("{CORE_EXT}{name}");
    list(element, "extension")
        .iter()
        .find(|e| text(e, "url") == Some(url.as_str()))
        .and_then(value_x)
        .map(|(_, value, _)| value)
}

/// A primitive as it is written.
fn written(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn integer(value: &Value) -> Option<i64> {
    written(value).parse().ok()
}

fn decimal(value: &Value) -> Option<Decimal> {
    let s = written(value);
    Decimal::from_str(&s)
        .or_else(|_| Decimal::from_scientific(&s))
        .ok()
}

/// When a (partial) date or dateTime starts, for comparing two of them. One
/// without a time zone is read as UTC.
fn instant(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
    let day = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok();
    if let Some((_, _)) = s.split_once('T') {
        if let Ok(t) = DateTime::parse_from_rfc3339(s) {
            return Some(t.with_timezone(&Utc));
        }
        return NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
            .ok()
            .map(|t| Utc.from_utc_datetime(&t));
    }
    let date = match s.len() {
        4 => day(&format!("{s}-01-01")),
        7 => day(&format!("{s}-01")),
        _ => day(s),
    }?;
    Some(Utc.from_utc_datetime(&date.and_hms_opt(0, 0, 0)?))
}

/// Whether a choice question takes answers besides its options (R5's
/// `answerConstraint`: `optionsOnly`, `optionsOrType`, `optionsOrString`).
#[derive(Clone, Copy, PartialEq)]
enum Constraint {
    Only,
    OrType,
    OrString,
}

/// What kind of question an item is. R4's `choice` and `open-choice` are
/// R5's `coding` with an `answerConstraint`.
fn item_type(item: &Value) -> Option<&str> {
    Some(match text(item, "type")? {
        "choice" | "open-choice" => "coding",
        // Abstract in R4; it takes no answers, like a group.
        "question" => "group",
        other => other,
    })
}

fn constraint_of(item: &Value) -> Constraint {
    match (text(item, "type"), text(item, "answerConstraint")) {
        (Some("open-choice"), _) | (_, Some("optionsOrString")) => Constraint::OrString,
        (_, Some("optionsOrType")) => Constraint::OrType,
        _ => Constraint::Only,
    }
}

/// A question's items in a Questionnaire, depth first.
fn find_item<'q>(items: &'q [Value], link_id: &str) -> Option<&'q Value> {
    items.iter().find_map(|item| {
        if text(item, "linkId") == Some(link_id) {
            return Some(item);
        }
        find_item(list(item, "item"), link_id)
    })
}

/// The items from the root down to (not including) the one at `target`.
fn ancestors<'q>(items: &'q [Value], target: &Value) -> Option<Vec<&'q Value>> {
    for item in items {
        if std::ptr::eq(item, target) {
            return Some(Vec::new());
        }
        if let Some(mut below) = ancestors(list(item, "item"), target) {
            below.insert(0, item);
            return Some(below);
        }
    }
    None
}

/// The items being answered, outermost first: the Questionnaire's and the
/// response's.
type Stack<'a> = Vec<(&'a Value, &'a Value)>;

/// The answers to `link_id` anywhere at or below `focus`.
fn answers_below<'a>(focus: &'a Value, link_id: &str, out: &mut Vec<&'a Value>) {
    if text(focus, "linkId") == Some(link_id) {
        out.extend(list(focus, "answer"));
    }
    for item in list(focus, "item") {
        answers_below(item, link_id, out);
    }
    for answer in list(focus, "answer") {
        answers_below(answer, link_id, out);
    }
}

/// Checks `response` against `questionnaire`. Paths start at `root`.
pub fn check(
    response: &Value,
    questionnaire: &Value,
    root: &str,
    version: helios_fhir::FhirVersion,
    expressions: Option<&dyn Expressions>,
) -> Findings {
    // R5 renamed what an item without answers is called in the message.
    let group_word = match version.as_mime_param() {
        "4.0" | "4.3" => "question",
        _ => "group",
    };
    let completed = matches!(
        text(response, "status"),
        Some("completed") | Some("amended")
    );
    let mut checker = Checker {
        response,
        questionnaire,
        completed,
        group_word,
        version,
        expressions,
        out: Findings::default(),
    };
    checker.authored();
    let stack = Vec::new();
    checker.items(
        list(questionnaire, "item"),
        response,
        "QuestionnaireResponse",
        &stack,
    );
    checker.target_constraints(questionnaire, None, "QuestionnaireResponse", &stack);
    let mut out = checker.out;
    let place = |path: &mut String| {
        *path = format!("{root}{}", &path["QuestionnaireResponse".len()..]);
    };
    out.issues.iter_mut().for_each(|i| place(&mut i.path));
    out.membership.iter_mut().for_each(|m| place(&mut m.path));
    out
}

struct Checker<'a> {
    response: &'a Value,
    questionnaire: &'a Value,
    completed: bool,
    /// What the message calls an item that takes no answers.
    group_word: &'static str,
    version: helios_fhir::FhirVersion,
    expressions: Option<&'a dyn Expressions>,
    out: Findings,
}

impl<'a> Checker<'a> {
    fn error(&mut self, path: &str, message: String) {
        self.out.issues.push(ValidationError::new(
            ErrorKind::ResourceRule,
            path.to_string(),
            message,
        ));
    }

    fn warning(&mut self, path: &str, message: String) {
        self.out.issues.push(
            ValidationError::new(ErrorKind::ResourceRule, path.to_string(), message)
                .with_severity(Severity::Warning),
        );
    }

    /// An error in a finished response, a warning in one still being filled.
    fn incomplete(&mut self, path: &str, message: String) {
        if self.completed {
            self.error(path, message);
        } else {
            self.warning(path, message);
        }
    }

    fn authored(&mut self) {
        let Some(authored) = text(self.response, "authored") else {
            return;
        };
        let Some(period) = self.questionnaire.get("effectivePeriod") else {
            return;
        };
        let Some(at) = instant(authored) else { return };
        let path = "QuestionnaireResponse.authored";
        if let Some(end) = text(period, "end").filter(|e| instant(e).is_some_and(|e| at > e)) {
            self.warning(
                path,
                format!(
                    "The authored date '{authored}' is after the end of the permitted period defined in the Questionnaire ('{end}')"
                ),
            );
        }
        if let Some(start) = text(period, "start").filter(|s| instant(s).is_some_and(|s| at < s)) {
            self.warning(
                path,
                format!(
                    "The authored date '{authored}' is before the start of the permitted period defined in the Questionnaire ('{start}')"
                ),
            );
        }
    }

    /// The items below `parent` (a response, item or answer at `path`)
    /// against `definitions`.
    fn items(
        &mut self,
        definitions: &'a [Value],
        parent: &'a Value,
        path: &str,
        stack: &Stack<'a>,
    ) {
        let mut found: HashMap<&str, Vec<(usize, &'a Value)>> = HashMap::new();
        let mut last = 0;
        for (n, item) in list(parent, "item").iter().enumerate() {
            let Some(link_id) = text(item, "linkId").filter(|l| !l.trim().is_empty()) else {
                self.error(path, "No LinkId, so can't be validated".into());
                continue;
            };
            let position = definitions
                .iter()
                .position(|d| text(d, "linkId") == Some(link_id));
            match position {
                Some(position) => {
                    if position < last {
                        self.error(path, "Structural Error: items are out of order".into());
                    }
                    last = position;
                    found.entry(link_id).or_default().push((n, item));
                }
                None => match find_item(list(self.questionnaire, "item"), link_id) {
                    Some(definition) => {
                        self.error(
                            path,
                            format!(
                                "Structural Error: item with linkid {link_id} is in the wrong place"
                            ),
                        );
                        let mut stack = stack.clone();
                        stack.push((definition, item));
                        self.item(definition, item, &format!("{path}.item.{n}"), &stack);
                    }
                    None => self.error(
                        path,
                        format!("LinkId '{link_id}' not found in questionnaire"),
                    ),
                },
            }
        }
        for definition in definitions {
            let link_id = text(definition, "linkId").unwrap_or_default();
            let items = found.remove(link_id).unwrap_or_default();
            self.occurrences(definition, &items, path, stack);
        }
    }

    /// Every occurrence of one question below one parent.
    fn occurrences(
        &mut self,
        definition: &'a Value,
        items: &[(usize, &'a Value)],
        path: &str,
        stack: &Stack<'a>,
    ) {
        let link_id = text(definition, "linkId").unwrap_or_default();
        let enabled = match self.enabled(definition, path, stack) {
            Ok(enabled) => enabled,
            Err(why) => {
                let at = match items.first() {
                    Some((n, _)) => format!("{path}.item.{n}"),
                    None => path.to_string(),
                };
                self.warning(
                    &at,
                    format!(
                        "The enableWhen expression for the item {link_id} could not be evaluated ({why}), so the item is treated as enabled, and its answers have not been checked against it"
                    ),
                );
                true
            }
        };
        if items.is_empty() {
            if enabled && flag(definition, "required") {
                self.incomplete(
                    path,
                    format!("No response answer found for required item '{link_id}'"),
                );
            }
            return;
        }
        if !enabled {
            for (n, item) in items {
                if item.get("answer").is_some() || item.get("item").is_some() {
                    self.error(
                        &format!("{path}.item.{n}"),
                        format!(
                            "Item has answer, even though it is not enabled (item id = '{link_id}')"
                        ),
                    );
                }
            }
        }
        if items.len() > 1 && !flag(definition, "repeats") {
            self.error(
                path,
                format!(
                    "Only one response item with the linkId {link_id} allowed - found {} items",
                    items.len()
                ),
            );
        }
        for (n, item) in items {
            let mut stack = stack.clone();
            stack.push((definition, *item));
            self.item(definition, item, &format!("{path}.item.{n}"), &stack);
        }
    }

    /// One response item against its question.
    fn item(&mut self, definition: &'a Value, item: &'a Value, path: &str, stack: &Stack<'a>) {
        let link_id = text(definition, "linkId").unwrap_or_default();
        if let Some(given) = text(item, "text").filter(|t| !t.is_empty())
            && text(definition, "text") != Some(given)
            && !translations(definition).any(|t| t == given)
        {
            self.error(
                path,
                format!(
                    "If text exists, it must match the questionnaire definition for linkId {link_id}"
                ),
            );
        }

        let kind = item_type(definition);
        let answers = list(item, "answer");
        if answers.is_empty() && flag(definition, "required") && kind != Some("group") {
            let parents = &stack[..stack.len() - 1].to_vec();
            if !self.completed || self.enabled(definition, path, parents).unwrap_or(true) {
                self.incomplete(
                    path,
                    format!("No response answer found for required item '{link_id}'"),
                );
            }
        }
        if answers.len() > 1 && !flag(definition, "repeats") {
            self.error(
                path,
                "Only one response answer item with this linkId allowed".into(),
            );
        }
        if let Some(max) = core_extension(definition, "questionnaire-maxOccurs").and_then(integer)
            && max >= 0
            && answers.len() as i64 > max
        {
            self.error(
                path,
                format!(
                    "The maximum number of answers is {max} but this has {} answers",
                    answers.len()
                ),
            );
        }
        if let Some(min) = core_extension(definition, "questionnaire-minOccurs").and_then(integer)
            && min >= 0
            && (answers.len() as i64) < min
        {
            self.incomplete(
                path,
                format!(
                    "The minimum number of answers is {min} but this has {} answers",
                    answers.len()
                ),
            );
        }

        for (n, answer) in answers.iter().enumerate() {
            let at = format!("{path}.answer.{n}");
            match kind {
                Some("group") => self.error(
                    path,
                    format!("Items of type {} should not have answers", self.group_word),
                ),
                Some("display") => {
                    self.error(path, "Items of type 'display' cannot have answers".into())
                }
                Some(kind) => self.answer(definition, kind, answer, answers.len(), &at),
                None => {}
            }
            if kind != Some("group") {
                self.items(list(definition, "item"), answer, &at, stack);
            }
        }

        let children = list(item, "item");
        match kind {
            None => self.error(
                path,
                format!("Definition for item {link_id} does not contain a type"),
            ),
            Some("display") if !children.is_empty() => self.error(
                path,
                format!("Items not of type DISPLAY should not have items - linkId {link_id}"),
            ),
            Some("group") => {
                if flag(definition, "required") && children.is_empty() {
                    self.incomplete(path, "No sub-items found for required group".into());
                }
                self.items(list(definition, "item"), item, path, stack);
            }
            Some(_) if !children.is_empty() => self.error(
                path,
                "Items not of type group should not have items outside answers (use answer.item not .item)"
                    .into(),
            ),
            Some(_) => {}
        }
        self.target_constraints(definition, Some(definition), path, stack);
    }

    /// One answer to a question of type `kind`.
    fn answer(
        &mut self,
        definition: &'a Value,
        kind: &str,
        answer: &'a Value,
        count: usize,
        path: &str,
    ) {
        let Some((found, value, key)) = value_x(answer) else {
            return;
        };
        let at = format!("{path}.{key}");
        let options = list(definition, "answerOption");
        let allowed: &[&str] = match kind {
            "boolean" => &["boolean"],
            "decimal" => &["decimal"],
            "integer" => &["integer"],
            "date" => &["date"],
            "dateTime" => &["dateTime"],
            "time" => &["time"],
            "string" | "text" => &["string"],
            "url" => &["uri"],
            "attachment" => &["Attachment"],
            "reference" => &["Reference"],
            "quantity" => &["Quantity"],
            "coding" => &["Coding", "date", "time", "integer", "string"],
            _ => return,
        };
        // R4 lets a choice offer references as its options.
        let option_reference = kind == "coding"
            && found == "Reference"
            && options.iter().any(|o| o.get("valueReference").is_some());
        if !allowed.contains(&found.as_str()) && !option_reference {
            self.error(
                &at,
                match allowed {
                    [one] => format!("Answer value must be of the type {one} not {found}"),
                    many => format!(
                        "Answer value must be one of the {} types {} not {found}",
                        many.len(),
                        many.join(", ")
                    ),
                },
            );
            return;
        }
        match kind {
            "decimal" | "integer" => {
                self.range(definition, value, &at, decimal, |a, b| a.cmp(b));
                self.decimal_places(definition, value, &at);
                let number = |v: &Value| decimal(v);
                self.option(
                    definition,
                    &at,
                    kind,
                    &format!(
                        "The {} {}",
                        if kind == "integer" {
                            "integer"
                        } else {
                            "value"
                        },
                        written(value)
                    ),
                    |o| number(o).is_some() && number(o) == number(value),
                );
            }
            "date" | "dateTime" => {
                self.range(
                    definition,
                    value,
                    &at,
                    |v| instant(v.as_str()?),
                    |a, b| a.cmp(b),
                );
                self.option(
                    definition,
                    &at,
                    "date",
                    &format!("The date {}", written(value)),
                    |o| o == value,
                );
            }
            "time" => {
                self.range(
                    definition,
                    value,
                    &at,
                    |v| v.as_str().map(str::to_owned),
                    |a, b| a.cmp(b),
                );
                self.option(
                    definition,
                    &at,
                    "time",
                    &format!("The time {}", written(value)),
                    |o| o == value,
                );
            }
            "string" => self.string(definition, value, &at),
            "attachment" => self.attachment(definition, value, path),
            "reference" => self.reference(definition, value, &at),
            "quantity" => self.quantity(definition, value, &at),
            "coding" => self.choice(definition, &found, value, count, path),
            _ => {}
        }
    }

    /// `minValue` / `maxValue`.
    fn range<T>(
        &mut self,
        definition: &Value,
        value: &Value,
        path: &str,
        read: impl Fn(&Value) -> Option<T>,
        compare: impl Fn(&T, &T) -> Ordering,
    ) {
        let Some(given) = read(value) else { return };
        for (name, wrong, words) in [
            ("minValue", Ordering::Less, "less than the allowed minimum"),
            (
                "maxValue",
                Ordering::Greater,
                "greater than the allowed maximum",
            ),
        ] {
            if let Some(limit) = core_extension(definition, name)
                && let Some(bound) = read(limit)
                && compare(&given, &bound) == wrong
            {
                self.error(
                    path,
                    format!(
                        "The value {} is {words} of {}",
                        written(value),
                        written(limit)
                    ),
                );
            }
        }
    }

    fn decimal_places(&mut self, definition: &Value, value: &Value, path: &str) {
        let Some(limit) = core_extension(definition, "maxDecimalPlaces").and_then(integer) else {
            return;
        };
        let written = written(value);
        let places = written.split_once('.').map_or(0, |(_, f)| f.len());
        if places as i64 > limit {
            self.error(
                path,
                format!("The value {written} has too many decimal places (limit = {limit})"),
            );
        }
    }

    /// An answer has to be one of the `answerOption`s, when there are any.
    fn option(
        &mut self,
        definition: &Value,
        path: &str,
        kind: &str,
        what: &str,
        is: impl Fn(&Value) -> bool,
    ) {
        let options = list(definition, "answerOption");
        if options.is_empty() {
            return;
        }
        let key = match kind {
            // The HL7 validator reads an integer option for a decimal too.
            "decimal" | "integer" => ["valueInteger", "valueDecimal"],
            "date" => ["valueDate", "valueDateTime"],
            "time" => ["valueTime", "valueTime"],
            _ => ["valueString", "valueString"],
        };
        let values: Vec<&Value> = options
            .iter()
            .filter_map(|o| key.iter().find_map(|k| o.get(*k)))
            .collect();
        if values.is_empty() {
            self.error(
                path,
                format!("Option list has no option values of type {kind}"),
            );
        } else if !values.into_iter().any(is) {
            self.error(
                path,
                format!("{what} is not in the set of permitted values"),
            );
        }
    }

    fn string(&mut self, definition: &'a Value, value: &'a Value, path: &str) {
        let Some(given) = value.as_str() else { return };
        // Java counts UTF-16 units; a limit in a Questionnaire means
        // characters.
        let length = given.chars().count() as i64;
        if let Some(min) = core_extension(definition, "minLength").and_then(integer)
            && length < min
        {
            self.error(
                path,
                format!(
                    "The answer '{given}' is shorter then the required minimum length of {min}"
                ),
            );
        }
        if let Some(max) = definition.get("maxLength").and_then(Value::as_i64)
            && length > max
        {
            self.error(
                path,
                format!("The answer '{given}' is longer then the allowed maximum length of {max}"),
            );
        }
        if let Some(pattern) = core_extension(definition, "regex").and_then(Value::as_str) {
            // The whole answer has to match.
            match regex::Regex::new(&format!("^(?:{pattern})$")) {
                Ok(regex) if regex.is_match(given) => {}
                Ok(_) => {
                    let message = match core_extension(definition, "entryFormat")
                        .and_then(Value::as_str)
                    {
                        Some(format) => format!(
                            "The answer '{given}' does not conform to the expected format '{format}' (regex '{pattern}')"
                        ),
                        None => format!(
                            "The answer '{given}' does not conform to the required regex '{pattern}'"
                        ),
                    };
                    self.error(path, message);
                }
                Err(_) => self.warning(
                    path,
                    format!(
                        "The questionnaire's regex '{pattern}' is not supported, so the answer has not been checked against it"
                    ),
                ),
            }
        }
        if given.contains(['\r', '\n']) {
            self.warning(
                path,
                "The answer should not contain new line characters".into(),
            );
        }
        if let Some(value_set) = text(definition, "answerValueSet") {
            self.out.membership.push(Membership {
                path: path.to_string(),
                value: CodedValue::Code(given.to_string()),
                value_set: value_set.to_string(),
                message: format!(
                    "The value '{given}' is not in the list of allowed values (value set '{value_set}')"
                ),
            });
        }
        self.option(
            definition,
            path,
            "string",
            &format!("The string {given}"),
            |o| o == value,
        );
    }

    fn attachment(&mut self, definition: &Value, value: &Value, path: &str) {
        let url = format!("{CORE_EXT}mimeType");
        let allowed: Vec<String> = extensions(definition, &url)
            .filter_map(value_x)
            .map(|(_, v, _)| written(v))
            .collect();
        if !allowed.is_empty() {
            match text(value, "contentType") {
                None => self.error(path, "A mime type is required for this answer".into()),
                Some(given) if allowed.iter().any(|a| given.starts_with(a)) => {}
                Some(given) => self.error(
                    path,
                    format!(
                        "The mime type {given} is not valid for this answer (allowed = {})",
                        allowed.join(", ")
                    ),
                ),
            }
        }
        if let Some(max) = core_extension(definition, "maxSize")
            .and_then(decimal)
            .and_then(|d| i64::try_from(d).ok())
            .filter(|m| *m > 0)
            && let Some(data) = text(value, "data")
        {
            use base64::Engine;
            let packed: String = data.split_whitespace().collect();
            // Unreadable base64 is reported where the datatype is checked.
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(packed)
                && bytes.len() as i64 > max
            {
                self.error(
                    path,
                    format!(
                        "The attachment is too large (allowed = {max}, found = {})",
                        bytes.len()
                    ),
                );
            }
        }
    }

    fn reference(&mut self, definition: &Value, value: &Value, path: &str) {
        let url = format!("{CORE_EXT}questionnaire-referenceResource");
        let allowed: Vec<String> = extensions(definition, &url)
            .filter_map(value_x)
            .map(|(_, v, _)| written(v))
            .collect();
        let Some(reference) = text(value, "reference") else {
            return;
        };
        // `Type/id`, relative or after a server's base; nothing else says
        // what the target is.
        let found = text(value, "type").or_else(|| {
            let path = reference.split("/_history/").next().unwrap_or(reference);
            let (before, _) = path.rsplit_once('/')?;
            let name = before.rsplit('/').next()?;
            name.starts_with(|c: char| c.is_ascii_uppercase())
                .then_some(name)
        });
        if let Some(found) = found
            && allowed.is_empty()
            && !is_resource_type(found, self.version)
        {
            self.error(
                path,
                format!("The resource type {found} in the reference {reference} is not valid"),
            );
        } else if let Some(found) = found
            && !allowed.is_empty()
            && !allowed.iter().any(|a| a == found)
        {
            self.error(
                path,
                format!(
                    "The resource type '{found}' in the reference {reference} is not allowed (allowed = {})",
                    allowed.join(",")
                ),
            );
        }
    }

    fn quantity(&mut self, definition: &Value, value: &Value, path: &str) {
        for (name, wrong, words, limit_word) in [
            (
                "sdc-questionnaire-minQuantity",
                Ordering::Less,
                "less than the allowed minimum",
                "minimum",
            ),
            (
                "sdc-questionnaire-maxQuantity",
                Ordering::Greater,
                "greater than the allowed maximum",
                "maximum",
            ),
        ] {
            let url = format!("{SDC_EXT}{name}");
            let Some(limit) = extensions(definition, &url)
                .next()
                .and_then(|e| e.get("valueQuantity"))
            else {
                continue;
            };
            let cannot = |why: &str| {
                format!(
                    "The quantity {} cannot be compared to the allowed {limit_word} of {}{why}",
                    display(value),
                    display(limit)
                )
            };
            let coded = |q: &Value| text(q, "system").is_some() && text(q, "code").is_some();
            if !coded(value) || !coded(limit) {
                self.error(path, cannot(" because no formal units are specified"));
                continue;
            }
            let (Some(given), Some(bound)) = (
                value.get("value").and_then(decimal),
                limit.get("value").and_then(decimal),
            ) else {
                continue;
            };
            let order = if text(value, "system") != text(limit, "system") {
                None
            } else if text(value, "code") == text(limit, "code") {
                Some(given.cmp(&bound))
            } else if text(value, "system") == Some(UCUM) {
                compare_ucum(
                    given,
                    text(value, "code").unwrap_or_default(),
                    bound,
                    text(limit, "code").unwrap_or_default(),
                )
            } else {
                None
            };
            match order {
                None => self.error(path, cannot("")),
                Some(order) if order == wrong => self.error(
                    path,
                    format!(
                        "The quantity {} is {words} of {}",
                        display(value),
                        display(limit)
                    ),
                ),
                Some(_) => {}
            }
        }
        if let Some(number) = value.get("value") {
            self.decimal_places(definition, number, path);
        }
        let url = format!("{CORE_EXT}questionnaire-unitOption");
        let units: Vec<&Value> = extensions(definition, &url)
            .filter_map(|e| e.get("valueCoding"))
            .collect();
        let same = |unit: &Value, theirs: &str, ours: &str| {
            text(unit, theirs).is_none_or(|t| text(value, ours) == Some(t))
        };
        if !units.is_empty()
            && !units.iter().any(|u| {
                same(u, "system", "system")
                    && same(u, "code", "code")
                    // The coded unit says which it is; its wording may vary.
                    && (text(u, "code").is_some() || same(u, "display", "unit"))
            })
        {
            let allowed: Vec<String> = units.iter().map(|u| display(u)).collect();
            self.error(
                path,
                format!(
                    "The value {} has a unit that is not valid (allowed = {})",
                    display(value),
                    allowed.join(",")
                ),
            );
        }
        if let Some(value_set) =
            core_extension(definition, "questionnaire-unitValueSet").and_then(Value::as_str)
        {
            let mut coding = serde_json::Map::new();
            for key in ["system", "code"] {
                if let Some(v) = value.get(key) {
                    coding.insert(key.to_string(), v.clone());
                }
            }
            self.out.membership.push(Membership {
                path: path.to_string(),
                value: CodedValue::Coding(Value::Object(coding)),
                value_set: value_set.to_string(),
                message: format!(
                    "The value {} has a unit that is not in the unit value set '{value_set}'",
                    display(value)
                ),
            });
        }
    }

    /// An answer to a choice question.
    fn choice(
        &mut self,
        definition: &'a Value,
        found: &str,
        value: &'a Value,
        count: usize,
        path: &str,
    ) {
        let constraint = constraint_of(definition);
        let open = constraint == Constraint::OrString;
        let options = list(definition, "answerOption");
        let value_set = text(definition, "answerValueSet");
        match found {
            "Coding" if !options.is_empty() => {
                let is = |o: &Value| {
                    text(o, "system") == text(value, "system")
                        && text(o, "code") == text(value, "code")
                };
                let codings: Vec<(&Value, &Value)> = options
                    .iter()
                    .filter_map(|o| Some((o, o.get("valueCoding")?)))
                    .collect();
                if codings.is_empty() && !open {
                    self.error(
                        path,
                        "Option list has no option values of type coding".into(),
                    );
                    return;
                }
                let shown = |v: &Value| {
                    format!(
                        "{}::{}",
                        text(v, "system").unwrap_or("null"),
                        text(v, "code").unwrap_or("null")
                    )
                };
                match codings.iter().find(|(_, c)| is(c)) {
                    Some((option, coding)) => {
                        let exclusive = core_extension(option, "questionnaire-optionExclusive")
                            == Some(&Value::Bool(true));
                        if exclusive && count > 1 {
                            self.error(
                                path,
                                format!(
                                    "Selected answer {} is an exclusive option - can't select anything else at the same time",
                                    shown(coding).replacen("::", "#", 1)
                                ),
                            );
                        }
                    }
                    // A coding without a code is the text of an open answer.
                    None if open && text(value, "code").is_none() => {}
                    None if constraint == Constraint::OrType => {}
                    None => self.error(
                        path,
                        format!(
                            "The code {} is not in the set of permitted values",
                            shown(value)
                        ),
                    ),
                }
            }
            "Coding" => {
                let Some(value_set) = value_set else { return };
                let free = text(value, "code").is_none()
                    && text(value, "system").is_none()
                    && text(value, "display").is_some();
                if (open && free) || constraint == Constraint::OrType {
                    return;
                }
                self.out.membership.push(Membership {
                    path: path.to_string(),
                    value: CodedValue::Coding(value.clone()),
                    value_set: value_set.to_string(),
                    message: format!(
                        "The code '{}' in the system '{}' is not in the options value set ({value_set}) specified by the questionnaire",
                        text(value, "code").unwrap_or("null"),
                        text(value, "system").unwrap_or("null"),
                    ),
                });
            }
            "string" if !options.is_empty() => {
                if !open {
                    self.option(
                        definition,
                        path,
                        "string",
                        &format!("The string {}", written(value)),
                        |o| o == value,
                    );
                } else if options
                    .iter()
                    .filter_map(|o| o.get("valueCoding"))
                    .any(|c| {
                        let given = written(value);
                        ["display", "code"]
                            .iter()
                            .filter_map(|k| text(c, k))
                            .any(|t| t.eq_ignore_ascii_case(&given))
                    })
                {
                    self.warning(
                        path,
                        format!(
                            "The string value '{}' matches an entry in the list of valid Codings, so this is probably an error",
                            written(value)
                        ),
                    );
                }
            }
            "string" => {
                if value_set.is_some() && !open {
                    self.error(
                        path,
                        format!(
                            "The answer to the item {} is a string, but answerConstraint is '{}', so the answer has to be one of the options the questionnaire specifies",
                            text(definition, "linkId").unwrap_or_default(),
                            if constraint == Constraint::OrType {
                                "optionsOrType"
                            } else {
                                "optionsOnly"
                            }
                        ),
                    );
                }
            }
            "integer" | "date" | "time" => self.option(
                definition,
                path,
                found,
                &format!("The {found} {}", written(value)),
                |o| o == value,
            ),
            _ => {}
        }
    }

    /// Whether the question at `definition` is to be asked, given the answers
    /// so far. `Err` says why that could not be found out.
    fn enabled(
        &self,
        definition: &'a Value,
        path: &str,
        stack: &Stack<'a>,
    ) -> Result<bool, String> {
        let sdc = format!("{SDC_EXT}sdc-questionnaire-enableWhenExpression");
        let expression = extensions(definition, FINNISH_ENABLE_WHEN)
            .next()
            .map(|e| value_x(e).map(|(_, v, _)| (None, v.as_str())))
            .or_else(|| {
                extensions(definition, &sdc).next().map(|e| {
                    let e = e.get("valueExpression")?;
                    Some((text(e, "language"), text(e, "expression")))
                })
            });
        if let Some(expression) = expression {
            return match expression {
                Some((None | Some("text/fhirpath"), Some(expression))) => {
                    // The whole response is the expression's context.
                    let _ = path;
                    self.evaluate("QuestionnaireResponse", Some(definition), stack, expression)
                }
                Some((Some(language), _)) => Err(format!("Unsupported language '{language}'")),
                _ => Err("there is no expression".into()),
            };
        }

        let conditions = list(definition, "enableWhen");
        if conditions.is_empty() {
            return Ok(true);
        }
        let mut results = Vec::with_capacity(conditions.len());
        for condition in conditions {
            results.push(self.condition(definition, condition, stack)?);
        }
        Ok(match text(definition, "enableBehavior") {
            _ if results.len() == 1 => results[0],
            Some("any") => results.contains(&true),
            Some("all") => !results.contains(&false),
            // Not stated although it has to be (que-12).
            _ => true,
        })
    }

    fn condition(
        &self,
        definition: &'a Value,
        condition: &Value,
        stack: &Stack<'a>,
    ) -> Result<bool, String> {
        let all = list(self.questionnaire, "item");
        let question = text(condition, "question").unwrap_or_default();
        let mut answers = Vec::new();
        if let Some(target) = find_item(all, question) {
            let from = ancestors(all, definition).unwrap_or_default();
            let to = ancestors(all, target).unwrap_or_default();
            // The innermost item holding both: a repeating group's question
            // looks at the answers within the same repetition.
            let common = from
                .iter()
                .zip(&to)
                .take_while(|(a, b)| std::ptr::eq(**a, **b))
                .last()
                .map(|(a, _)| *a);
            match common {
                None => answers_below(self.response, question, &mut answers),
                Some(group) => {
                    if let Some((_, item)) =
                        stack.iter().rev().find(|(q, _)| std::ptr::eq(*q, group))
                    {
                        answers_below(item, question, &mut answers);
                    }
                }
            }
        }
        let operator = text(condition, "operator").unwrap_or_default();
        let expected = condition.as_object().and_then(|m| {
            m.iter()
                .find(|(k, _)| k.starts_with("answer") && k.len() > "answer".len())
        });
        let Some((expected_key, expected)) = expected else {
            return Err("an enableWhen has no answer to compare with".into());
        };
        if operator == "exists" {
            let wanted = expected
                .as_bool()
                .ok_or("the operator 'exists' needs an answerBoolean")?;
            return Ok(wanted != answers.is_empty());
        }
        let expected_type = &expected_key["answer".len()..];
        for (value, key) in answers.iter().filter_map(|a| {
            let (_, value, key) = value_x(a)?;
            Some((value, &key["value".len()..]))
        }) {
            if compare_answer(value, key, expected, expected_type, operator)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn evaluate(
        &self,
        focus: &str,
        definition: Option<&'a Value>,
        stack: &Stack<'a>,
        expression: &str,
    ) -> Result<bool, String> {
        let Some(expressions) = self.expressions else {
            return Err("expressions are not evaluated on this server".into());
        };
        let url = format!("{CORE_EXT}variable");
        let mut variables: Vec<(String, String)> = Vec::new();
        let holders = std::iter::once(self.questionnaire)
            .chain(stack.iter().map(|(q, _)| *q))
            .chain(definition);
        let mut seen: Vec<&Value> = Vec::new();
        for holder in holders {
            if seen.iter().any(|s| std::ptr::eq(*s, holder)) {
                continue;
            }
            seen.push(holder);
            for e in extensions(holder, &url).filter_map(|e| e.get("valueExpression")) {
                if text(e, "language") == Some("text/fhirpath")
                    && let (Some(name), Some(expression)) = (text(e, "name"), text(e, "expression"))
                {
                    variables.push((name.to_string(), expression.to_string()));
                }
            }
        }
        let item = definition.and_then(|d| item_path(list(self.questionnaire, "item"), d));
        expressions.evaluate(
            focus,
            item.map(|p| format!("Questionnaire{p}")).as_deref(),
            &variables,
            expression,
        )
    }

    /// SDC `targetConstraint`s of the Questionnaire or one of its items.
    fn target_constraints(
        &mut self,
        holder: &'a Value,
        definition: Option<&'a Value>,
        path: &str,
        stack: &Stack<'a>,
    ) {
        for url in [
            format!("{SDC_EXT}sdc-questionnaire-targetConstraint"),
            format!("{CORE_EXT}targetConstraint"),
        ] {
            for constraint in extensions(holder, &url) {
                let part = |name: &str| {
                    list(constraint, "extension")
                        .iter()
                        .find(|e| text(e, "url") == Some(name))
                        .and_then(value_x)
                        .map(|(_, v, _)| v)
                };
                let Some(expression) = part("expression") else {
                    continue;
                };
                let Some(code) = text(expression, "expression") else {
                    continue;
                };
                if text(expression, "language").is_some_and(|l| l != "text/fhirpath") {
                    continue;
                }
                let key = part("key").map_or_else(|| "?".into(), written);
                match self.evaluate(path, definition, stack, code) {
                    Ok(true) => {}
                    Ok(false) => {
                        let human = part("human").map_or_else(|| code.to_string(), written);
                        let message =
                            format!("The questionnaire's constraint {key} is not met: {human}");
                        if part("severity").and_then(Value::as_str) == Some("error") {
                            self.incomplete(path, message);
                        } else {
                            self.warning(path, message);
                        }
                    }
                    Err(why) => self.warning(
                        path,
                        format!(
                            "The questionnaire's constraint {key} could not be evaluated ({why}), so it has not been checked"
                        ),
                    ),
                }
            }
        }
    }
}

/// Other wordings of an item's text (`translation` extensions).
fn translations(definition: &Value) -> impl Iterator<Item = &str> {
    list(definition.get("_text").unwrap_or(&Value::Null), "extension")
        .iter()
        .filter(|e| text(e, "url") == Some("http://hl7.org/fhir/StructureDefinition/translation"))
        .flat_map(|e| list(e, "extension"))
        .filter(|e| text(e, "url") == Some("content"))
        .filter_map(|e| value_x(e)?.1.as_str())
}

/// `.item.0.item.2` of the item at `target`.
fn item_path(items: &[Value], target: &Value) -> Option<String> {
    items.iter().enumerate().find_map(|(n, item)| {
        if std::ptr::eq(item, target) {
            return Some(format!(".item.{n}"));
        }
        item_path(list(item, "item"), target).map(|below| format!(".item.{n}{below}"))
    })
}

fn compare_answer(
    given: &Value,
    given_type: &str,
    expected: &Value,
    expected_type: &str,
    operator: &str,
) -> Result<bool, String> {
    let family = |t: &str| match t {
        "Date" | "DateTime" => "date",
        "Decimal" | "Integer" => "number",
        "String" | "Uri" => "string",
        "Time" => "time",
        "Boolean" => "boolean",
        "Coding" => "Coding",
        "Reference" => "Reference",
        "Quantity" => "Quantity",
        _ => "other",
    };
    let kind = family(given_type);
    if kind != family(expected_type) || kind == "other" {
        return Err(format!(
            "an enableWhen compares a {given_type} with a {expected_type}"
        ));
    }
    let same = match kind {
        "Coding" => Some(
            text(expected, "code") == text(given, "code")
                && text(expected, "system").is_none_or(|s| text(given, "system") == Some(s)),
        ),
        "Reference" => Some(text(expected, "reference") == text(given, "reference")),
        _ => None,
    };
    if let Some(same) = same {
        return match operator {
            "=" => Ok(same),
            "!=" => Ok(!same),
            _ => Err(format!(
                "a {given_type} cannot be compared with '{operator}'"
            )),
        };
    }
    let order = match kind {
        "number" => decimal(given)
            .zip(decimal(expected))
            .map(|(a, b)| a.cmp(&b)),
        "Quantity" => {
            let number = |q: &Value| q.get("value").and_then(decimal);
            match (number(given), number(expected)) {
                (Some(a), Some(b)) => match (text(given, "code"), text(expected, "code")) {
                    (Some(x), Some(y)) if x != y && text(given, "system") == Some(UCUM) => {
                        compare_ucum(a, x, b, y)
                    }
                    _ => Some(a.cmp(&b)),
                },
                _ => None,
            }
        }
        "date" => given
            .as_str()
            .and_then(instant)
            .zip(expected.as_str().and_then(instant))
            .map(|(a, b)| a.cmp(&b)),
        _ => Some(written(given).cmp(&written(expected))),
    };
    let order = order.ok_or_else(|| format!("a {given_type} could not be compared"))?;
    Ok(match operator {
        "=" => order.is_eq(),
        "!=" => order.is_ne(),
        ">" => order.is_gt(),
        "<" => order.is_lt(),
        ">=" => order.is_ge(),
        "<=" => order.is_le(),
        other => return Err(format!("the operator '{other}' is not known")),
    })
}

/// Whether `name` is a resource type of `version`.
fn is_resource_type(name: &str, version: helios_fhir::FhirVersion) -> bool {
    #[allow(unused_imports)]
    use helios_fhir::{FhirResourceTypeProvider, FhirVersion};
    match version {
        #[cfg(feature = "R4")]
        FhirVersion::R4 => helios_fhir::r4::Resource::is_resource_type(name),
        #[cfg(feature = "R4B")]
        FhirVersion::R4B => helios_fhir::r4b::Resource::is_resource_type(name),
        #[cfg(feature = "R5")]
        FhirVersion::R5 => helios_fhir::r5::Resource::is_resource_type(name),
        #[cfg(feature = "R6")]
        FhirVersion::R6 => helios_fhir::r6::Resource::is_resource_type(name),
        #[allow(unreachable_patterns)]
        _ => true,
    }
}

#[cfg(feature = "fhirpath")]
fn compare_ucum(a: Decimal, unit_a: &str, b: Decimal, unit_b: &str) -> Option<Ordering> {
    if !helios_fhirpath::ucum::units_are_comparable(unit_a, unit_b) {
        return None;
    }
    let converted = helios_fhirpath::ucum::convert_units(a, unit_a, unit_b).ok()?;
    Some(converted.cmp(&b))
}

#[cfg(not(feature = "fhirpath"))]
fn compare_ucum(_: Decimal, _: &str, _: Decimal, _: &str) -> Option<Ordering> {
    None
}

/// A Quantity or Coding as the HL7 validator words it: `10 Kg (UCUM#kg)`.
fn display(value: &Value) -> String {
    let mut out = String::new();
    out.push_str(text(value, "comparator").unwrap_or_default());
    if let Some(number) = value.get("value") {
        out.push_str(&written(number));
    }
    if let Some(name) = text(value, "unit").or_else(|| text(value, "display")) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(name);
    }
    if text(value, "system").is_some() || text(value, "code").is_some() {
        let system = match text(value, "system").unwrap_or_default() {
            UCUM => "UCUM",
            "http://snomed.info/sct" => "SNOMED CT",
            other => other,
        };
        out.push_str(&format!(
            " ({system}#{})",
            text(value, "code").unwrap_or("null")
        ));
    }
    out
}

/// Every QuestionnaireResponse in `resource` against its Questionnaire.
pub(crate) async fn issues(
    resource: &Value,
    version: helios_fhir::FhirVersion,
    handlers: &crate::effects::EffectHandlers<'_>,
    errors: &mut Vec<ValidationError>,
) {
    let Some(source) = handlers.questionnaires else {
        return;
    };
    let mut fetched: HashMap<&str, Result<Option<Value>, String>> = HashMap::new();
    for (path, response) in responses(resource) {
        let at = format!("{path}.questionnaire");
        let mut note = |severity, message: String| {
            errors.push(
                ValidationError::new(ErrorKind::UrlUnresolved, at.clone(), message)
                    .with_severity(severity),
            );
        };
        let Some(canonical) = canonical_of(response) else {
            note(
                Severity::Information,
                "No questionnaire is identified, so no validation can be performed against the base questionnaire".into(),
            );
            continue;
        };
        let local = local_questionnaire(resource, response, canonical);
        let questionnaire = match local {
            Some(questionnaire) => questionnaire,
            None => {
                if !canonical.starts_with('#') && !fetched.contains_key(canonical) {
                    fetched.insert(canonical, source.questionnaire(canonical).await);
                }
                let unresolved = format!(
                    "The questionnaire '{canonical}' could not be resolved, so no validation can be performed against the base questionnaire"
                );
                match fetched.get(canonical) {
                    Some(Ok(Some(questionnaire))) => questionnaire,
                    Some(Err(why)) => {
                        note(Severity::Warning, format!("{unresolved} ({why})"));
                        continue;
                    }
                    _ => {
                        note(Severity::Warning, unresolved);
                        continue;
                    }
                }
            }
        };
        let findings = {
            let expressions = handlers
                .constraints
                .and_then(|c| c.expressions(response, questionnaire, version));
            check(
                response,
                questionnaire,
                &path,
                version,
                expressions.as_deref(),
            )
        };
        errors.extend(findings.issues);
        members(
            questionnaire,
            findings.membership,
            resource,
            handlers,
            errors,
        )
        .await;
    }
}

/// Settles the answers that have to be in a value set.
async fn members(
    questionnaire: &Value,
    membership: Vec<Membership>,
    resource: &Value,
    handlers: &crate::effects::EffectHandlers<'_>,
    errors: &mut Vec<ValidationError>,
) {
    let unchecked = |m: &Membership, why: &str| {
        ValidationError::new(
            ErrorKind::TerminologyBinding,
            m.path.clone(),
            format!(
                "The answer could not be checked against the value set '{}' ({why})",
                m.value_set
            ),
        )
        .with_severity(Severity::Warning)
    };
    let mut remote = Vec::new();
    for m in membership {
        let Some(id) = m.value_set.strip_prefix('#') else {
            remote.push(m);
            continue;
        };
        let contained = list(questionnaire, "contained")
            .iter()
            .find(|r| text(r, "id") == Some(id));
        match contained.and_then(|vs| in_contained(vs, &m.value)) {
            Some(true) => {}
            Some(false) => errors.push(ValidationError::new(
                ErrorKind::TerminologyBinding,
                m.path,
                m.message,
            )),
            None if contained.is_none() => {
                errors.push(unchecked(&m, "the questionnaire does not contain it"))
            }
            None => errors.push(unchecked(&m, "it does not list its codes")),
        }
    }
    let Some(provider) = handlers.terminology else {
        return;
    };
    if remote.is_empty() {
        return;
    }
    let checks: Vec<crate::effects::TxCheck<'_>> = remote
        .iter()
        .map(|m| crate::effects::TxCheck::InValueSet(&m.value_set, &m.value))
        .collect();
    let verdicts = provider
        .check_in_language(&checks, text(resource, "language"))
        .await;
    for (m, verdict) in remote.iter().zip(verdicts) {
        match verdict {
            Ok(verdict) if verdict.valid => {}
            Ok(_) => errors.push(ValidationError::new(
                ErrorKind::TerminologyBinding,
                m.path.clone(),
                m.message.clone(),
            )),
            Err(e) => errors.push(unchecked(m, &e.to_string())),
        }
    }
}

/// Membership in a contained value set that lists its codes; `None` when it
/// takes more than its own text to tell.
fn in_contained(value_set: &Value, value: &CodedValue) -> Option<bool> {
    let (system, code) = match value {
        CodedValue::Code(code) => (None, code.as_str()),
        CodedValue::Coding(coding) => (text(coding, "system"), text(coding, "code")?),
        CodedValue::CodeableConcept(_) => return None,
    };
    let named = |system_there: Option<&str>, concept: &Value| {
        text(concept, "code") == Some(code) && (system.is_none() || system == system_there)
    };
    fn expanded<'a>(contains: &'a [Value], out: &mut Vec<&'a Value>) {
        for c in contains {
            out.push(c);
            expanded(list(c, "contains"), out);
        }
    }
    if let Some(expansion) = value_set.get("expansion") {
        let mut all = Vec::new();
        expanded(list(expansion, "contains"), &mut all);
        return Some(
            all.iter()
                .any(|c| !flag(c, "abstract") && named(text(c, "system"), c)),
        );
    }
    let compose = value_set.get("compose")?;
    let includes = list(compose, "include");
    if includes.is_empty() || !list(compose, "exclude").is_empty() {
        return None;
    }
    let mut member = false;
    for include in includes {
        let concepts = list(include, "concept");
        if concepts.is_empty() || include.get("valueSet").is_some() {
            return None;
        }
        member |= concepts.iter().any(|c| named(text(include, "system"), c));
    }
    Some(member)
}
