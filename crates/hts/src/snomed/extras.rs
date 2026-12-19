//! The parts of an edition that only some expression constraints look at:
//! every description (with its type, language, status, effective time,
//! module and language reference set acceptability), the active member rows
//! of the reference sets whose members are concepts (with their effective
//! time, module and additional fields), and the alternate identifiers.
//!
//! The RF2 importer stores them as `snomed_components` rows (see
//! [`Component`]); they are read into memory the first time a constraint
//! needs them — a description, member or history filter, or an alternate
//! identifier — and kept with the model.

use std::collections::HashMap;

use super::model::SnomedModel;

/// `kind` of a `snomed_components` row.
pub const DESCRIPTION: &str = "D";
pub const MEMBER: &str = "M";
pub const IDENTIFIER: &str = "I";

/// A stored component row, as the importer writes it: `kind` and the
/// tab-separated fields.
///
/// - `D`: description id, concept id, language code, type id, active (0/1),
///   effective time, module, acceptability (`refset:acceptability,…`), term.
/// - `M`: reference set id, referenced component id, effective time, module,
///   then one `t:name=value` per additional field (`t` is the RF2 pattern
///   letter: `c` concept, `i` integer, `s` string).
/// - `I`: identifier scheme id, alternate identifier, referenced component id,
///   active (0/1), effective time, module.
pub type Component = (String, String);

#[derive(Debug, Clone)]
pub struct Description {
    pub id: u64,
    pub language: Box<str>,
    pub type_id: u64,
    pub active: bool,
    pub effective: u32,
    pub module: u64,
    pub term: Box<str>,
    /// `(language reference set, acceptability)` for the active members.
    pub acceptability: Vec<(u64, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FieldValue {
    Concept(u64),
    Integer(i64),
    String(Box<str>),
}

#[derive(Debug, Clone)]
pub struct Member {
    pub referenced: u64,
    pub effective: u32,
    pub module: u64,
    pub fields: Vec<(Box<str>, FieldValue)>,
}

impl Member {
    /// The additional field named `name` (case-insensitively): `None` when
    /// the row has no such field.
    pub fn field(&self, name: &str) -> Option<&FieldValue> {
        self.fields
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v)
    }
}

#[derive(Debug, Clone)]
pub struct Identifier {
    pub scheme: u64,
    pub code: Box<str>,
    pub concept: u64,
    pub active: bool,
}

/// Concept index → its descriptions (active and inactive), in id order.
pub type Descriptions = HashMap<u32, Vec<Description>>;

#[derive(Debug, Default)]
pub struct Extras {
    /// Reference set id → its active member rows.
    pub members: HashMap<u64, Vec<Member>>,
    pub identifiers: Vec<Identifier>,
}

/// Identifier schemes known by an alias in `alias#code`.
pub const SCHEME_ALIASES: [(&str, &str); 1] = [("LOINC", "30051010000102")];

/// `YYYYMMDD` as a number (0 when absent or malformed).
pub fn date(s: &str) -> u32 {
    s.trim().parse().unwrap_or(0)
}

fn id(s: &str) -> u64 {
    s.trim().parse().unwrap_or(0)
}

/// The descriptions among `rows`.
pub fn build_descriptions(m: &SnomedModel, rows: Vec<Component>) -> Descriptions {
    let mut out = Descriptions::new();
    for (kind, data) in rows {
        let f: Vec<&str> = data.split('\t').collect();
        if kind != DESCRIPTION || f.len() < 9 {
            continue;
        }
        let Some(c) = m.idx(f[1]) else { continue };
        let acceptability = f[7]
            .split(',')
            .filter_map(|a| a.split_once(':'))
            .map(|(r, a)| (id(r), id(a)))
            .collect();
        out.entry(c).or_default().push(Description {
            id: id(f[0]),
            language: f[2].into(),
            type_id: id(f[3]),
            active: f[4] == "1",
            effective: date(f[5]),
            module: id(f[6]),
            term: f[8..].join("\t").into(),
            acceptability,
        });
    }
    for v in out.values_mut() {
        v.sort_by_key(|d| d.id);
    }
    out
}

impl Extras {
    /// The member rows and identifiers among `rows`.
    pub fn build(rows: Vec<Component>) -> Extras {
        let mut out = Extras::default();
        for (kind, data) in rows {
            let f: Vec<&str> = data.split('\t').collect();
            match kind.as_str() {
                MEMBER if f.len() >= 4 => {
                    let fields = f[4..]
                        .iter()
                        .filter_map(|x| {
                            let (t, rest) = x.split_once(':')?;
                            let (name, value) = rest.split_once('=')?;
                            let v = match t {
                                "c" => FieldValue::Concept(value.parse().ok()?),
                                "i" => match value.parse() {
                                    Ok(n) => FieldValue::Integer(n),
                                    Err(_) => FieldValue::String(value.into()),
                                },
                                _ => FieldValue::String(value.into()),
                            };
                            Some((Box::<str>::from(name), v))
                        })
                        .collect();
                    out.members.entry(id(f[0])).or_default().push(Member {
                        referenced: id(f[1]),
                        effective: date(f[2]),
                        module: id(f[3]),
                        fields,
                    });
                }
                IDENTIFIER if f.len() >= 4 => out.identifiers.push(Identifier {
                    scheme: id(f[0]),
                    code: f[1].into(),
                    concept: id(f[2]),
                    active: f[3] == "1",
                }),
                _ => {}
            }
        }
        out
    }

    /// The scheme id `alias` names: a known alias, or a scheme concept id.
    pub fn scheme(alias: &str) -> Option<u64> {
        SCHEME_ALIASES
            .iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(alias))
            .map(|(_, s)| id(s))
            .or_else(|| alias.parse().ok())
    }

    /// The concepts with the active alternate identifier `scheme#code`.
    pub fn by_identifier(&self, scheme: u64, code: &str) -> Vec<u64> {
        self.identifiers
            .iter()
            .filter(|i| i.active && i.scheme == scheme && &*i.code == code)
            .map(|i| i.concept)
            .collect()
    }

    /// The active alternate identifiers of `concept` in `scheme`.
    pub fn identifiers_of(&self, concept: u64, scheme: u64) -> Vec<&str> {
        self.identifiers
            .iter()
            .filter(|i| i.active && i.scheme == scheme && i.concept == concept)
            .map(|i| &*i.code)
            .collect()
    }
}
