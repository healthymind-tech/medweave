//! CQL source text: decoding it from `Library.content`, a small lexer for
//! syntax highlighting, and the outline (declarations and `define` line
//! ranges) read from the token stream.
//!
//! The outline is what the Library page shows when no ELM is available, and
//! what places a `define` in the source when the ELM carries no locators
//! (the engine compiles without them).

use base64::Engine as _;
use serde::Serialize;
use serde_json::Value;

/// `Library.content[].contentType` of CQL source.
pub(crate) const CQL_TYPE: &str = "text/cql";
/// `Library.content[].contentType` of ELM serialized as JSON.
pub(crate) const ELM_JSON_TYPE: &str = "application/elm+json";

/// The largest attachment decoded (base64 text length): a guard against a
/// pathological resource, far above any published library.
const MAX_ATTACHMENT_B64: usize = 24 * 1024 * 1024;

/// Whether `library` has an attachment of `content_type` (parameters such
/// as `; charset=utf-8` ignored), decodable or not.
pub(crate) fn has_attachment(library: &Value, content_type: &str) -> bool {
    attachments(library).any(|(ct, _)| ct.eq_ignore_ascii_case(content_type))
}

fn attachments(library: &Value) -> impl Iterator<Item = (&str, &Value)> {
    library
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let ct = c.get("contentType")?.as_str()?;
            Some((ct.split(';').next().unwrap_or("").trim(), c))
        })
}

/// The first attachment of `content_type` decoded as UTF-8 text (a leading
/// byte-order mark dropped). `None` when absent, not inline, or undecodable.
pub(crate) fn attachment_text(library: &Value, content_type: &str) -> Option<String> {
    attachments(library).find_map(|(ct, c)| {
        if !ct.eq_ignore_ascii_case(content_type) {
            return None;
        }
        let data = c.get("data")?.as_str()?;
        if data.len() > MAX_ATTACHMENT_B64 {
            return None;
        }
        let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .ok()?;
        let text = String::from_utf8(bytes).ok()?;
        Some(
            text.strip_prefix('\u{feff}')
                .map(str::to_string)
                .unwrap_or(text),
        )
    })
}

// ---------------------------------------------------------------- lexer

/// Token classes of the highlighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    Comment,
    Str,
    QuotedIdent,
    Number,
    Keyword,
    Type,
    Ident,
    Operator,
    Punct,
    Space,
}

/// One token: its class, text and the 1-based line it starts on.
#[derive(Clone, Debug)]
pub(crate) struct Token<'a> {
    pub(crate) kind: Tok,
    pub(crate) text: &'a str,
    pub(crate) line: u32,
}

const KEYWORDS: &[&str] = &[
    "after",
    "all",
    "and",
    "as",
    "asc",
    "ascending",
    "before",
    "between",
    "by",
    "called",
    "case",
    "cast",
    "code",
    "codesystem",
    "codesystems",
    "collapse",
    "concept",
    "contains",
    "context",
    "day",
    "days",
    "default",
    "define",
    "desc",
    "descending",
    "difference",
    "display",
    "distinct",
    "div",
    "duration",
    "during",
    "else",
    "end",
    "ends",
    "except",
    "exists",
    "expand",
    "false",
    "flatten",
    "fluent",
    "from",
    "function",
    "hour",
    "hours",
    "if",
    "implies",
    "in",
    "include",
    "includes",
    "included",
    "intersect",
    "is",
    "less",
    "let",
    "library",
    "maximum",
    "meets",
    "millisecond",
    "milliseconds",
    "minimum",
    "minute",
    "minutes",
    "mod",
    "month",
    "months",
    "more",
    "not",
    "null",
    "occurs",
    "of",
    "on",
    "or",
    "overlaps",
    "parameter",
    "point",
    "predecessor",
    "private",
    "properly",
    "public",
    "return",
    "returns",
    "same",
    "second",
    "seconds",
    "singleton",
    "sort",
    "start",
    "starts",
    "successor",
    "such",
    "than",
    "that",
    "then",
    "to",
    "true",
    "union",
    "using",
    "valueset",
    "version",
    "week",
    "weeks",
    "when",
    "where",
    "width",
    "with",
    "within",
    "without",
    "xor",
    "year",
    "years",
];

