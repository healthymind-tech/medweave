//! SNOMED CT Expression Constraint Language (ECL 2.x): parser and an
//! evaluator over the in-memory [`SnomedModel`].
//!
//! Covers the constraint operators (`<`, `<<`, `<!`, `<<!`, `>`, `>>`, `>!`,
//! `>>!`, `!!>`, `!!<`), member-of (`^`), wildcards, conjunction /
//! disjunction / exclusion (which, as the specification requires, may not be
//! mixed without brackets), refinements with attribute groups, cardinality,
//! reverse attributes (`R`), `!=`, numeric, string and boolean comparisons on
//! concrete values, dotted attributes (`.`), and the concept filters
//! `{{ C active = … }}`, `{{ C definitionStatus = … }}` and the description
//! filter `{{ D term = "…" }}` (matched against the preferred term and the
//! first description, which is what the model holds).
//!
//! Besides evaluating a constraint to the concepts it selects, it tests
//! whether a post-coordinated expression satisfies a constraint
//! ([`Evaluator::expression_matches`]): an expression refines its focus
//! concepts, so it is a descendant of each of their ancestors-or-self (never
//! a child, parent, ancestor or reference set member) and carries their
//! relationships plus its own refinement.

use std::collections::HashMap;

use super::model::{ConceptSet, RelValue, SnomedModel};
use super::scg::{self, AttributeValue, Concrete};

/// A constraint operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    DescendantOf,
    DescendantOrSelfOf,
    ChildOf,
    ChildOrSelfOf,
    AncestorOf,
    AncestorOrSelfOf,
    ParentOf,
    ParentOrSelfOf,
    Top,
    Bottom,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Focus {
    Concept(String),
    Wildcard,
    /// `^ x`: members of the reference sets `x` selects.
    MemberOf(Box<Ecl>),
    Nested(Box<Ecl>),
    /// An alternate identifier, `scheme#code` (ECL 2.1), the scheme by its
    /// alias (`LOINC`) or concept id.
    AltId {
        scheme: String,
        code: String,
    },
}

/// A filter comparison operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    /// `=` holds when any of `values` equals `x`, `!=` when none does; the
    /// ordering operators compare with the first value.
    pub fn holds<T: PartialOrd>(self, x: &T, values: &[T]) -> bool {
        match self {
            CmpOp::Eq => values.iter().any(|v| x == v),
            CmpOp::Ne => !values.iter().any(|v| x == v),
            CmpOp::Lt => values.first().is_some_and(|v| x < v),
            CmpOp::Le => values.first().is_some_and(|v| x <= v),
            CmpOp::Gt => values.first().is_some_and(|v| x > v),
            CmpOp::Ge => values.first().is_some_and(|v| x >= v),
        }
    }

    /// `=` → `r`, `!=` → `!r`.
    fn apply(self, r: bool) -> bool {
        if self == CmpOp::Ne { !r } else { r }
    }
}

/// A typed search term: `match:"…"` (the default; each word starts a word
/// of the text) or `wild:"…"` (the whole text, `*` matching anything); and,
/// an HTS extension that the `display regex` filter is written as,
/// `regex:"…"` (the whole text, case-sensitively).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchTerm {
    pub wild: bool,
    pub text: String,
    pub regex: Option<Pattern>,
}

/// A compiled `regex:` search term, anchored at both ends.
#[derive(Debug, Clone)]
pub struct Pattern(regex::Regex);

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}

impl SearchTerm {
    pub fn matches(&self, text: &str) -> bool {
        if let Some(r) = &self.regex {
            return r.0.is_match(text);
        }
        if self.wild {
            return wild_matches(&self.text, text);
        }
        let words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        self.text
            .split_whitespace()
            .map(str::to_lowercase)
            .all(|w| words.iter().any(|x| x.starts_with(w.as_str())))
    }
}

/// `wild:` matching: case-insensitive, anchored at both ends, `*` standing
/// for any run of characters. The pieces between the stars are literal, so
/// taking the leftmost match of each in turn decides it without backtracking.
pub fn wild_matches(pattern: &str, text: &str) -> bool {
    let pattern = pattern.to_lowercase();
    let t = text.to_lowercase();
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return t == pattern;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if t.len() < first.len() + last.len() || !t.starts_with(first) {
        return false;
    }
    let mut pos = first.len();
    for part in &parts[1..parts.len() - 1] {
        if part.is_empty() {
            continue;
        }
        match t[pos..].find(part) {
            Some(i) => pos += i + part.len(),
            None => return false,
        }
    }
    t.len() - pos >= last.len() && t.ends_with(last)
}

/// A filter on the concepts themselves (`{{ C … }}`).
#[derive(Debug, Clone, PartialEq)]
pub enum ConceptFilter {
    Active(CmpOp, bool),
    /// `definitionStatus = primitive / defined`: the primitive flags asked for.
    DefinitionStatus(CmpOp, Vec<bool>),
    DefinitionStatusId(CmpOp, Box<Ecl>),
    Module(CmpOp, Box<Ecl>),
    EffectiveTime(CmpOp, Vec<u32>),
}