const TYPES: &[&str] = &[
    "Any", "Boolean", "Choice", "Code", "Concept", "Date", "DateTime", "Decimal", "Integer",
    "Interval", "List", "Long", "Quantity", "Ratio", "String", "Time", "Tuple", "ValueSet",
];

/// Splits CQL text into tokens. Never fails: an unterminated string or
/// comment runs to the end of the text.
pub(crate) fn lex(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1u32;
    while i < bytes.len() {
        let start = i;
        let c = bytes[i];
        let kind = if c.is_ascii_whitespace() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            Tok::Space
        } else if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            Tok::Comment
        } else if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            Tok::Comment
        } else if c == b'\'' || c == b'"' || c == b'`' {
            i += 1;
            while i < bytes.len() && bytes[i] != c {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            if c == b'\'' {
                Tok::Str
            } else {
                Tok::QuotedIdent
            }
        } else if c == b'@' {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || matches!(bytes[i], b'-' | b':' | b'.' | b'+'))
            {
                i += 1;
            }
            Tok::Number
        } else if c.is_ascii_digit() {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if bytes.get(i) == Some(&b'L') {
                i += 1;
            }
            Tok::Number
        } else if c.is_ascii_alphabetic() || c == b'_' || c >= 0x80 {
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] >= 0x80)
            {
                i += 1;
            }
            let word = &text[start..i];
            if KEYWORDS.contains(&word) {
                Tok::Keyword
            } else if TYPES.contains(&word) {
                Tok::Type
            } else {
                Tok::Ident
            }
        } else if b"=<>!~+-*/^&|".contains(&c) {
            i += 1;
            Tok::Operator
        } else {
            // One whole UTF-8 character.
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            Tok::Punct
        };
        // Multi-byte identifiers are consumed byte-wise above; never split
        // a character.
        while i < bytes.len() && !text.is_char_boundary(i) {
            i += 1;
        }
        let piece = &text[start..i];
        out.push(Token {
            kind,
            text: piece,
            line,
        });
        line += piece.bytes().filter(|b| *b == b'\n').count() as u32;
    }
    out
}

// ---------------------------------------------------------------- highlight

/// One highlighted span; `class` is empty for plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) class: &'static str,
    pub(crate) text: String,
}

/// One source line, 1-based.
#[derive(Clone, Debug)]
pub(crate) struct SourceLine {
    pub(crate) number: u32,
    pub(crate) spans: Vec<Span>,
}

fn class_of(kind: Tok) -> &'static str {
    match kind {
        Tok::Comment => "ds-cql-c",
        Tok::Str => "ds-cql-s",
        Tok::QuotedIdent => "ds-cql-q",
        Tok::Number => "ds-cql-n",
        Tok::Keyword => "ds-cql-k",
        Tok::Type => "ds-cql-t",
        Tok::Operator => "ds-cql-o",
        Tok::Ident | Tok::Punct | Tok::Space => "",
    }
}

/// The source split into lines of classed spans (tabs expanded to two
/// spaces). Adjacent spans of one class are merged.
pub(crate) fn highlight(text: &str) -> Vec<SourceLine> {
    let mut lines = vec![SourceLine {
        number: 1,
        spans: Vec::new(),
    }];
    for token in lex(text) {
        let class = class_of(token.kind);
        for (n, piece) in token.text.split('\n').enumerate() {
            if n > 0 {
                let number = lines.len() as u32 + 1;
                lines.push(SourceLine {
                    number,
                    spans: Vec::new(),
                });
            }
            let piece = piece.trim_end_matches('\r').replace('\t', "  ");
            if piece.is_empty() {
                continue;
            }
            let spans = &mut lines.last_mut().expect("never empty").spans;
            match spans.last_mut() {
                Some(last) if last.class == class => last.text.push_str(&piece),
                _ => spans.push(Span { class, text: piece }),
            }
        }
    }
    // A final newline ends the last line; it does not open another.
    if lines.len() > 1 && lines.last().is_some_and(|l| l.spans.is_empty()) && text.ends_with('\n') {
        lines.pop();
    }
    lines
}

// ---------------------------------------------------------------- outline

/// `include Name version 'v' called Alias`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct IncludeDecl {
    pub(crate) name: String,
    pub(crate) version: Option<String>,
    pub(crate) alias: Option<String>,
}

/// `using FHIR version '4.0.1'`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct UsingDecl {
    pub(crate) model: String,
    pub(crate) version: Option<String>,
}

/// `codesystem "Name": 'url' version 'v'`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CodeSystemDecl {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) version: Option<String>,
}

/// `valueset "Name": 'url' version 'v'`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ValueSetDecl {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) version: Option<String>,
}

/// `code "Name": 'code' from "System" display 'text'`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CodeDecl {
    pub(crate) name: String,
    pub(crate) code: String,
    pub(crate) system_name: String,
    /// The system's URL when `system_name` is a codesystem of this library.
    pub(crate) system_url: Option<String>,
    pub(crate) display: Option<String>,
}

/// `parameter "Name" Type default expr`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct ParameterDecl {
    pub(crate) name: String,
    pub(crate) type_text: Option<String>,
    pub(crate) default_text: Option<String>,
}

/// Where a `define` (statement or function) sits in the source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DefineRange {
    pub(crate) name: String,
    pub(crate) function: bool,
    pub(crate) start: u32,
    pub(crate) end: u32,
}

/// What a CQL library declares, read from its source.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Outline {
    pub(crate) library: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) usings: Vec<UsingDecl>,
    pub(crate) includes: Vec<IncludeDecl>,
    pub(crate) codesystems: Vec<CodeSystemDecl>,
    pub(crate) valuesets: Vec<ValueSetDecl>,
    pub(crate) codes: Vec<CodeDecl>,
    pub(crate) parameters: Vec<ParameterDecl>,
    pub(crate) contexts: Vec<String>,
    pub(crate) defines: Vec<DefineRange>,
}

impl Outline {
    /// The source range of the `define` called `name` (the first one, for
    /// an overloaded function).
    pub(crate) fn define(&self, name: &str) -> Option<&DefineRange> {
        self.defines.iter().find(|d| d.name == name)
    }
}