/// Which language reference sets a dialect filter names.
#[derive(Debug, Clone, PartialEq)]
pub enum DialectRefsets {
    Ids(Vec<u64>),
    Expr(Box<Ecl>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dialect {
    pub refsets: DialectRefsets,
    /// Acceptability concept ids; `None` when any will do.
    pub acceptability: Option<Vec<u64>>,
}

/// A filter on one description (`{{ D … }}`): a concept passes a block when
/// one of its descriptions passes every filter of the block.
#[derive(Debug, Clone, PartialEq)]
pub enum DescFilter {
    Term(CmpOp, Vec<SearchTerm>),
    Language(CmpOp, Vec<String>),
    TypeId(CmpOp, Box<Ecl>),
    Type(CmpOp, Vec<u64>),
    Dialect(CmpOp, Vec<Dialect>),
    Module(CmpOp, Box<Ecl>),
    EffectiveTime(CmpOp, Vec<u32>),
    Active(CmpOp, bool),
    Id(CmpOp, Vec<u64>),
}

/// The value of a member filter.
#[derive(Debug, Clone, PartialEq)]
pub enum MemberValue {
    Expr(Box<Ecl>),
    Strings(Vec<SearchTerm>),
    Number(f64),
    Time(Vec<u32>),
    Bool(bool),
}

/// A filter on reference set member rows (`^ x {{ M field … }}`).
#[derive(Debug, Clone, PartialEq)]
pub struct MemberFilter {
    pub field: String,
    pub op: CmpOp,
    pub value: MemberValue,
}

/// A history supplement (`{{ + HISTORY… }}`).
#[derive(Debug, Clone, PartialEq)]
pub enum History {
    Min,
    Mod,
    Max,
    Refsets(Box<Ecl>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    Concept(Vec<ConceptFilter>),
    Description(Vec<DescFilter>),
    Member(Vec<MemberFilter>),
    History(History),
}

impl Filter {
    /// Whether it needs the edition's [`Extras`](super::extras::Extras).
    fn needs_extras(&self) -> bool {
        !matches!(self, Filter::Concept(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ecl {
    Sub {
        op: Option<Op>,
        focus: Focus,
        filters: Vec<Filter>,
    },
    Refined(Box<Ecl>, Refinement),
    Dotted(Box<Ecl>, Vec<Ecl>),
    And(Vec<Ecl>),
    Or(Vec<Ecl>),
    Minus(Box<Ecl>, Box<Ecl>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cardinality {
    pub min: u32,
    pub max: Option<u32>,
}

impl Cardinality {
    fn allows(&self, n: u32) -> bool {
        n >= self.min && self.max.is_none_or(|m| n <= m)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Comparison {
    Expression {
        negated: bool,
        value: Box<Ecl>,
    },
    Number {
        op: NumOp,
        value: f64,
    },
    String {
        negated: bool,
        terms: Vec<SearchTerm>,
    },
    Boolean {
        negated: bool,
        value: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeConstraint {
    pub cardinality: Option<Cardinality>,
    pub reverse: bool,
    pub name: Box<Ecl>,
    pub comparison: Comparison,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Refinement {
    Attribute(AttributeConstraint),
    Group(Option<Cardinality>, Box<Refinement>),
    And(Vec<Refinement>),
    Or(Vec<Refinement>),
}

/// A parse error.
#[derive(Debug, Clone, PartialEq)]
pub struct EclError(pub String);

impl std::fmt::Display for EclError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// ── Parser ──────────────────────────────────────────────────────────────────

/// Dialect aliases of `{{ D dialect = … }}` and their language reference sets.
const DIALECT_ALIASES: [(&str, &str); 13] = [
    ("en-us", "900000000000509007"),
    ("en-gb", "900000000000508004"),
    ("en-au", "32570271000036106"),
    ("en-ca", "19491000087109"),
    ("en-nz", "271000210107"),
    ("en-ie", "21000220103"),
    ("fr-ca", "20581000087109"),
    ("fr-be", "21000172104"),
    ("nl-be", "31000172101"),
    ("nl-nl", "31000146106"),
    ("es-es", "448879004"),
    ("sv-se", "46011000052107"),
    ("da-dk", "554461000005103"),
];

/// Deepest accepted nesting of the recursive rules (sub expression
/// constraints and refinements): two levels per bracket, so as many brackets
/// as the SQL subset's [`crate::ecl::parser::MAX_NESTING_DEPTH`].
pub const MAX_DEPTH: usize = 2 * crate::ecl::parser::MAX_NESTING_DEPTH;

/// Parse an expression constraint.
///
/// Bounded like the SQL subset's parser (`crate::ecl::parser`): at most
/// [`MAX_EXPRESSION_LEN`](crate::ecl::parser::MAX_EXPRESSION_LEN) bytes,
/// [`MAX_DEPTH`] nested rules and
/// [`MAX_FOCUS_CONCEPTS`](crate::ecl::parser::MAX_FOCUS_CONCEPTS) concept
/// references. Without them a deeply bracketed expression recursed until the
/// stack overflowed and aborted the process, and a long `OR` chain became an
/// equally deep tree for the SQL evaluators ([`Ecl::to_simple`]).
pub fn parse(text: &str) -> Result<Ecl, EclError> {
    use crate::ecl::parser::{MAX_EXPRESSION_LEN, MAX_FOCUS_CONCEPTS};
    if text.len() > MAX_EXPRESSION_LEN {
        return Err(EclError(format!(
            "expression exceeds the maximum length of {MAX_EXPRESSION_LEN} bytes"
        )));
    }
    let mut p = P {
        s: text.as_bytes(),
        text,
        pos: 0,
        depth: 0,
    };
    let e = p.expression_constraint()?;
    p.ws();
    if p.pos < p.s.len() {
        return Err(p.err("unexpected text"));
    }
    if e.focus_count() > MAX_FOCUS_CONCEPTS {
        return Err(EclError(format!(
            "expression has more than the maximum of {MAX_FOCUS_CONCEPTS} concepts"
        )));
    }
    Ok(e)
}

struct P<'a> {
    s: &'a [u8],
    text: &'a str,
    pos: usize,
    /// Recursive rules open at the current position ([`MAX_DEPTH`]).
    depth: usize,
}

impl P<'_> {
    fn err(&self, what: &str) -> EclError {
        EclError(format!("{what} at character {}", self.pos + 1))
    }

    /// Run a recursive rule one level deeper, refusing past [`MAX_DEPTH`].
    /// The level is given back on every path, failures included: callers
    /// backtrack and try another rule.
    fn nested<T>(&mut self, rule: fn(&mut Self) -> Result<T, EclError>) -> Result<T, EclError> {
        if self.depth >= MAX_DEPTH {
            return Err(self.err(&format!(
                "nesting is deeper than the maximum of {MAX_DEPTH}"
            )));
        }
        self.depth += 1;
        let result = rule(self);
        self.depth -= 1;
        result
    }

    fn ws(&mut self) {
        loop {
            while self.pos < self.s.len() && self.s[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            // Comments: /* … */
            if self.s[self.pos..].starts_with(b"/*") {
                match self.text[self.pos + 2..].find("*/") {
                    Some(e) => self.pos += e + 4,
                    None => self.pos = self.s.len(),
                }
            } else {
                return;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn starts(&self, t: &str) -> bool {
        self.s[self.pos..].starts_with(t.as_bytes())
    }

    fn eat(&mut self, t: &str) -> bool {
        if self.starts(t) {
            self.pos += t.len();
            true
        } else {
            false
        }
    }

    /// A keyword (`AND`, `OR`, `MINUS`), case-insensitive, followed by space
    /// or a bracket.
    fn keyword(&mut self, k: &str) -> bool {
        let end = self.pos + k.len();
        if end <= self.s.len()
            && self.text[self.pos..end].eq_ignore_ascii_case(k)
            && self
                .s
                .get(end)
                .is_none_or(|c| c.is_ascii_whitespace() || *c == b'(')
        {
            self.pos = end;
            true
        } else {
            false
        }
    }

    fn conjunction(&mut self) -> bool {
        self.eat(",") || self.keyword("AND")
    }

    fn expression_constraint(&mut self) -> Result<Ecl, EclError> {
        self.ws();
        let first = self.sub_expression_constraint()?;
        self.ws();
        if self.peek() == Some(b':') {
            self.pos += 1;
            self.ws();
            let r = self.refinement()?;
            return Ok(Ecl::Refined(Box::new(first), r));
        }
        if self.peek() == Some(b'.') {
            let mut attrs = Vec::new();
            while self.peek() == Some(b'.') {
                self.pos += 1;
                self.ws();
                attrs.push(self.sub_expression_constraint()?);
                self.ws();
            }
            return Ok(Ecl::Dotted(Box::new(first), attrs));
        }
        let save = self.pos;
        if self.conjunction() {
            let mut items = vec![first];
            loop {
                self.ws();
                items.push(self.operand()?);
                self.ws();
                if !self.conjunction() {
                    break;
                }
            }
            self.mixed_check()?;
            return Ok(Ecl::And(items));
        }
        self.pos = save;
        if self.keyword("OR") {
            let mut items = vec![first];
            loop {
                self.ws();
                items.push(self.operand()?);
                self.ws();
                if !self.keyword("OR") {
                    break;
                }
            }
            self.mixed_check()?;
            return Ok(Ecl::Or(items));
        }
        if self.keyword("MINUS") {
            self.ws();
            let second = self.operand()?;
            self.mixed_check()?;
            return Ok(Ecl::Minus(Box::new(first), Box::new(second)));
        }
        self.pos = save;
        Ok(first)
    }

    /// An operand of AND / OR / MINUS after the first: a sub expression
    /// constraint, with the refinement that follows it bound to it.
    fn operand(&mut self) -> Result<Ecl, EclError> {
        let sub = self.sub_expression_constraint()?;
        let save = self.pos;
        self.ws();
        if self.peek() == Some(b':') {
            self.pos += 1;
            self.ws();
            let r = self.refinement()?;
            return Ok(Ecl::Refined(Box::new(sub), r));
        }
        self.pos = save;
        Ok(sub)
    }

    /// Conjunction, disjunction and exclusion may not be mixed without
    /// brackets (ECL 2: their precedence is deliberately undefined).
    fn mixed_check(&mut self) -> Result<(), EclError> {
        self.ws();
        let save = self.pos;
        let mixed = self.conjunction() || self.keyword("OR") || self.keyword("MINUS");
        self.pos = save;
        if mixed {
            return Err(self.err(
                "AND, OR and MINUS cannot be combined without brackets to show their precedence",
            ));
        }
        Ok(())
    }

    fn operator(&mut self) -> Option<Op> {
        for (t, op) in [
            ("<<!", Op::ChildOrSelfOf),
            ("<!", Op::ChildOf),
            ("<<", Op::DescendantOrSelfOf),
            (">>!", Op::ParentOrSelfOf),
            (">!", Op::ParentOf),
            (">>", Op::AncestorOrSelfOf),
            ("!!>", Op::Top),
            ("!!<", Op::Bottom),
            ("<", Op::DescendantOf),
            (">", Op::AncestorOf),
        ] {
            if self.eat(t) {
                return Some(op);
            }
        }
        for (k, op) in [
            ("childOrSelfOf", Op::ChildOrSelfOf),
            ("childOf", Op::ChildOf),
            ("descendantOrSelfOf", Op::DescendantOrSelfOf),
            ("descendantOf", Op::DescendantOf),
            ("parentOrSelfOf", Op::ParentOrSelfOf),
            ("parentOf", Op::ParentOf),
            ("ancestorOrSelfOf", Op::AncestorOrSelfOf),
            ("ancestorOf", Op::AncestorOf),
        ] {
            if self.keyword(k) {
                return Some(op);
            }
        }
        None
    }

    fn sub_expression_constraint(&mut self) -> Result<Ecl, EclError> {
        self.nested(Self::sub_expression_constraint_at)
    }

    fn sub_expression_constraint_at(&mut self) -> Result<Ecl, EclError> {
        let op = self.operator();
        self.ws();
        let member_of = self.eat("^") || self.keyword("memberOf");
        self.ws();
        let mut focus = self.focus()?;
        if member_of {
            focus = Focus::MemberOf(Box::new(Ecl::Sub {
                op: None,
                focus,
                filters: vec![],
            }));
        }
        let mut filters = Vec::new();
        loop {
            self.ws();
            if !self.starts("{{") {
                break;
            }
            self.pos += 2;
            filters.push(self.filter_constraint()?);
        }
        Ok(Ecl::Sub { op, focus, filters })
    }

    fn focus(&mut self) -> Result<Focus, EclError> {
        match self.peek() {
            Some(b'*') => {
                self.pos += 1;
                Ok(Focus::Wildcard)
            }
            Some(b'(') => {
                self.pos += 1;
                let inner = self.expression_constraint()?;
                self.ws();
                if !self.eat(")") {
                    return Err(self.err("expected ')'"));
                }
                Ok(Focus::Nested(Box::new(inner)))
            }
            Some(b'"') => {
                // `"scheme#code"`: a quoted alternate identifier.
                let save = self.pos;
                let q = self.quoted()?;
                match q.split_once('#') {
                    Some((scheme, code)) if !scheme.is_empty() && !code.is_empty() => {
                        self.skip_term();
                        Ok(Focus::AltId {
                            scheme: scheme.to_string(),
                            code: code.to_string(),
                        })
                    }
                    _ => {
                        self.pos = save;
                        Err(self.err("expected a concept"))
                    }
                }
            }
            _ => {
                // `scheme#code`: an alternate identifier.
                let start = self.pos;
                while self
                    .peek()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                {
                    self.pos += 1;
                }
                if self.peek() == Some(b'#') && self.pos > start {
                    let scheme = self.text[start..self.pos].to_string();
                    self.pos += 1;
                    let code = if self.peek() == Some(b'"') {
                        self.quoted()?
                    } else {
                        let cs = self.pos;
                        while self.peek().is_some_and(|c| {
                            !c.is_ascii_whitespace()
                                && !matches!(c, b'|' | b')' | b'(' | b'{' | b',')
                        }) {
                            self.pos += 1;
                        }
                        self.text[cs..self.pos].to_string()
                    };
                    if code.is_empty() {
                        return Err(self.err("expected an alternate identifier code"));
                    }
                    self.skip_term();
                    return Ok(Focus::AltId { scheme, code });
                }
                self.pos = start;
                self.concept_reference().map(Focus::Concept)
            }
        }
    }

    /// An optional `|term|` after a reference.
    fn skip_term(&mut self) {
        let save = self.pos;
        self.ws();
        if self.eat("|") {
            if let Some(e) = self.text[self.pos..].find('|') {
                self.pos += e + 1;
                return;
            }
        }
        self.pos = save;
    }

    fn concept_reference(&mut self) -> Result<String, EclError> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
            self.pos += 1;
        }
        let id = &self.text[start..self.pos];
        if id.is_empty() {
            return Err(self.err("expected a concept"));
        }
        if !scg::is_sctid(id) {
            self.pos = start;
            return Err(self.err(&format!("'{id}' is not a valid SNOMED CT identifier")));
        }
        let save = self.pos;
        self.ws();
        if self.eat("|") {
            match self.text[self.pos..].find('|') {
                Some(e) => self.pos += e + 1,
                None => return Err(self.err("unterminated term")),
            }
        } else {
            self.pos = save;
        }
        Ok(id.to_string())
    }

    /// After `{{`: a concept (`C`), description (`D`, the default) or member
    /// (`M`) filter block, or a history supplement (`+ HISTORY…`).
    fn filter_constraint(&mut self) -> Result<Filter, EclError> {
        self.ws();
        if self.eat("+") {
            self.ws();
            let w = self.filter_word();
            let profile = w.to_ascii_uppercase();
            let h = match profile.as_str() {
                "HISTORY" => {
                    self.ws();
                    if self.peek() == Some(b'(') {
                        self.pos += 1;
                        self.ws();
                        let e = if self.eat("*") {
                            Ecl::Sub {
                                op: None,
                                focus: Focus::Wildcard,
                                filters: vec![],
                            }
                        } else {
                            self.expression_constraint()?
                        };
                        self.ws();
                        if !self.eat(")") {
                            return Err(self.err("expected ')'"));
                        }
                        History::Refsets(Box::new(e))
                    } else {
                        History::Max
                    }
                }
                "HISTORY-MIN" => History::Min,
                "HISTORY-MOD" => History::Mod,
                "HISTORY-MAX" => History::Max,
                _ => {
                    return Err(self.err(
                        "expected HISTORY, HISTORY-MIN, HISTORY-MOD or HISTORY-MAX after '{{ +'",
                    ));
                }
            };
            self.ws();
            if !self.eat("}}") {
                return Err(self.err("expected '}}'"));
            }
            return Ok(Filter::History(h));
        }
        let kind = if self.keyword("C") || self.keyword("c") {
            'C'
        } else if self.keyword("M") || self.keyword("m") {
            'M'
        } else {
            let _ = self.keyword("D") || self.keyword("d");
            'D'
        };
        let mut concept = Vec::new();
        let mut desc = Vec::new();
        let mut member = Vec::new();
        loop {
            self.ws();
            let name = self.filter_word();
            if name.is_empty() {
                return Err(self.err("expected a filter name"));
            }
            self.ws();
            let op = self
                .cmp_op()
                .ok_or_else(|| self.err("expected a comparison operator"))?;
            self.ws();
            let lower = name.to_ascii_lowercase();
            let eq_only = |p: &Self, op: CmpOp| -> Result<(), EclError> {
                if matches!(op, CmpOp::Eq | CmpOp::Ne) {
                    Ok(())
                } else {
                    Err(p.err(&format!("the filter '{name}' only takes = or !=")))
                }
            };
            match kind {
                'C' => concept.push(match lower.as_str() {
                    "active" => {
                        eq_only(self, op)?;
                        ConceptFilter::Active(op, self.boolean()?)
                    }
                    "definitionstatus" => {
                        eq_only(self, op)?;
                        let words = self.word_set()?;
                        let mut v = Vec::new();
                        for w in words {
                            match w.to_ascii_lowercase().as_str() {
                                "primitive" => v.push(true),
                                "defined" => v.push(false),
                                _ => return Err(self.err("expected primitive or defined")),
                            }
                        }
                        ConceptFilter::DefinitionStatus(op, v)
                    }
                    "definitionstatusid" => {
                        eq_only(self, op)?;
                        ConceptFilter::DefinitionStatusId(op, Box::new(self.expr_or_list()?))
                    }
                    "moduleid" => {
                        eq_only(self, op)?;
                        ConceptFilter::Module(op, Box::new(self.expr_or_list()?))
                    }
                    "effectivetime" => ConceptFilter::EffectiveTime(op, self.times()?),
                    n => {
                        return Err(EclError(format!(
                            "the concept filter '{n}' is not supported"
                        )));
                    }
                }),
                'D' => {
                    if !matches!(op, CmpOp::Eq | CmpOp::Ne) && lower != "effectivetime" {
                        return Err(self.err(&format!("the filter '{name}' only takes = or !=")));
                    }
                    desc.push(match lower.as_str() {
                        "term" => DescFilter::Term(op, self.search_terms()?),
                        "language" => DescFilter::Language(
                            op,
                            self.word_set()?
                                .into_iter()
                                .map(|w| w.to_ascii_lowercase())
                                .collect(),
                        ),
                        "typeid" => DescFilter::TypeId(op, Box::new(self.expr_or_list()?)),
                        "type" => {
                            let mut v = Vec::new();
                            for w in self.word_set()? {
                                v.push(match w.to_ascii_lowercase().as_str() {
                                    "syn" => super::SYNONYM.parse().unwrap_or(0),
                                    "fsn" => super::FSN.parse().unwrap_or(0),
                                    "def" => super::DEFINITION.parse().unwrap_or(0),
                                    _ => return Err(self.err("expected syn, fsn or def")),
                                });
                            }
                            DescFilter::Type(op, v)
                        }
                        "dialectid" => DescFilter::Dialect(op, self.dialects(true)?),
                        "dialect" => DescFilter::Dialect(op, self.dialects(false)?),
                        "moduleid" => DescFilter::Module(op, Box::new(self.expr_or_list()?)),
                        "effectivetime" => DescFilter::EffectiveTime(op, self.times()?),
                        "active" => DescFilter::Active(op, self.boolean()?),
                        "id" => DescFilter::Id(
                            op,
                            self.word_set()?
                                .iter()
                                .map(|w| w.parse().unwrap_or(0))
                                .collect(),
                        ),
                        n => {
                            return Err(EclError(format!(
                                "the description filter '{n}' is not supported"
                            )));
                        }
                    })
                }
                _ => {
                    let value = match lower.as_str() {
                        "effectivetime" => MemberValue::Time(self.times()?),
                        "active" => MemberValue::Bool(self.boolean()?),
                        _ => self.member_value()?,
                    };
                    member.push(MemberFilter {
                        field: name.clone(),
                        op,
                        value,
                    });
                }
            }
            self.ws();
            if self.eat("}}") {
                break;
            }
            if !self.eat(",") {
                return Err(self.err("expected '}}'"));
            }
        }
        Ok(match kind {
            'C' => Filter::Concept(concept),
            'M' => Filter::Member(member),
            _ => Filter::Description(desc),
        })
    }

    /// A filter name or keyword: letters, digits and `-`.
    fn filter_word(&mut self) -> String {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            self.pos += 1;
        }
        self.text[start..self.pos].to_string()
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        for (t, op) in [
            ("!=", CmpOp::Ne),
            ("<=", CmpOp::Le),
            (">=", CmpOp::Ge),
            ("=", CmpOp::Eq),
            ("<", CmpOp::Lt),
            (">", CmpOp::Gt),
        ] {
            if self.eat(t) {
                return Some(op);
            }
        }
        None
    }

    /// `word` or `( word word … )`.
    fn word_set(&mut self) -> Result<Vec<String>, EclError> {
        if self.eat("(") {
            let mut out = Vec::new();
            loop {
                self.ws();
                if self.eat(")") {
                    break;
                }
                let w = self.filter_word();
                if w.is_empty() {
                    return Err(self.err("expected ')'"));
                }
                out.push(w);
            }
            if out.is_empty() {
                return Err(self.err("an empty set"));
            }
            return Ok(out);
        }
        let w = self.filter_word();
        if w.is_empty() {
            return Err(self.err("expected a value"));
        }
        Ok(vec![w])
    }

    /// A sub expression constraint, or a bracketed list of concept ids
    /// (`( id id … )`) as their disjunction.
    fn expr_or_list(&mut self) -> Result<Ecl, EclError> {
        let save = self.pos;
        if let Ok(e) = self.sub_expression_constraint() {
            return Ok(e);
        }
        self.pos = save;
        if !self.eat("(") {
            return self.sub_expression_constraint();
        }
        let mut items = Vec::new();
        loop {
            self.ws();
            if self.eat(")") {
                break;
            }
            items.push(Ecl::Sub {
                op: None,
                focus: Focus::Concept(self.concept_reference()?),
                filters: vec![],
            });
        }
        Ok(Ecl::Or(items))
    }

    /// `"YYYYMMDD"` or `( "…" "…" )`.
    fn times(&mut self) -> Result<Vec<u32>, EclError> {
        let one = |p: &mut Self| -> Result<u32, EclError> {
            p.ws();
            let t = p.quoted()?;
            if t.len() != 8 || !t.bytes().all(|b| b.is_ascii_digit()) {
                return Err(p.err(&format!("invalid effectiveTime \"{t}\": expected YYYYMMDD")));
            }
            Ok(t.parse().unwrap_or(0))
        };
        if self.eat("(") {
            let mut out = Vec::new();
            loop {
                self.ws();
                if self.eat(")") {
                    break;
                }
                out.push(one(self)?);
            }
            return Ok(out);
        }
        Ok(vec![one(self)?])
    }

    /// `[match:|wild:]"…"` or a bracketed set of them.
    fn search_terms(&mut self) -> Result<Vec<SearchTerm>, EclError> {
        let one = |p: &mut Self| -> Result<SearchTerm, EclError> {
            p.ws();
            let (mut wild, mut regex) = (false, false);
            if p.eat("wild:") {
                wild = true;
            } else if p.eat("regex:") {
                regex = true;
            } else {
                p.eat("match:");
            }
            p.ws();
            let text = p.quoted()?;
            let regex = if regex {
                let compiled = regex::RegexBuilder::new(&format!("^(?:{text})$"))
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|e| p.err(&format!("invalid regex search term: {e}")))?;
                Some(Pattern(compiled))
            } else {
                None
            };
            Ok(SearchTerm { wild, text, regex })
        };
        if self.eat("(") {
            let mut out = Vec::new();
            loop {
                self.ws();
                if self.eat(")") {
                    break;
                }
                out.push(one(self)?);
            }
            if out.is_empty() {
                return Err(self.err("an empty set of search terms"));
            }
            return Ok(out);
        }
        Ok(vec![one(self)?])
    }

    /// The dialects of a `dialect` (aliases) or `dialectId` (concepts) filter,
    /// each with an optional acceptability set.
    fn dialects(&mut self, by_id: bool) -> Result<Vec<Dialect>, EclError> {
        let alias = |p: &mut Self| -> Result<DialectRefsets, EclError> {
            let w = p.filter_word().to_ascii_lowercase();
            match DIALECT_ALIASES.iter().find(|(a, _)| *a == w) {
                Some((_, id)) => Ok(DialectRefsets::Ids(vec![id.parse().unwrap_or(0)])),
                None => Err(p.err(&format!("unknown dialect alias '{w}'"))),
            }
        };
        let mut out = Vec::new();
        let bracketed = self.peek() == Some(b'(')
            && !(by_id && {
                // `( << x )` is an expression, `( id (prefer) id )` a list.
                let save = self.pos;
                let ok = self.sub_expression_constraint().is_ok();
                self.pos = save;
                ok
            });
        if bracketed {
            self.pos += 1;
            loop {
                self.ws();
                if self.eat(")") {
                    break;
                }
                let refsets = if by_id {
                    DialectRefsets::Ids(vec![self.concept_reference()?.parse().unwrap_or(0)])
                } else {
                    alias(self)?
                };
                self.ws();
                let acceptability = self.acceptability()?;
                out.push(Dialect {
                    refsets,
                    acceptability,
                });
            }
        } else {
            let refsets = if by_id {
                DialectRefsets::Expr(Box::new(self.sub_expression_constraint()?))
            } else {
                alias(self)?
            };
            out.push(Dialect {
                refsets,
                acceptability: None,
            });
        }
        self.ws();
        if let Some(acc) = self.acceptability()? {
            for d in &mut out {
                if d.acceptability.is_none() {
                    d.acceptability = Some(acc.clone());
                }
            }
        }
        Ok(out)
    }

    /// `( preferred / acceptable / prefer / accept / id … )`, if there.
    fn acceptability(&mut self) -> Result<Option<Vec<u64>>, EclError> {
        if self.peek() != Some(b'(') {
            return Ok(None);
        }
        let save = self.pos;
        self.pos += 1;
        let mut out = Vec::new();
        loop {
            self.ws();
            if self.eat(")") {
                break;
            }
            let w = self.filter_word();
            match w.to_ascii_lowercase().as_str() {
                "preferred" | "prefer" => out.push(900000000000548007),
                "acceptable" | "accept" => out.push(900000000000549004),
                _ if scg::is_sctid(&w) => {
                    out.push(w.parse().unwrap_or(0));
                    self.ws();
                    if self.eat("|") {
                        if let Some(e) = self.text[self.pos..].find('|') {
                            self.pos += e + 1;
                        }
                    }
                }
                _ => {
                    self.pos = save;
                    return Ok(None);
                }
            }
        }
        if out.is_empty() {
            return Err(self.err("an empty acceptability set"));
        }
        Ok(Some(out))
    }

    /// The value of a member filter on an additional field.
    fn member_value(&mut self) -> Result<MemberValue, EclError> {
        if self.eat("#") {
            return Ok(MemberValue::Number(self.number()?));
        }
        if self.peek() == Some(b'"') || self.starts("match:") || self.starts("wild:") {
            return Ok(MemberValue::Strings(self.search_terms()?));
        }
        if self.peek() == Some(b'(') {
            let save = self.pos;
            self.pos += 1;
            self.ws();
            let strings = self.peek() == Some(b'"') || self.starts("match:");
            self.pos = save;
            if strings {
                return Ok(MemberValue::Strings(self.search_terms()?));
            }
        }
        for (k, v) in [("true", true), ("false", false)] {
            if self.keyword(k) || (self.starts(k) && self.s.get(self.pos + k.len()).is_none()) {
                if self.starts(k) {
                    self.pos += k.len();
                }
                return Ok(MemberValue::Bool(v));
            }
        }
        Ok(MemberValue::Expr(Box::new(self.expr_or_list()?)))
    }

    fn word(&mut self) -> String {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) {
            self.pos += 1;
        }
        self.text[start..self.pos].to_string()
    }

    fn boolean(&mut self) -> Result<bool, EclError> {
        match self.word().to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err(self.err("expected true or false")),
        }
    }

    fn quoted(&mut self) -> Result<String, EclError> {
        if !self.eat("\"") {
            return Err(self.err("expected a quoted string"));
        }
        let mut out = String::new();
        let mut it = self.text[self.pos..].char_indices();
        while let Some((i, c)) = it.next() {
            match c {
                '"' => {
                    self.pos += i + 1;
                    return Ok(out);
                }
                '\\' => {
                    if let Some((_, n)) = it.next() {
                        out.push(n);
                    }
                }
                c => out.push(c),
            }
        }
        Err(self.err("unterminated string"))
    }

    fn refinement(&mut self) -> Result<Refinement, EclError> {
        self.nested(Self::refinement_at)
    }

    fn refinement_at(&mut self) -> Result<Refinement, EclError> {
        let first = self.sub_refinement()?;
        self.ws();
        let save = self.pos;
        if self.conjunction() {
            let mut items = vec![first];
            loop {
                self.ws();
                items.push(self.sub_refinement()?);
                self.ws();
                let s = self.pos;
                if !self.conjunction() {
                    self.pos = s;
                    break;
                }
            }
            return Ok(Refinement::And(items));
        }
        self.pos = save;
        if self.keyword("OR") {
            let mut items = vec![first];
            loop {
                self.ws();
                items.push(self.sub_refinement()?);
                self.ws();
                if !self.keyword("OR") {
                    break;
                }
            }
            return Ok(Refinement::Or(items));
        }
        Ok(first)
    }

    fn sub_refinement(&mut self) -> Result<Refinement, EclError> {
        self.ws();
        let card = if self.peek() == Some(b'[') {
            Some(self.cardinality()?)
        } else {
            None
        };
        self.ws();
        if self.peek() == Some(b'{') && !self.starts("{{") {
            self.pos += 1;
            let inner = self.refinement()?;
            self.ws();
            if !self.eat("}") {
                return Err(self.err("expected '}'"));
            }
            return Ok(Refinement::Group(card, Box::new(inner)));
        }
        if card.is_none() && self.peek() == Some(b'(') {
            // A bracketed refinement — or an attribute whose name is a
            // bracketed constraint; try the refinement first.
            let save = self.pos;
            self.pos += 1;
            if let Ok(inner) = self.refinement() {
                self.ws();
                if self.eat(")") {
                    return Ok(inner);
                }
            }
            self.pos = save;
        }
        self.attribute(card).map(Refinement::Attribute)
    }

    fn cardinality(&mut self) -> Result<Cardinality, EclError> {
        self.pos += 1;
        self.ws();
        let num = |p: &mut Self| -> Option<u32> {
            let s = p.pos;
            while p.peek().is_some_and(|c| c.is_ascii_digit()) {
                p.pos += 1;
            }
            p.text[s..p.pos].parse().ok()
        };
        let min = num(self).ok_or_else(|| self.err("expected a minimum cardinality"))?;
        self.ws();
        if !self.eat("..") {
            return Err(self.err("expected '..'"));
        }
        self.ws();
        let max = if self.eat("*") {
            None
        } else {
            Some(num(self).ok_or_else(|| self.err("expected a maximum cardinality"))?)
        };
        self.ws();
        if !self.eat("]") {
            return Err(self.err("expected ']'"));
        }
        if max.is_some_and(|m| m < min) {
            return Err(self.err("the maximum cardinality is less than the minimum"));
        }
        Ok(Cardinality { min, max })
    }

    fn attribute(&mut self, card: Option<Cardinality>) -> Result<AttributeConstraint, EclError> {
        self.ws();
        let reverse = self.peek() == Some(b'R')
            && self.s.get(self.pos + 1).is_some_and(|c| {
                c.is_ascii_whitespace()
                    || c.is_ascii_digit()
                    || *c == b'<'
                    || *c == b'('
                    || *c == b'*'
            });
        if reverse {
            self.pos += 1;
            self.ws();
        }
        let name = self.sub_expression_constraint()?;
        self.ws();
        let comparison = if self.eat("!=") {
            self.value_after(true, NumOp::Ne)?
        } else if self.eat("=") {
            self.value_after(false, NumOp::Eq)?
        } else {
            let op = if self.eat("<=") {
                NumOp::Le
            } else if self.eat(">=") {
                NumOp::Ge
            } else if self.eat("<") {
                NumOp::Lt
            } else if self.eat(">") {
                NumOp::Gt
            } else {
                return Err(self.err("expected a comparison operator"));
            };
            self.ws();
            if !self.eat("#") {
                return Err(self.err("expected a number"));
            }
            Comparison::Number {
                op,
                value: self.number()?,
            }
        };
        if reverse && !matches!(comparison, Comparison::Expression { .. }) {
            return Err(self.err("a reverse attribute needs a concept value"));
        }
        Ok(AttributeConstraint {
            cardinality: card,
            reverse,
            name: Box::new(name),
            comparison,
        })
    }

    fn value_after(&mut self, negated: bool, op: NumOp) -> Result<Comparison, EclError> {
        self.ws();
        if self.eat("#") {
            return Ok(Comparison::Number {
                op,
                value: self.number()?,
            });
        }
        if self.peek() == Some(b'"') || self.starts("wild:") || self.starts("match:") {
            return Ok(Comparison::String {
                negated,
                terms: self.search_terms()?,
            });
        }
        if self.peek() == Some(b'(') {
            let save = self.pos;
            self.pos += 1;
            self.ws();
            let strings =
                self.peek() == Some(b'"') || self.starts("wild:") || self.starts("match:");
            self.pos = save;
            if strings {
                return Ok(Comparison::String {
                    negated,
                    terms: self.search_terms()?,
                });
            }
        }
        for (k, v) in [("true", true), ("false", false)] {
            if self.keyword(k) || (self.starts(k) && self.s.get(self.pos + k.len()).is_none()) {
                if self.starts(k) {
                    self.pos += k.len();
                }
                return Ok(Comparison::Boolean { negated, value: v });
            }
        }
        let value = self.sub_expression_constraint()?;
        Ok(Comparison::Expression {
            negated,
            value: Box::new(value),
        })
    }

    fn number(&mut self) -> Result<f64, EclError> {
        let s = self.pos;
        if matches!(self.peek(), Some(b'-' | b'+')) {
            self.pos += 1;
        }
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == b'.') {
            self.pos += 1;
        }
        self.text[s..self.pos]
            .parse()
            .map_err(|_| self.err("expected a number"))
    }
}

// ── Analysis ────────────────────────────────────────────────────────────────

impl Ecl {
    /// Every concept id named, for existence checks.
    pub fn concept_ids(&self) -> Vec<String> {
        self.named().0
    }

    /// The reference sets named directly by `^ id`.
    pub fn member_refsets(&self) -> Vec<String> {
        self.named().1
    }

    /// How many sub expression constraints (focus concepts, wildcards,
    /// alternate identifiers) it has, outside filters.
    fn focus_count(&self) -> usize {
        fn sub(e: &Ecl) -> usize {
            match e {
                Ecl::Sub { focus, .. } => {
                    1 + match focus {
                        Focus::MemberOf(x) | Focus::Nested(x) => sub(x),
                        _ => 0,
                    }
                }
                Ecl::Refined(b, r) => sub(b) + refinement(r),
                Ecl::Dotted(b, attrs) => sub(b) + attrs.iter().map(sub).sum::<usize>(),
                Ecl::And(v) | Ecl::Or(v) => v.iter().map(sub).sum(),
                Ecl::Minus(a, b) => sub(a) + sub(b),
            }
        }
        fn refinement(r: &Refinement) -> usize {
            match r {
                Refinement::Attribute(a) => {
                    sub(&a.name)
                        + match &a.comparison {
                            Comparison::Expression { value, .. } => sub(value),
                            _ => 0,
                        }
                }
                Refinement::Group(_, r) => refinement(r),
                Refinement::And(v) | Refinement::Or(v) => v.iter().map(refinement).sum(),
            }
        }
        sub(self)
    }

    /// `(concept ids, ids named by ^)`.
    fn named(&self) -> (Vec<String>, Vec<String>) {
        type Named = (Vec<String>, Vec<String>);
        fn sub(e: &Ecl, out: &mut Named) {
            match e {
                Ecl::Sub { focus, .. } => focus_ids(focus, out),
                Ecl::Refined(b, r) => {
                    sub(b, out);
                    refinement(r, out);
                }
                Ecl::Dotted(b, attrs) => {
                    sub(b, out);
                    attrs.iter().for_each(|a| sub(a, out));
                }
                Ecl::And(v) | Ecl::Or(v) => v.iter().for_each(|x| sub(x, out)),
                Ecl::Minus(a, b) => {
                    sub(a, out);
                    sub(b, out);
                }
            }
        }
        fn focus_ids(f: &Focus, out: &mut Named) {
            match f {
                Focus::Concept(c) => out.0.push(c.clone()),
                Focus::Wildcard => {}
                // A reference set named directly need not be a concept of
                // the edition (an extension's refset); it just has members.
                Focus::MemberOf(x) => match x.as_ref() {
                    Ecl::Sub {
                        op: None,
                        focus: Focus::Concept(c),
                        ..
                    } => out.1.push(c.clone()),
                    x => sub(x, out),
                },
                Focus::Nested(x) => sub(x, out),
                Focus::AltId { .. } => {}
            }
        }
        fn refinement(r: &Refinement, out: &mut Named) {
            match r {
                Refinement::Attribute(a) => {
                    sub(&a.name, out);
                    if let Comparison::Expression { value, .. } = &a.comparison {
                        sub(value, out);
                    }
                }
                Refinement::Group(_, r) => refinement(r, out),
                Refinement::And(v) | Refinement::Or(v) => v.iter().for_each(|x| refinement(x, out)),
            }
        }
        let mut out = Named::default();
        sub(self, &mut out);
        out
    }

    /// Whether evaluating it needs the edition's
    /// [`Extras`](super::extras::Extras): descriptions, member rows or
    /// alternate identifiers.
    pub fn needs_extras(&self) -> bool {
        fn sub(e: &Ecl) -> bool {
            match e {
                Ecl::Sub { focus, filters, .. } => {
                    filters.iter().any(Filter::needs_extras)
                        || match focus {
                            Focus::AltId { .. } => true,
                            Focus::MemberOf(x) | Focus::Nested(x) => sub(x),
                            _ => false,
                        }
                        || filters.iter().any(|f| match f {
                            Filter::Concept(list) => list.iter().any(|c| match c {
                                ConceptFilter::DefinitionStatusId(_, e)
                                | ConceptFilter::Module(_, e) => sub(e),
                                _ => false,
                            }),
                            Filter::History(History::Refsets(e)) => sub(e),
                            _ => false,
                        })
                }
                Ecl::Refined(b, r) => sub(b) || refinement(r),
                Ecl::Dotted(b, attrs) => sub(b) || attrs.iter().any(sub),
                Ecl::And(v) | Ecl::Or(v) => v.iter().any(sub),
                Ecl::Minus(a, b) => sub(a) || sub(b),
            }
        }
        fn refinement(r: &Refinement) -> bool {
            match r {
                Refinement::Attribute(a) => {
                    sub(&a.name)
                        || matches!(&a.comparison, Comparison::Expression { value, .. } if sub(value))
                }
                Refinement::Group(_, r) => refinement(r),
                Refinement::And(v) | Refinement::Or(v) => v.iter().any(refinement),
            }
        }
        sub(self)
    }

    /// The constraint in the subset the SQL evaluators handle over the
    /// closure table (`crate::ecl::EclExpr`), if it is in it.
    pub fn to_simple(&self) -> Option<crate::ecl::EclExpr> {
        use crate::ecl::{ConceptOperator as O, EclExpr as E, FocusConcept as F};
        let fold = |items: &[Ecl], f: fn(Box<E>, Box<E>) -> E| -> Option<E> {
            let mut it = items.iter();
            let mut acc = it.next()?.to_simple()?;
            for x in it {
                acc = f(Box::new(acc), Box::new(x.to_simple()?));
            }
            Some(acc)
        };
        match self {
            Ecl::Sub { op, focus, filters } if filters.is_empty() => {
                let op = match op {
                    None => None,
                    Some(Op::DescendantOf) => Some(O::DescendantOf),
                    Some(Op::DescendantOrSelfOf) => Some(O::DescendantOrSelf),
                    Some(Op::AncestorOf) => Some(O::AncestorOf),
                    Some(Op::AncestorOrSelfOf) => Some(O::AncestorOrSelf),
                    Some(_) => return None,
                };
                match focus {
                    Focus::Concept(c) => Some(E::Focus {
                        op,
                        concept: F::Id(c.clone()),
                    }),
                    // `< *` is every concept with a parent: the model knows.
                    Focus::Wildcard if op.is_none() => Some(E::Focus {
                        op,
                        concept: F::Wildcard,
                    }),
                    Focus::Nested(inner) if op.is_none() => inner.to_simple(),
                    Focus::MemberOf(inner) if op.is_none() => match inner.as_ref() {
                        Ecl::Sub {
                            op: None,
                            focus: Focus::Concept(c),
                            filters,
                        } if filters.is_empty() => Some(E::MemberOf(Box::new(E::Focus {
                            op: None,
                            concept: F::Id(c.clone()),
                        }))),
                        Ecl::Sub {
                            op: None,
                            focus: Focus::Wildcard,
                            filters,
                        } if filters.is_empty() => Some(E::MemberOf(Box::new(E::Focus {
                            op: None,
                            concept: F::Wildcard,
                        }))),
                        _ => None,
                    },
                    _ => None,
                }
            }
            Ecl::And(v) => fold(v, E::And),
            Ecl::Or(v) => fold(v, E::Or),
            Ecl::Minus(a, b) => Some(E::Minus(Box::new(a.to_simple()?), Box::new(b.to_simple()?))),
            _ => None,
        }
    }
}

// ── Evaluation ──────────────────────────────────────────────────────────────

/// A post-coordinated expression as the evaluator sees it: its focus
/// concepts and its relationships (theirs plus its refinement).
#[derive(Debug, Clone, Default)]
pub struct Virtual {
    pub foci: Vec<u32>,
    /// Relationship groups; ungrouped attributes are one-member groups.
    pub groups: Vec<Vec<(u32, VValue)>>,
}

#[derive(Debug, Clone)]
pub enum VValue {
    Concept(u32),
    Expression(Box<Virtual>),
    Concrete(Concrete),
}

impl Virtual {
    /// Build from a parsed sub-expression; unknown concepts are `Err(id)`.
    pub fn from_sub(m: &SnomedModel, e: &scg::SubExpression) -> Result<Virtual, String> {
        let idx = |id: &str| m.idx(id).ok_or_else(|| id.to_string());
        let mut v = Virtual::default();
        for f in &e.focus {
            v.foci.push(idx(&f.id)?);
        }
        for &f in &v.foci {
            v.groups.extend(concept_groups(m, f));
        }
        let value = |a: &scg::Attribute| -> Result<(u32, VValue), String> {
            let t = idx(&a.name.id)?;
            let val = match &a.value {
                AttributeValue::Concept(c) => VValue::Concept(idx(&c.id)?),
                AttributeValue::Expression(x) => {
                    VValue::Expression(Box::new(Virtual::from_sub(m, x)?))
                }
                AttributeValue::Concrete(c) => VValue::Concrete(c.clone()),
            };
            Ok((t, val))
        };
        for a in &e.ungrouped {
            v.groups.push(vec![value(a)?]);
        }
        for g in &e.groups {
            v.groups
                .push(g.iter().map(value).collect::<Result<_, _>>()?);
        }
        Ok(v)
    }
}

/// The relationship groups of a concept; ungrouped ones each on their own.
pub fn concept_groups(m: &SnomedModel, c: u32) -> Vec<Vec<(u32, VValue)>> {
    let mut by_group: Vec<(u16, Vec<(u32, VValue)>)> = Vec::new();
    let mut out = Vec::new();
    for r in &m.rels[c as usize] {
        let v = match &r.value {
            RelValue::Concept(x) => VValue::Concept(*x),
            RelValue::Concrete(x) => VValue::Concrete(x.clone()),
        };
        if r.group == 0 {
            out.push(vec![(r.type_id, v)]);
        } else if let Some(g) = by_group.iter_mut().find(|(g, _)| *g == r.group) {
            g.1.push((r.type_id, v));
        } else {
            by_group.push((r.group, vec![(r.type_id, v)]));
        }
    }
    out.extend(by_group.into_iter().map(|(_, g)| g));
    out
}

/// The relationship groups (group > 0) of a concept.
fn role_groups(m: &SnomedModel, c: u32) -> Vec<Vec<(u32, VValue)>> {
    let mut by_group: Vec<(u16, Vec<(u32, VValue)>)> = Vec::new();
    for r in &m.rels[c as usize] {
        if r.group == 0 {
            continue;
        }
        let v = match &r.value {
            RelValue::Concept(x) => VValue::Concept(*x),
            RelValue::Concrete(x) => VValue::Concrete(x.clone()),
        };
        match by_group.iter_mut().find(|(g, _)| *g == r.group) {
            Some(g) => g.1.push((r.type_id, v)),
            None => by_group.push((r.group, vec![(r.type_id, v)])),
        }
    }
    by_group.into_iter().map(|(_, g)| g).collect()
}

/// What a refinement is tested against.
enum Subject<'a> {
    Concept(u32),
    Virtual(&'a Virtual),
}

/// Evaluates constraints over one model, memoising sub-results.
pub struct Evaluator<'m> {
    m: &'m SnomedModel,
    memo: HashMap<*const Ecl, std::rc::Rc<ConceptSet>>,
}

/// An unknown concept named in a constraint.
#[derive(Debug, Clone, PartialEq)]
pub enum EvalError {
    /// A concept the edition does not have.
    Unknown(String),
    /// A constraint that cannot be evaluated here (an unknown alternate
    /// identifier, a member filter on a field the reference set lacks, …).
    Invalid(String),
}

/// The old name of [`EvalError`].
pub type UnknownConcept = EvalError;

impl<'m> Evaluator<'m> {
    pub fn new(m: &'m SnomedModel) -> Self {
        Evaluator {
            m,
            memo: HashMap::new(),
        }
    }

    /// The concepts `e` selects.
    pub fn eval(&mut self, e: &Ecl) -> Result<std::rc::Rc<ConceptSet>, UnknownConcept> {
        // Sub-results are memoised by node address, which only identifies a
        // node while the expression it belongs to is alive.
        self.memo.clear();
        self.eval_rc(e)
    }

    fn eval_rc(&mut self, e: &Ecl) -> Result<std::rc::Rc<ConceptSet>, UnknownConcept> {
        let key = e as *const Ecl;
        if let Some(s) = self.memo.get(&key) {
            return Ok(s.clone());
        }
        let set = self.eval_inner(e)?;
        let rc = std::rc::Rc::new(set);
        self.memo.insert(key, rc.clone());
        Ok(rc)
    }

    fn all(&self) -> ConceptSet {
        (0..self.m.len() as u32).collect()
    }

    fn eval_inner(&mut self, e: &Ecl) -> Result<ConceptSet, UnknownConcept> {
        let m = self.m;
        Ok(match e {
            Ecl::Sub { op, focus, filters } => {
                let base = self.focus_base(focus, filters)?;
                let mut set = match op {
                    None => base,
                    Some(op) => self.apply_op(*op, &base, matches!(focus, Focus::Wildcard)),
                };
                for f in filters {
                    set = self.apply_filter(set, f, focus)?;
                }
                set
            }
            Ecl::Refined(base, r) => {
                if let Some(found) = self.refined_branch(base, r)? {
                    return Ok(found);
                }
                let base = self.eval_rc(base)?;
                let mut out = ConceptSet::default();
                if let Some(candidates) = self.candidates(r, base.len()) {
                    for c in candidates {
                        if base.contains(&c) && self.refinement(&Subject::Concept(c), r)? {
                            out.insert(c);
                        }
                    }
                    return Ok(out);
                }
                for &c in base.iter() {
                    if self.may_satisfy(c, r)? && self.refinement(&Subject::Concept(c), r)? {
                        out.insert(c);
                    }
                }
                out
            }
            Ecl::Dotted(base, attrs) => {
                let mut cur = (*self.eval_rc(base)?).clone();
                for a in attrs {
                    let names = self.eval_rc(a)?;
                    let mut next = ConceptSet::default();
                    for &c in &cur {
                        for r in &m.rels[c as usize] {
                            if let RelValue::Concept(v) = r.value {
                                if names.contains(&r.type_id) {
                                    next.insert(v);
                                }
                            }
                        }
                    }
                    cur = next;
                }
                cur
            }
            Ecl::And(items) => {
                let mut acc: Option<ConceptSet> = None;
                for x in items {
                    let s = self.eval_rc(x)?;
                    acc = Some(match acc {
                        None => (*s).clone(),
                        Some(a) => a.into_iter().filter(|c| s.contains(c)).collect(),
                    });
                }
                acc.unwrap_or_default()
            }
            Ecl::Or(items) => {
                let mut acc = ConceptSet::default();
                for x in items {
                    acc.extend(self.eval_rc(x)?.iter().copied());
                }
                acc
            }
            Ecl::Minus(a, b) => {
                let a = self.eval_rc(a)?;
                let b = self.eval_rc(b)?;
                a.iter().filter(|c| !b.contains(c)).copied().collect()
            }
        })
    }

    /// The concepts a focus names, before its operator and filters
    /// (`filters` only for the member filters of `^`).
    fn focus_base(&mut self, focus: &Focus, filters: &[Filter]) -> Result<ConceptSet, EvalError> {
        let m = self.m;
        Ok(match focus {
            Focus::Concept(c) => {
                let i = m.idx(c).ok_or_else(|| EvalError::Unknown(c.clone()))?;
                ConceptSet::from_iter([i])
            }
            Focus::Wildcard => self.all(),
            Focus::Nested(x) => (*self.eval_rc(x)?).clone(),
            Focus::AltId { scheme, code } => self.alt_id(scheme, code)?,
            Focus::MemberOf(x) if filters.iter().any(|f| matches!(f, Filter::Member(_))) => {
                let refsets = self.eval_rc(x)?;
                self.filtered_members(&refsets, filters)?
            }
            Focus::MemberOf(x) => {
                let refsets = match x.as_ref() {
                    Ecl::Sub {
                        op: None,
                        focus: Focus::Concept(c),
                        filters,
                    } if filters.is_empty() => std::rc::Rc::new(m.idx(c).into_iter().collect()),
                    _ => self.eval_rc(x)?,
                };
                let mut out = ConceptSet::default();
                for r in refsets.iter() {
                    if let Some(members) = m.refsets.get(r) {
                        out.extend(members.iter().copied());
                    }
                }
                out
            }
        })
    }

    fn apply_op(&self, op: Op, base: &ConceptSet, wildcard: bool) -> ConceptSet {
        let m = self.m;
        let mut out = ConceptSet::default();
        match op {
            Op::DescendantOf | Op::DescendantOrSelfOf if wildcard => {
                out = base.clone();
                if op == Op::DescendantOf {
                    out.retain(|&c| !m.parents[c as usize].is_empty());
                }
            }
            Op::AncestorOf | Op::AncestorOrSelfOf if wildcard => {
                out = base.clone();
                if op == Op::AncestorOf {
                    out.retain(|&c| !m.children[c as usize].is_empty());
                }
            }
            Op::DescendantOf | Op::DescendantOrSelfOf => {
                for &c in base {
                    if out.is_empty() {
                        out = m.descendants(c);
                    } else {
                        out.extend(m.descendants(c));
                    }
                    if op == Op::DescendantOrSelfOf {
                        out.insert(c);
                    }
                }
            }
            Op::AncestorOf | Op::AncestorOrSelfOf => {
                for &c in base {
                    out.extend(m.ancestors(c));
                    if op == Op::AncestorOrSelfOf {
                        out.insert(c);
                    }
                }
            }
            Op::ChildOf | Op::ChildOrSelfOf => {
                for &c in base {
                    out.extend(m.children[c as usize].iter().copied());
                    if op == Op::ChildOrSelfOf {
                        out.insert(c);
                    }
                }
            }
            Op::ParentOf | Op::ParentOrSelfOf => {
                for &c in base {
                    out.extend(m.parents[c as usize].iter().copied());
                    if op == Op::ParentOrSelfOf {
                        out.insert(c);
                    }
                }
            }
            Op::Top => {
                for &c in base {
                    if !m.ancestors(c).iter().any(|a| base.contains(a)) {
                        out.insert(c);
                    }
                }
            }
            Op::Bottom => {
                for &c in base {
                    if !m.descendants(c).iter().any(|d| base.contains(d)) {
                        out.insert(c);
                    }
                }
            }
        }
        out
    }

    fn extras(&self) -> Result<&'m super::extras::Extras, EvalError> {
        self.m.extras.get().map(|x| &**x).ok_or_else(|| {
            EvalError::Invalid(
                "the descriptions, reference set members and identifiers of this edition are not loaded"
                    .into(),
            )
        })
    }

    /// The concepts with the alternate identifier `scheme#code`.
    fn alt_id(&self, scheme: &str, code: &str) -> Result<ConceptSet, EvalError> {
        let Some(sid) = super::extras::Extras::scheme(scheme) else {
            return Err(EvalError::Invalid(format!(
                "The alternate identifier scheme \"{scheme}\" is not known"
            )));
        };
        let x = self.extras()?;
        // `scheme#*` (an HTS extension, what the `mapped:<scheme>` filter
        // means): every concept with an identifier in the scheme.
        if code == "*" {
            return Ok(x
                .identifiers
                .iter()
                .filter(|i| i.active && i.scheme == sid)
                .filter_map(|i| self.m.idx_id(i.concept))
                .collect());
        }
        let out: ConceptSet = x
            .by_identifier(sid, code)
            .into_iter()
            .filter_map(|c| self.m.idx_id(c))
            .collect();
        if out.is_empty() {
            return Err(EvalError::Invalid(format!(
                "No concept has the alternate identifier {scheme}#{code}"
            )));
        }
        Ok(out)
    }

    /// The referenced concepts of the member rows of `refsets` that pass the
    /// member filters among `filters`.
    fn filtered_members(
        &mut self,
        refsets: &ConceptSet,
        filters: &[Filter],
    ) -> Result<ConceptSet, EvalError> {
        let m = self.m;
        let x = self.extras()?;
        // Expression values are evaluated once.
        let mut prepared: Vec<(&MemberFilter, Option<std::rc::Rc<ConceptSet>>)> = Vec::new();
        for f in filters {
            if let Filter::Member(list) = f {
                for mf in list {
                    let set = match &mf.value {
                        MemberValue::Expr(e) => Some(self.eval_rc(e)?),
                        _ => None,
                    };
                    prepared.push((mf, set));
                }
            }
        }
        let mut out = ConceptSet::default();
        let mut ids: Vec<u64> = refsets.iter().map(|&r| m.codes[r as usize]).collect();
        ids.sort_unstable();
        for rid in ids {
            let Some(rows) = x.members.get(&rid) else {
                continue;
            };
            'rows: for row in rows {
                for (mf, set) in &prepared {
                    if !member_matches(m, rid, row, mf, set.as_deref())? {
                        continue 'rows;
                    }
                }
                if let Some(c) = m.idx_id(row.referenced) {
                    out.insert(c);
                }
            }
        }
        Ok(out)
    }

    fn apply_filter(
        &mut self,
        mut set: ConceptSet,
        f: &Filter,
        focus: &Focus,
    ) -> Result<ConceptSet, EvalError> {
        let m = self.m;
        match f {
            Filter::Member(_) => {
                if !matches!(focus, Focus::MemberOf(_)) {
                    return Err(EvalError::Invalid(
                        "a member filter ({{ M … }}) applies to the members of a reference set (^)"
                            .into(),
                    ));
                }
            }
            Filter::Concept(list) => {
                for cf in list {
                    match cf {
                        ConceptFilter::Active(op, b) => {
                            set.retain(|&c| op.apply(m.active[c as usize] == *b))
                        }
                        ConceptFilter::DefinitionStatus(op, v) => {
                            set.retain(|&c| op.apply(v.contains(&m.primitive[c as usize])))
                        }
                        ConceptFilter::DefinitionStatusId(op, e) => {
                            let ids = self.eval_rc(e)?;
                            let p = m.idx(super::model::PRIMITIVE);
                            let d = m.idx("900000000000073002");
                            set.retain(|&c| {
                                let status = if m.primitive[c as usize] { p } else { d };
                                op.apply(status.is_some_and(|s| ids.contains(&s)))
                            })
                        }
                        ConceptFilter::Module(op, e) => {
                            let ids = self.eval_rc(e)?;
                            set.retain(|&c| {
                                op.apply(
                                    m.idx_id(m.module[c as usize])
                                        .is_some_and(|x| ids.contains(&x)),
                                )
                            })
                        }
                        ConceptFilter::EffectiveTime(op, v) => {
                            set.retain(|&c| op.holds(&m.effective[c as usize], v))
                        }
                    }
                }
            }
            Filter::Description(list) => {
                let Some(x) = m.descriptions.get() else {
                    // Without the descriptions only the terms the model
                    // holds can be searched.
                    set.retain(|&c| {
                        list.iter().all(|df| match df {
                            DescFilter::Term(op, terms) => op.apply(
                                [
                                    m.display[c as usize].as_deref(),
                                    m.first_term[c as usize].as_deref(),
                                ]
                                .into_iter()
                                .flatten()
                                .any(|t| terms.iter().any(|s| s.matches(t))),
                            ),
                            _ => false,
                        })
                    });
                    return Ok(set);
                };
                let mut sets: Vec<Option<std::rc::Rc<ConceptSet>>> = Vec::new();
                let mut dialect_sets: Vec<Vec<Option<std::rc::Rc<ConceptSet>>>> = Vec::new();
                for df in list {
                    sets.push(match df {
                        DescFilter::TypeId(_, e) | DescFilter::Module(_, e) => {
                            Some(self.eval_rc(e)?)
                        }
                        _ => None,
                    });
                    let mut ds = Vec::new();
                    if let DescFilter::Dialect(_, dl) = df {
                        for d in dl {
                            ds.push(match &d.refsets {
                                DialectRefsets::Expr(e) => Some(self.eval_rc(e)?),
                                DialectRefsets::Ids(_) => None,
                            });
                        }
                    }
                    dialect_sets.push(ds);
                }
                let with_inactive = list.iter().any(|d| matches!(d, DescFilter::Active(..)));
                let in_set = |set: &Option<std::rc::Rc<ConceptSet>>, id: u64| {
                    set.as_ref()
                        .is_some_and(|s| m.idx_id(id).is_some_and(|i| s.contains(&i)))
                };
                set.retain(|c| {
                    let Some(descs) = x.get(c) else {
                        return false;
                    };
                    descs.iter().any(|d| {
                        (with_inactive || d.active)
                            && list.iter().enumerate().all(|(i, df)| match df {
                                DescFilter::Term(op, terms) => {
                                    op.apply(terms.iter().any(|t| t.matches(&d.term)))
                                }
                                DescFilter::Language(op, codes) => op.apply(
                                    codes.iter().any(|l| l.eq_ignore_ascii_case(&d.language)),
                                ),
                                DescFilter::TypeId(op, _) => op.apply(in_set(&sets[i], d.type_id)),
                                DescFilter::Type(op, v) => op.apply(v.contains(&d.type_id)),
                                DescFilter::Module(op, _) => op.apply(in_set(&sets[i], d.module)),
                                DescFilter::EffectiveTime(op, v) => op.holds(&d.effective, v),
                                DescFilter::Active(op, b) => op.apply(d.active == *b),
                                DescFilter::Id(op, v) => op.apply(v.contains(&d.id)),
                                DescFilter::Dialect(op, dl) => {
                                    op.apply(dl.iter().enumerate().any(|(j, dialect)| {
                                        d.acceptability.iter().any(|(refset, acc)| {
                                            let refset_ok = match &dialect.refsets {
                                                DialectRefsets::Ids(ids) => ids.contains(refset),
                                                DialectRefsets::Expr(_) => {
                                                    in_set(&dialect_sets[i][j], *refset)
                                                }
                                            };
                                            refset_ok
                                                && dialect
                                                    .acceptability
                                                    .as_ref()
                                                    .is_none_or(|a| a.contains(acc))
                                        })
                                    }))
                                }
                            })
                    })
                });
            }
            Filter::History(h) => {
                const HISTORICAL_ASSOCIATION: &str = "900000000000522004";
                let x = self.extras()?;
                let refsets: Vec<u64> = match h {
                    History::Min => vec![900000000000527005],
                    History::Mod => vec![
                        900000000000527005,
                        900000000000528000,
                        900000000000526001,
                        1186924009,
                    ],
                    History::Max => match m.idx(HISTORICAL_ASSOCIATION) {
                        Some(root) => m
                            .descendants(root)
                            .iter()
                            .map(|&i| m.codes[i as usize])
                            .collect(),
                        None => vec![],
                    },
                    History::Refsets(e) => self
                        .eval_rc(e)?
                        .iter()
                        .map(|&i| m.codes[i as usize])
                        .collect(),
                };
                let mut added = Vec::new();
                for r in refsets {
                    for row in x.members.get(&r).into_iter().flatten() {
                        let Some(super::extras::FieldValue::Concept(t)) =
                            row.field("targetComponentId")
                        else {
                            continue;
                        };
                        if m.idx_id(*t).is_some_and(|t| set.contains(&t)) {
                            if let Some(src) = m.idx_id(row.referenced) {
                                added.push(src);
                            }
                        }
                    }
                }
                set.extend(added);
            }
        }
        Ok(set)
    }

    /// Whether the expression `v` satisfies `e`.
    pub fn expression_matches(&mut self, v: &Virtual, e: &Ecl) -> Result<bool, UnknownConcept> {
        self.memo.clear();
        self.matches(v, e)
    }

    fn matches(&mut self, v: &Virtual, e: &Ecl) -> Result<bool, UnknownConcept> {
        Ok(match e {
            Ecl::Sub { op, focus, filters } => {
                if !filters.is_empty() {
                    return Ok(false);
                }
                match (op, focus) {
                    (None, Focus::Wildcard) => true,
                    (None, Focus::Nested(x)) => self.matches(v, x)?,
                    (Some(Op::DescendantOf | Op::DescendantOrSelfOf), _) => {
                        let targets = match focus {
                            Focus::Wildcard => return Ok(true),
                            Focus::Concept(c) => {
                                let i =
                                    self.m.idx(c).ok_or_else(|| EvalError::Unknown(c.clone()))?;
                                std::rc::Rc::new([i].into_iter().collect())
                            }
                            Focus::Nested(x) => self.eval_rc(x)?,
                            Focus::MemberOf(_) | Focus::AltId { .. } => {
                                std::rc::Rc::new(self.focus_base(focus, &[])?)
                            }
                        };
                        v.foci.iter().any(|&f| {
                            targets.contains(&f)
                                || self.m.ancestors(f).iter().any(|a| targets.contains(a))
                        })
                    }
                    _ => false,
                }
            }
            Ecl::Refined(base, r) => {
                self.matches(v, base)? && self.refinement(&Subject::Virtual(v), r)?
            }
            Ecl::Dotted(..) => false,
            Ecl::And(items) => {
                for x in items {
                    if !self.matches(v, x)? {
                        return Ok(false);
                    }
                }
                true
            }
            Ecl::Or(items) => {
                for x in items {
                    if self.matches(v, x)? {
                        return Ok(true);
                    }
                }
                false
            }
            Ecl::Minus(a, b) => self.matches(v, a)? && !self.matches(v, b)?,
        })
    }

    fn groups_of(&self, s: &Subject) -> Vec<Vec<(u32, VValue)>> {
        match s {
            Subject::Concept(c) => concept_groups(self.m, *c),
            Subject::Virtual(v) => v.groups.clone(),
        }
    }

    /// `<<c : r` and `<c : r` without listing the descendants of `c`, when few
    /// concepts can satisfy `r`: each of them is tested for being one.
    /// `None` when it does not apply.
    fn refined_branch(
        &mut self,
        base: &Ecl,
        r: &Refinement,
    ) -> Result<Option<ConceptSet>, UnknownConcept> {
        /// Above this many, listing the descendants is cheaper.
        const FEW: usize = 2_000;
        let Ecl::Sub {
            op: Some(op @ (Op::DescendantOf | Op::DescendantOrSelfOf)),
            focus: Focus::Concept(c),
            filters,
        } = base
        else {
            return Ok(None);
        };
        if !filters.is_empty() {
            return Ok(None);
        }
        let m = self.m;
        let root = m.idx(c).ok_or_else(|| EvalError::Unknown(c.clone()))?;
        let Some(candidates) = self.candidates(r, FEW).filter(|s| s.len() <= FEW) else {
            return Ok(None);
        };
        let mut out = ConceptSet::default();
        for x in candidates {
            if (x != root || *op == Op::DescendantOrSelfOf)
                && m.subsumes(root, x)
                && self.refinement(&Subject::Concept(x), r)?
            {
                out.insert(x);
            }
        }
        Ok(Some(out))
    }

    /// Every concept with a relationship that can make it satisfy `r`, found
    /// from the values `r` asks for. `None` when `r` does not ask for one,
    /// when there are more than `limit` values (testing the base set is then
    /// cheaper) or when `r` names an unknown concept: whether that is an error
    /// depends on the base set, so the full test decides it.
    fn candidates(&mut self, r: &Refinement, limit: usize) -> Option<ConceptSet> {
        match r {
            Refinement::Attribute(a) => {
                let Comparison::Expression {
                    negated: false,
                    value,
                } = &a.comparison
                else {
                    return None;
                };
                if a.reverse || a.cardinality.is_some_and(|k| k.min == 0) {
                    return None;
                }
                let names = self.eval_rc(&a.name).ok()?;
                let values = self.eval_rc(value).ok()?;
                if values.len() > limit {
                    return None;
                }
                let m = self.m;
                Some(
                    values
                        .iter()
                        .flat_map(|&v| m.incoming(v))
                        .filter(|(_, ty)| names.contains(ty))
                        .map(|&(source, _)| source)
                        .collect(),
                )
            }
            Refinement::Group(card, inner) if card.is_none_or(|k| k.min > 0) => {
                self.candidates(inner, limit)
            }
            Refinement::Group(..) => None,
            Refinement::And(items) => {
                // An unknown concept in any item must reach the full test.
                let all: Vec<Option<ConceptSet>> =
                    items.iter().map(|x| self.candidates(x, limit)).collect();
                all.into_iter()
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .min_by_key(|s| s.len())
            }
            Refinement::Or(items) => {
                let mut out = ConceptSet::default();
                for x in items {
                    out.extend(self.candidates(x, limit)?);
                }
                Some(out)
            }
        }
    }

    /// `false` when no relationship of `c` can make it satisfy `r`: a cheap
    /// test that spares most of the base set the full one, which copies the
    /// concept's relationship groups.
    fn may_satisfy(&mut self, c: u32, r: &Refinement) -> Result<bool, UnknownConcept> {
        Ok(match r {
            Refinement::Attribute(a) => {
                let needs_one = a.cardinality.is_none_or(|k| k.min > 0) && !a.reverse;
                match &a.comparison {
                    Comparison::Expression {
                        negated: false,
                        value,
                    } if needs_one => {
                        let names = self.eval_rc(&a.name)?;
                        for rel in &self.m.rels[c as usize] {
                            // `value` is evaluated when it is first needed, as
                            // in the full test: it may name an unknown concept.
                            if let RelValue::Concept(v) = &rel.value
                                && names.contains(&rel.type_id)
                                && self.eval_rc(value)?.contains(v)
                            {
                                return Ok(true);
                            }
                        }
                        false
                    }
                    _ => true,
                }
            }
            Refinement::Group(card, inner) if card.is_none_or(|k| k.min > 0) => {
                self.may_satisfy(c, inner)?
            }
            Refinement::Group(..) => true,
            Refinement::And(items) => {
                for x in items {
                    if !self.may_satisfy(c, x)? {
                        return Ok(false);
                    }
                }
                true
            }
            Refinement::Or(items) => {
                for x in items {
                    if self.may_satisfy(c, x)? {
                        return Ok(true);
                    }
                }
                false
            }
        })
    }

    fn refinement(&mut self, s: &Subject, r: &Refinement) -> Result<bool, UnknownConcept> {
        let groups = self.groups_of(s);
        let all: Vec<&(u32, VValue)> = groups.iter().flatten().collect();
        // An attribute group (`{ … }`) matches within a relationship group of
        // a concept; its ungrouped relationships are in none.
        let real = match s {
            Subject::Concept(c) => role_groups(self.m, *c),
            Subject::Virtual(_) => groups.clone(),
        };
        self.refinement_in(s, r, &all, &real)
    }

    fn refinement_in(
        &mut self,
        s: &Subject,
        r: &Refinement,
        scope: &[&(u32, VValue)],
        groups: &[Vec<(u32, VValue)>],
    ) -> Result<bool, UnknownConcept> {
        Ok(match r {
            Refinement::Attribute(a) => self.attribute(s, a, scope)?,
            Refinement::Group(card, inner) => {
                let mut n = 0;
                for g in groups {
                    let scope: Vec<&(u32, VValue)> = g.iter().collect();
                    if self.refinement_in(s, inner, &scope, groups)? {
                        n += 1;
                    }
                }
                card.unwrap_or(Cardinality { min: 1, max: None }).allows(n)
            }
            Refinement::And(items) => {
                for x in items {
                    if !self.refinement_in(s, x, scope, groups)? {
                        return Ok(false);
                    }
                }
                true
            }
            Refinement::Or(items) => {
                for x in items {
                    if self.refinement_in(s, x, scope, groups)? {
                        return Ok(true);
                    }
                }
                false
            }
        })
    }

    fn attribute(
        &mut self,
        s: &Subject,
        a: &AttributeConstraint,
        scope: &[&(u32, VValue)],
    ) -> Result<bool, UnknownConcept> {
        let card = a.cardinality.unwrap_or(Cardinality { min: 1, max: None });
        let names = self.eval_rc(&a.name)?;
        if a.reverse {
            let Subject::Concept(c) = s else {
                return Ok(card.allows(0));
            };
            let Comparison::Expression { negated, value } = &a.comparison else {
                return Ok(false);
            };
            let sources = self.eval_rc(value)?;
            let n = self
                .m
                .incoming(*c)
                .iter()
                .filter(|(src, ty)| names.contains(ty) && (sources.contains(src) != *negated))
                .count();
            return Ok(card.allows(n as u32));
        }
        let mut n = 0u32;
        for (ty, val) in scope {
            if !names.contains(ty) {
                continue;
            }
            if self.value_matches(val, &a.comparison)? {
                n += 1;
            }
        }
        Ok(card.allows(n))
    }

    fn value_matches(&mut self, val: &VValue, cmp: &Comparison) -> Result<bool, UnknownConcept> {
        Ok(match (cmp, val) {
            (Comparison::Expression { negated, value }, VValue::Concept(c)) => {
                self.eval_rc(value)?.contains(c) != *negated
            }
            (Comparison::Expression { negated, value }, VValue::Expression(x)) => {
                self.matches(x, value)? != *negated
            }
            (Comparison::Number { op, value }, VValue::Concrete(c)) => match c.number() {
                Some(x) => match op {
                    NumOp::Eq => x == *value,
                    NumOp::Ne => x != *value,
                    NumOp::Lt => x < *value,
                    NumOp::Le => x <= *value,
                    NumOp::Gt => x > *value,
                    NumOp::Ge => x >= *value,
                },
                None => false,
            },
            (Comparison::String { negated, terms }, VValue::Concrete(Concrete::String(s))) => {
                terms.iter().any(|t| t.matches(s)) != *negated
            }
            (Comparison::Boolean { negated, value }, VValue::Concrete(Concrete::Boolean(b))) => {
                (b == value) != *negated
            }
            _ => false,
        })
    }
}

/// Whether a member row of reference set `refset` passes a member filter;
/// `set` is the value's concepts for an expression value.
fn member_matches(
    m: &SnomedModel,
    refset: u64,
    row: &super::extras::Member,
    f: &MemberFilter,
    set: Option<&ConceptSet>,
) -> Result<bool, EvalError> {
    use super::extras::FieldValue;
    let in_set = |id: u64| set.is_some_and(|s| m.idx_id(id).is_some_and(|i| s.contains(&i)));
    let field = f.field.to_ascii_lowercase();
    Ok(match (field.as_str(), &f.value) {
        // Only active rows are kept.
        ("active", MemberValue::Bool(b)) => (f.op == CmpOp::Eq) == *b,
        ("effectivetime", MemberValue::Time(v)) => f.op.holds(&row.effective, v),
        ("moduleid", MemberValue::Expr(_)) => f.op.apply(in_set(row.module)),
        _ => {
            let Some(value) = row.field(&f.field) else {
                return Err(EvalError::Invalid(format!(
                    "Reference set {refset} has no field named {}",
                    f.field
                )));
            };
            match (&f.value, value) {
                (MemberValue::Expr(_), FieldValue::Concept(c)) => f.op.apply(in_set(*c)),
                (MemberValue::Strings(terms), FieldValue::String(s)) => {
                    if terms.iter().any(|t| t.wild || t.regex.is_some()) {
                        return Err(EvalError::Invalid(
                            "wild: and regex: search terms are not supported in member filters"
                                .into(),
                        ));
                    }
                    let values: Vec<&str> = terms.iter().map(|t| t.text.as_str()).collect();
                    f.op.holds(&&**s, &values)
                }
                (MemberValue::Strings(terms), FieldValue::Integer(n)) => {
                    let values: Vec<String> = terms.iter().map(|t| t.text.clone()).collect();
                    f.op.holds(&n.to_string(), &values)
                }
                (MemberValue::Number(v), FieldValue::Integer(n)) => f.op.holds(&(*n as f64), &[*v]),
                (MemberValue::Bool(b), FieldValue::String(s)) => {
                    let x = &**s == "1" || s.eq_ignore_ascii_case("true");
                    (f.op == CmpOp::Eq) == (x == *b)
                }
                (MemberValue::Bool(b), FieldValue::Integer(n)) => {
                    (f.op == CmpOp::Eq) == ((*n == 1) == *b)
                }
                _ => {
                    return Err(EvalError::Invalid(format!(
                        "The member filter on {} does not match the type of the reference set field",
                        f.field
                    )));
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `f` on a 2 MiB stack, the size of the runtime's threads: a stack
    /// overflow aborts the test binary.
    fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(f)
            .unwrap()
            .join()
            .expect("no stack overflow")
    }

    /// Deep brackets are refused, not recursed into until the stack
    /// overflows (which aborted the process), in every recursive rule:
    /// grouped constraints, `^`, refinement groups, bracketed refinements,
    /// attribute values and filters.
    #[test]
    fn deep_nesting_is_refused_without_overflowing() {
        let n = 10_000;
        let inputs = [
            format!("{}404684003{}", "(".repeat(n), ")".repeat(n)),
            format!("{}404684003{}", "^ (".repeat(n), ")".repeat(n)),
            format!(
                "< 404684003 : {}363698007 = 404684003{}",
                "{ ".repeat(n),
                " }".repeat(n)
            ),
            format!(
                "< 404684003 : {}363698007 = 404684003{}",
                "(".repeat(n),
                ")".repeat(n)
            ),
            format!(
                "< 404684003 : {}404684003{}",
                "363698007 = (< 404684003 : ".repeat(n / 4),
                ")".repeat(n / 4)
            ),
            format!(
                "{}404684003{}",
                "< 404684003 {{ C moduleId = (".repeat(n / 4),
                ") }}".repeat(n / 4)
            ),
            // Unbalanced: what a fuzzer sends.
            "(".repeat(60_000),
        ];
        for input in inputs {
            let shown = input[..40.min(input.len())].to_string();
            let e = on_small_stack(move || parse(&input).unwrap_err());
            assert!(
                e.0.contains("nesting is deeper") || e.0.contains("maximum length"),
                "{shown}…: {e:?}"
            );
        }
        // The limit itself parses.
        let k = crate::ecl::parser::MAX_NESTING_DEPTH - 1;
        let at = format!("{}404684003{}", "(".repeat(k), ")".repeat(k));
        assert!(on_small_stack(move || parse(&at).is_ok()));
    }

    /// Nested brackets near the limit are parsed in bounded time: the
    /// refinement rules backtrack, which must not compound per level.
    #[test]
    fn nesting_near_the_limit_parses_quickly() {
        let k = MAX_DEPTH / 2 - 1;
        let inputs = [
            format!(
                "< 404684003 : {}363698007 = 404684003{}",
                "(".repeat(k),
                ")".repeat(k)
            ),
            format!("< 404684003 : {}x", "(".repeat(k)),
            format!(
                "< 404684003 : {}404684003{}",
                "363698007 = (< 404684003 : ".repeat(k / 2),
                ")".repeat(k / 2)
            ),
            format!(
                "< 404684003 : {}404684003",
                "363698007 = (< 404684003 : (".repeat(k / 3)
            ),
        ];
        for input in inputs {
            let started = std::time::Instant::now();
            let _ = on_small_stack(move || parse(&input).is_ok());
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "{:?}",
                started.elapsed()
            );
        }
    }

    /// A chain longer than the SQL subset accepts is refused; one at the
    /// limit becomes a chain the SQL evaluators walk in a loop.
    #[test]
    fn long_chains_are_bounded() {
        let max = crate::ecl::parser::MAX_FOCUS_CONCEPTS;
        let chain = |n: usize| vec!["<< 404684003"; n].join(" OR ");
        let e = parse(&chain(max + 1)).unwrap_err();
        assert!(e.0.contains("more than the maximum"), "{e:?}");
        let stars = vec!["*"; max + 1].join(" OR ");
        assert!(parse(&stars).is_err());
        let ok = chain(max);
        let simple = on_small_stack(move || {
            let e = parse(&ok).expect("a chain at the limit parses");
            crate::ecl::or_operands(&e.to_simple().expect("in the SQL subset")).len()
        });
        assert_eq!(simple, max);
    }

    #[test]
    fn parses_the_operators_and_refinements() {
        for t in [
            "<<! 10200004",
            ">>! 10200004",
            "< 64572001 : 363698007 = << 10200004",
            "< 64572001 : { 363698007 = << 10200004, 116676008 = 20946005 }",
            "< 64572001 : [1..1] { [1..1] 363698007 = << 10200004 }",
            "< 64572001 . 363698007",
            "<< 10200004 |Liver structure (body structure)|",
            "((((<< 10200004))))",
            "^ 900000000000526001",
            "< 373873005 : 1142135004 >= #5",
            "< 404684003 : R 363698007 = *",
            "<< 64572001 {{ C definitionStatus = primitive }}",
        ] {
            parse(t).unwrap_or_else(|e| panic!("{t}: {e}"));
        }
    }

    #[test]
    fn rejects_mixed_operators_and_bad_syntax() {
        for t in [
            "<< 128045006 OR << 10200004 AND << 64572001",
            "<<",
            "<< 10200004 <<",
            "<< abc",
            "<< 1234567 MINUS << 2345678 MINUS << 3456789",
        ] {
            assert!(parse(t).is_err(), "{t}");
        }
    }

    #[test]
    fn simple_constraints_go_to_sql() {
        assert!(
            parse("<< 1234567 OR < 2345678")
                .unwrap()
                .to_simple()
                .is_some()
        );
        assert!(parse("<! 1234567").unwrap().to_simple().is_none());
        assert!(
            parse("< 1234567 : 2345678 = *")
                .unwrap()
                .to_simple()
                .is_none()
        );
    }

    /// Refinements are answered through shortcuts (`candidates`,
    /// `refined_branch`, `may_satisfy`). Over a few thousand random refinements
    /// of a random edition they must select exactly the concepts that the plain
    /// test of every concept of the base selects.
    #[test]
    fn shortcuts_select_what_testing_every_concept_selects() {
        use crate::snomed::model::ModelRows;
        const ROOT: &str = "138875005";
        const IS_A: &str = "116680003";
        const N: u64 = 70;
        const ATTRIBUTES: [u64; 3] = [3, 4, 5];

        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut below = |n: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % n
        };
        let id = |n: u64| (1_000_000 + n).to_string();
        let mut concepts = vec![(ROOT.to_string(), true, true, None, None)];
        concepts.push((IS_A.to_string(), true, true, None, None));
        let mut relationships = Vec::new();
        for n in 0..N {
            concepts.push((id(n), true, below(3) == 0, Some(format!("c{n}")), None));
            let parent = if n == 0 {
                ROOT.to_string()
            } else {
                id(below(n))
            };
            relationships.push((id(n), 0, IS_A.to_string(), parent, false));
            for _ in 0..below(5) {
                relationships.push((
                    id(n),
                    below(3) as i32,
                    id(ATTRIBUTES[below(3) as usize]),
                    id(below(N)),
                    false,
                ));
            }
        }
        let model = SnomedModel::build(ModelRows {
            concepts,
            relationships,
            refset_members: vec![],
            concept_meta: vec![],
            mrcm: vec![],
        });

        let sub = |below: &mut dyn FnMut(u64) -> u64| -> String {
            let op = ["", "<", "<<", "<!", ">", ">>"][below(6) as usize];
            format!("{op} {}", id(below(N)))
        };
        let attribute = |below: &mut dyn FnMut(u64) -> u64| -> String {
            let card = ["", "", "", "[0..0] ", "[1..1] ", "[0..1] ", "[2..*] "][below(7) as usize];
            let reverse = if below(6) == 0 { "R " } else { "" };
            let name = match below(4) {
                0 => "*".to_string(),
                _ => id(ATTRIBUTES[below(3) as usize]),
            };
            let cmp = if below(5) == 0 { "!=" } else { "=" };
            let value = if below(4) == 0 {
                "*".to_string()
            } else {
                sub(below)
            };
            format!("{card}{reverse}{name} {cmp} {value}")
        };
        let mut selected = 0;
        for _ in 0..4000 {
            let (a, b) = (attribute(&mut below), attribute(&mut below));
            let refinement = match below(6) {
                0 | 1 => a,
                2 => format!("{a}, {b}"),
                3 => format!("{a} OR {b}"),
                4 => format!("{{ {a}, {b} }}"),
                _ => format!("[0..1] {{ {a} }}, {b}"),
            };
            let base = match below(3) {
                0 => "*".to_string(),
                _ => format!("<< {}", id(below(12))),
            };
            let text = format!("{base} : {refinement}");
            let Ok(ecl) = parse(&text) else {
                panic!("{text}");
            };
            let Ecl::Refined(b, r) = &ecl else {
                panic!("{text}");
            };
            let mut plain = Evaluator::new(&model);
            let all = plain.eval(b).unwrap();
            let mut want: Vec<u32> = all
                .iter()
                .copied()
                .filter(|&c| plain.refinement(&Subject::Concept(c), r).unwrap())
                .collect();
            let mut got: Vec<u32> = Evaluator::new(&model)
                .eval(&ecl)
                .unwrap()
                .iter()
                .copied()
                .collect();
            want.sort_unstable();
            got.sort_unstable();
            assert_eq!(got, want, "{text}");
            selected += got.len();
        }
        assert!(selected > 1000, "the refinements select something");
    }

    /// A small edition with descriptions and LOINC identifiers.
    fn extras_model() -> SnomedModel {
        use crate::snomed::model::ModelRows;
        let concept = |c: &str| (c.to_string(), true, true, Some(format!("c{c}")), None);
        let isa = |s: &str, p: &str| {
            (
                s.to_string(),
                0,
                "116680003".to_string(),
                p.to_string(),
                false,
            )
        };
        let m = SnomedModel::build(ModelRows {
            concepts: [
                "138875005",
                "116680003",
                "1000001",
                "1000002",
                "1000003",
                "1000004",
            ]
            .into_iter()
            .map(concept)
            .collect(),
            relationships: vec![
                isa("1000001", "138875005"),
                isa("1000002", "1000001"),
                isa("1000003", "1000002"),
                isa("1000004", "1000001"),
            ],
            ..ModelRows::default()
        });
        let d = |id: &str, c: &str, term: &str| {
            (
                super::super::extras::DESCRIPTION.to_string(),
                format!("{id}\t{c}\ten\t900000000000013009\t1\t20250101\t1\t\t{term}"),
            )
        };
        let _ = m.descriptions.set(std::sync::Arc::new(
            super::super::extras::build_descriptions(
                &m,
                vec![
                    d("11", "1000002", "Liver hematoma"),
                    d("12", "1000003", "hematoma of the liver"),
                    d("13", "1000004", "Something else"),
                ],
            ),
        ));
        let _ = m
            .extras
            .set(std::sync::Arc::new(super::super::extras::Extras::build(
                vec![(
                    super::super::extras::IDENTIFIER.to_string(),
                    "30051010000102\t2823-3\t1000004\t1\t20250101\t1".to_string(),
                )],
            )));
        m
    }

    fn run(m: &SnomedModel, ecl: &str) -> Vec<u64> {
        let e = parse(ecl).unwrap_or_else(|err| panic!("{ecl}: {err}"));
        let mut out: Vec<u64> = Evaluator::new(m)
            .eval(&e)
            .unwrap_or_else(|_| panic!("{ecl}"))
            .iter()
            .map(|&i| m.codes[i as usize])
            .collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn leaves_below_a_concept() {
        let m = extras_model();
        assert_eq!(
            run(&m, "< 1000001 MINUS > (< 1000001)"),
            vec![1000003, 1000004]
        );
    }

    #[test]
    fn regex_search_terms_match_the_whole_term_case_sensitively() {
        let m = extras_model();
        assert_eq!(
            run(
                &m,
                "* {{ D term = regex:\".*[Hh]ematoma.*\", language = en }}"
            ),
            vec![1000002, 1000003]
        );
        assert_eq!(
            run(&m, "* {{ D term = regex:\"hematoma\" }}"),
            Vec::<u64>::new()
        );
        assert!(parse("* {{ D term = regex:\"(\" }}").is_err());
    }

    #[test]
    fn alternate_identifiers_by_code_and_by_scheme() {
        let m = extras_model();
        assert_eq!(run(&m, "LOINC#2823-3"), vec![1000004]);
        assert_eq!(run(&m, "30051010000102#*"), vec![1000004]);
        assert_eq!(
            run(&m, "< 1000001 MINUS 30051010000102#*"),
            vec![1000002, 1000003]
        );
    }
}