/// The text of a string or quoted identifier without its quotes, escapes
/// resolved; any other token's text as is.
pub(crate) fn unquote(token: &str) -> String {
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if !matches!(first, '\'' | '"' | '`') {
        return token.to_string();
    }
    let inner = token[first.len_utf8()..]
        .strip_suffix(first)
        .unwrap_or(&token[first.len_utf8()..]);
    let mut out = String::with_capacity(inner.len());
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

const DECL_KEYWORDS: &[&str] = &[
    "library",
    "using",
    "include",
    "codesystem",
    "valueset",
    "code",
    "concept",
    "parameter",
    "context",
    "define",
];

fn is_name(t: &Token<'_>) -> bool {
    matches!(t.kind, Tok::QuotedIdent | Tok::Ident | Tok::Type)
}

/// Reads the declarations and `define` ranges from CQL source.
pub(crate) fn outline(text: &str) -> Outline {
    let tokens = lex(text);
    let sig: Vec<&Token<'_>> = tokens
        .iter()
        .filter(|t| !matches!(t.kind, Tok::Space | Tok::Comment))
        .collect();
    // Statement starts: a declaration keyword (optionally behind an access
    // modifier) that is the first significant token on its line, and — for
    // the words that are also element names (`code:` in a tuple) — followed
    // by a name.
    let mut starts = Vec::new();
    let mut last_line = 0u32;
    for (i, t) in sig.iter().enumerate() {
        let first_on_line = t.line != last_line;
        last_line = t.line;
        if !first_on_line || t.kind != Tok::Keyword {
            continue;
        }
        let (kw_index, kw) = if matches!(t.text, "public" | "private") {
            match sig.get(i + 1) {
                Some(n) if DECL_KEYWORDS.contains(&n.text) && n.kind == Tok::Keyword => {
                    (i + 1, n.text)
                }
                _ => continue,
            }
        } else if DECL_KEYWORDS.contains(&t.text) {
            (i, t.text)
        } else {
            continue;
        };
        if i > 0 && sig[i - 1].text == "." {
            continue;
        }
        if matches!(
            kw,
            "code" | "concept" | "valueset" | "codesystem" | "parameter"
        ) && !sig.get(kw_index + 1).is_some_and(|n| is_name(n))
        {
            continue;
        }
        starts.push((i, kw_index));
    }
    let mut out = Outline::default();
    for (n, &(start, kw_index)) in starts.iter().enumerate() {
        let end = starts.get(n + 1).map_or(sig.len(), |s| s.0);
        let stmt = &sig[kw_index..end];
        let start_line = sig[start].line;
        let end_line =
            sig[end - 1].line + sig[end - 1].text.bytes().filter(|b| *b == b'\n').count() as u32;
        statement(stmt, start_line, end_line, &mut out);
    }
    for code in &mut out.codes {
        code.system_url = out
            .codesystems
            .iter()
            .find(|cs| cs.name == code.system_name)
            .map(|cs| cs.url.clone());
    }
    out
}

/// The value of the string after `keyword` in `stmt`, if any.
fn after(stmt: &[&Token<'_>], keyword: &str) -> Option<String> {
    let i = stmt
        .iter()
        .position(|t| t.kind == Tok::Keyword && t.text == keyword)?;
    stmt.get(i + 1)
        .filter(|t| matches!(t.kind, Tok::Str | Tok::QuotedIdent | Tok::Ident | Tok::Type))
        .map(|t| unquote(t.text))
}

/// A possibly qualified name starting at `stmt[i]` (`Lib."Name"`): its text
/// and the index after it.
fn qualified(stmt: &[&Token<'_>], mut i: usize) -> (String, usize) {
    let mut parts = Vec::new();
    while let Some(t) = stmt.get(i) {
        if !is_name(t) {
            break;
        }
        parts.push(unquote(t.text));
        i += 1;
        if stmt.get(i).is_some_and(|t| t.text == ".") {
            i += 1;
        } else {
            break;
        }
    }
    (parts.join("."), i)
}

fn joined(tokens: &[&Token<'_>]) -> Option<String> {
    let mut s = String::new();
    for t in tokens {
        let needs_space = !s.is_empty()
            && !matches!(t.text, "," | ")" | ">" | "]" | ".")
            && !(matches!(t.text, "[" | "(") && s.ends_with(|c: char| c.is_alphanumeric()))
            && !s.ends_with(['(', '<', '[', '.']);
        if needs_space {
            s.push(' ');
        }
        s.push_str(t.text);
    }
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// A type specifier's tokens without the spaces `joined` puts around
/// `<`/`>` (`Interval<DateTime>`).
fn type_joined(tokens: &[&Token<'_>]) -> Option<String> {
    let mut s = String::new();
    for t in tokens {
        let word = t
            .text
            .starts_with(|c: char| c.is_alphanumeric() || c == '"');
        if s.ends_with(',') || (word && s.ends_with(|c: char| c.is_alphanumeric() || c == '"')) {
            s.push(' ');
        }
        s.push_str(t.text);
    }
    (!s.is_empty()).then_some(s)
}

fn statement(stmt: &[&Token<'_>], start: u32, end: u32, out: &mut Outline) {
    let Some(kw) = stmt.first() else {
        return;
    };
    let name_at = |i: usize| stmt.get(i).filter(|t| is_name(t)).map(|t| unquote(t.text));
    match kw.text {
        "library" => {
            out.library = Some(qualified(stmt, 1).0).filter(|s| !s.is_empty());
            out.version = after(stmt, "version");
        }
        "using" => {
            if let Some(model) = name_at(1) {
                out.usings.push(UsingDecl {
                    model,
                    version: after(stmt, "version"),
                });
            }
        }
        "include" => {
            let (name, _) = qualified(stmt, 1);
            if !name.is_empty() {
                out.includes.push(IncludeDecl {
                    name,
                    version: after(stmt, "version"),
                    alias: after(stmt, "called"),
                });
            }
        }
        "codesystem" => {
            if let (Some(name), Some(url)) = (
                name_at(1),
                stmt.iter()
                    .find(|t| t.kind == Tok::Str)
                    .map(|t| unquote(t.text)),
            ) {
                out.codesystems.push(CodeSystemDecl {
                    name,
                    url,
                    version: after(stmt, "version"),
                });
            }
        }
        "valueset" => {
            if let (Some(name), Some(url)) = (
                name_at(1),
                stmt.iter()
                    .find(|t| t.kind == Tok::Str)
                    .map(|t| unquote(t.text)),
            ) {
                out.valuesets.push(ValueSetDecl {
                    name,
                    url,
                    version: after(stmt, "version"),
                });
            }
        }
        "code" => {
            let Some(name) = name_at(1) else { return };
            let code = stmt
                .iter()
                .find(|t| t.kind == Tok::Str)
                .map(|t| unquote(t.text))
                .unwrap_or_default();
            let system_name = stmt
                .iter()
                .position(|t| t.kind == Tok::Keyword && t.text == "from")
                .map(|i| {
                    // `from Lib."System"`: the last part names the system.
                    let (q, _) = qualified(stmt, i + 1);
                    q.rsplit('.').next().unwrap_or_default().to_string()
                })
                .unwrap_or_default();
            out.codes.push(CodeDecl {
                name,
                code,
                system_name,
                system_url: None,
                display: after(stmt, "display"),
            });
        }
        "parameter" => {
            let Some(name) = name_at(1) else { return };
            let default_at = stmt
                .iter()
                .position(|t| t.kind == Tok::Keyword && t.text == "default");
            let type_end = default_at.unwrap_or(stmt.len());
            out.parameters.push(ParameterDecl {
                name,
                type_text: type_joined(&stmt[2.min(type_end)..type_end]),
                default_text: default_at
                    .and_then(|i| joined(&stmt[i + 1..]))
                    .map(|s| truncate(&s, 160)),
            });
        }
        "context" => {
            if let Some(c) = name_at(1) {
                out.contexts.push(c);
            }
        }
        "define" => {
            let mut i = 1;
            let mut function = false;
            while let Some(t) = stmt.get(i) {
                match t.text {
                    "public" | "private" | "fluent" => i += 1,
                    "function" => {
                        function = true;
                        i += 1;
                    }
                    _ => break,
                }
            }
            if let Some(name) = name_at(i) {
                out.defines.push(DefineRange {
                    name,
                    function,
                    start,
                    end,
                });
            }
        }
        _ => {}
    }
}

/// `s` cut to at most `max` characters, an ellipsis marking the cut.
pub(crate) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXM124: &str = include_str!("../../tests/fixtures/cql/exm124.cql");
    const WHO_BCG: &str = include_str!("../../tests/fixtures/cql/who-bcg.cql");

    #[test]
    fn outline_reads_every_declaration_kind() {
        let o = outline(EXM124);
        assert_eq!(o.library.as_deref(), Some("EXM124"));
        assert_eq!(o.version.as_deref(), Some("9.0.000"));
        assert_eq!(
            o.usings,
            vec![UsingDecl {
                model: "FHIR".into(),
                version: Some("4.0.1".into())
            }]
        );
        assert_eq!(o.includes.len(), 5);
        assert_eq!(
            o.includes[3],
            IncludeDecl {
                name: "MATGlobalCommonFunctions".into(),
                version: Some("5.0.000".into()),
                alias: Some("Global".into()),
            }
        );
        assert_eq!(o.valuesets.len(), 3);
        assert_eq!(o.valuesets[1].name, "Pap Test");
        assert!(o.valuesets[1].url.ends_with("108.12.1017"));
        assert_eq!(o.codes.len(), 1);
        assert_eq!(o.codes[0].code, "37687000");
        assert_eq!(
            o.codes[0].system_url.as_deref(),
            Some("http://snomed.info/sct")
        );
        assert_eq!(o.parameters[0].name, "Measurement Period");
        assert_eq!(
            o.parameters[0].type_text.as_deref(),
            Some("Interval<DateTime>")
        );
        assert!(
            o.parameters[0]
                .default_text
                .as_deref()
                .unwrap()
                .starts_with("Interval[")
        );
        assert_eq!(o.contexts, vec!["Patient".to_string()]);
    }

    #[test]
    fn define_ranges_cover_the_statement_and_skip_trailing_comments() {
        let o = outline(EXM124);
        let ip = o.define("Initial Population").unwrap();
        assert_eq!((ip.start, ip.end), (44, 47));
        let absence = o.define("Absence of Cervix").unwrap();
        // The statement ends on its last code line; the trailing `//` note
        // belongs to nobody.
        assert_eq!(absence.start, 56);
        assert_eq!(absence.end, 62);
        assert!(!absence.function);
    }

    #[test]
    fn unversioned_includes_and_unicode_names_parse() {
        let o = outline(WHO_BCG);
        assert_eq!(o.library.as_deref(), Some("IMMZD18SBCGLogic"));
        assert_eq!(o.version, None);
        let wc = o.includes.iter().find(|i| i.name == "WHOCommon").unwrap();
        assert_eq!(wc.version, None);
        assert_eq!(wc.alias.as_deref(), Some("WC"));
        assert!(o.define("Bacille Calmette–Guérin (BCG) dose 1").is_some());
        assert_eq!(o.parameters[0].name, "Today");
    }

    #[test]
    fn tuple_element_named_code_is_not_a_declaration() {
        let cql = "library T\ndefine \"X\":\n  Code {\n    code: 'a',\n    system: 'b'\n  }\ndefine \"Y\": 1";
        let o = outline(cql);
        assert!(o.codes.is_empty());
        assert_eq!(o.define("X").map(|d| (d.start, d.end)), Some((2, 6)));
        assert_eq!(o.define("Y").map(|d| (d.start, d.end)), Some((7, 7)));
    }

    #[test]
    fn functions_are_flagged() {
        let o = outline("library T\ndefine fluent function \"f\"(x Integer):\n  x + 1\n");
        let f = o.define("f").unwrap();
        assert!(f.function);
        assert_eq!((f.start, f.end), (2, 3));
    }

    #[test]
    fn highlight_keeps_every_line_and_classes_tokens() {
        let lines = highlight(EXM124);
        assert_eq!(lines.len(), EXM124.lines().count());
        let joined: String = lines[8].spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, "library EXM124 version '9.0.000'");
        assert_eq!(lines[8].spans[0].class, "ds-cql-k");
        assert!(lines[8].spans.iter().any(|s| s.class == "ds-cql-s"));
        // A block comment spanning lines is a comment on each of them.
        assert_eq!(lines[0].spans[0].class, "ds-cql-c");
        assert_eq!(lines[2].spans[0].class, "ds-cql-c");
    }

    #[test]
    fn attachments_decode_and_tolerate_whitespace() {
        let lib = serde_json::json!({"content": [
            {"contentType": "application/elm+xml", "data": "PGE+"},
            {"contentType": "text/cql; charset=utf-8", "data": "bGli\ncmFyeSBU"}
        ]});
        assert_eq!(
            attachment_text(&lib, CQL_TYPE).as_deref(),
            Some("library T")
        );
        assert!(has_attachment(&lib, CQL_TYPE));
        assert!(!has_attachment(&lib, ELM_JSON_TYPE));
        assert_eq!(attachment_text(&lib, ELM_JSON_TYPE), None);
    }

    #[test]
    fn unquote_resolves_escapes() {
        assert_eq!(unquote("'it\\'s'"), "it's");
        assert_eq!(unquote("\"A \\\"B\\\"\""), "A \"B\"");
        assert_eq!(unquote("plain"), "plain");
    }
}
