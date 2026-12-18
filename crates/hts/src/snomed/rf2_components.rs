//! Reading the RF2 rows behind [`super::extras`]: descriptions with their
//! language reference set acceptability, the member rows of every reference
//! set whose members are concepts (Simple, association, map, MRCM, …) and the
//! alternate identifiers. Full files are read last-state-wins, as the other
//! RF2 parsers do.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use super::extras::{Component, DESCRIPTION, IDENTIFIER, MEMBER};

#[derive(Debug, Default)]
pub struct Rf2Components {
    /// Description id → `(effective time, row fields without acceptability)`.
    descriptions: HashMap<String, (String, DescRow)>,
    /// Language member id → `(effective time, active, refset, description, acceptability)`.
    language: HashMap<String, (String, bool, String, String, String)>,
    /// Member id → `(effective time, active, refset, referenced, module, fields)`.
    members: HashMap<String, MemberRow>,
    /// `(scheme, alternate identifier)` → `(effective time, active, concept, module)`.
    identifiers: HashMap<(String, String), (String, bool, String, String)>,
}

#[derive(Debug, Clone)]
struct DescRow {
    active: bool,
    module: String,
    concept: String,
    language: String,
    type_id: String,
    term: String,
}

#[derive(Debug, Clone)]
struct MemberRow {
    effective: String,
    active: bool,
    refset: String,
    referenced: String,
    module: String,
    fields: Vec<String>,
}

fn rows(reader: impl BufRead) -> impl Iterator<Item = String> {
    reader
        .lines()
        .map_while(Result::ok)
        .map(|l| l.trim_end_matches('\r').to_string())
}

/// The RF2 pattern letters of a refset file's additional fields
/// (`der2_iisssccRefset_ExtendedMap…` → `iissscc`).
fn pattern(file_name: &str) -> String {
    let name = file_name.rsplit('/').next().unwrap_or(file_name);
    let rest = name.strip_prefix("der2_").unwrap_or(name);
    match rest.find("Refset") {
        Some(i) => rest[..i].to_string(),
        None => String::new(),
    }
}

impl Rf2Components {
    /// A Description file.
    pub fn read_descriptions(&mut self, reader: impl BufRead) {
        for line in rows(reader).skip(1) {
            let f: Vec<&str> = line.splitn(9, '\t').collect();
            if f.len() < 8 || f[0].is_empty() {
                continue;
            }
            let eff = f[1].trim().to_string();
            if self
                .descriptions
                .get(f[0])
                .is_some_and(|(prev, _)| *prev > eff)
            {
                continue;
            }
            self.descriptions.insert(
                f[0].trim().to_string(),
                (
                    eff,
                    DescRow {
                        active: f[2].trim() == "1",
                        module: f[3].trim().to_string(),
                        concept: f[4].trim().to_string(),
                        language: f[5].trim().to_string(),
                        type_id: f[6].trim().to_string(),
                        term: f[7].replace('\t', " "),
                    },
                ),
            );
        }
    }

    /// A Language reference set file.
    pub fn read_language(&mut self, reader: impl BufRead) {
        for line in rows(reader).skip(1) {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 7 || f[0].is_empty() {
                continue;
            }
            let eff = f[1].trim().to_string();
            if self.language.get(f[0]).is_some_and(|p| p.0 > eff) {
                continue;
            }
            self.language.insert(
                f[0].trim().to_string(),
                (
                    eff,
                    f[2].trim() == "1",
                    f[4].trim().to_string(),
                    f[5].trim().to_string(),
                    f[6].trim().to_string(),
                ),
            );
        }
    }

    /// Any other reference set file (`der2_…Refset_…`) whose members are
    /// components; the file name gives the additional fields' types.
    pub fn read_members(&mut self, file_name: &str, reader: impl BufRead) {
        let types: Vec<char> = pattern(file_name).chars().collect();
        let mut names: Vec<String> = Vec::new();
        for (n, line) in rows(reader).enumerate() {
            let f: Vec<&str> = line.split('\t').collect();
            if n == 0 {
                names = f.iter().map(|s| s.trim().to_string()).collect();
                continue;
            }
            if f.len() < 6 || f[0].is_empty() {
                continue;
            }
            let eff = f[1].trim().to_string();
            if self.members.get(f[0]).is_some_and(|p| p.effective > eff) {
                continue;
            }
            let fields = f[6..]
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let t = types.get(i).copied().unwrap_or('s');
                    let name = names.get(i + 6).map(String::as_str).unwrap_or("field");
                    format!("{t}:{name}={}", v.trim())
                })
                .collect();
            self.members.insert(
                f[0].trim().to_string(),
                MemberRow {
                    effective: eff,
                    active: f[2].trim() == "1",
                    refset: f[4].trim().to_string(),
                    referenced: f[5].trim().to_string(),
                    module: f[3].trim().to_string(),
                    fields,
                },
            );
        }
    }

    /// An Identifier file (`sct2_Identifier_…`).
    pub fn read_identifiers(&mut self, reader: impl BufRead) {
        for line in rows(reader).skip(1) {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 6 || f[0].is_empty() {
                continue;
            }
            let key = (f[4].trim().to_string(), f[0].trim().to_string());
            let eff = f[1].trim().to_string();
            if self.identifiers.get(&key).is_some_and(|p| p.0 > eff) {
                continue;
            }
            self.identifiers.insert(
                key,
                (
                    eff,
                    f[2].trim() == "1",
                    f[5].trim().to_string(),
                    f[3].trim().to_string(),
                ),
            );
        }
    }

    /// The active members whose referenced component is one of `concepts`,
    /// as `(refset, concept)`: reference set membership for `^`.
    pub fn concept_members(&self, concepts: &HashSet<String>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .members
            .values()
            .filter(|m| m.active && concepts.contains(&m.referenced))
            .map(|m| (m.refset.clone(), m.referenced.clone()))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The rows to store, for the descriptions of `concepts`.
    pub fn into_components(self, concepts: &HashSet<String>) -> Vec<Component> {
        let mut acceptability: HashMap<String, Vec<String>> = HashMap::new();
        for (_, (_, active, refset, desc, acc)) in self.language {
            if active {
                acceptability
                    .entry(desc)
                    .or_default()
                    .push(format!("{refset}:{acc}"));
            }
        }
        let mut out: Vec<Component> = Vec::new();
        let mut descs: Vec<(String, (String, DescRow))> = self
            .descriptions
            .into_iter()
            .filter(|(_, (_, d))| concepts.contains(&d.concept) && !d.term.is_empty())
            .collect();
        descs.sort_by(|a, b| a.0.cmp(&b.0));
        for (id, (eff, d)) in descs {
            let mut acc = acceptability.remove(&id).unwrap_or_default();
            acc.sort();
            out.push((
                DESCRIPTION.to_string(),
                [
                    id.as_str(),
                    &d.concept,
                    &d.language,
                    &d.type_id,
                    if d.active { "1" } else { "0" },
                    &eff,
                    &d.module,
                    &acc.join(","),
                    &d.term,
                ]
                .join("\t"),
            ));
        }
        let mut members: Vec<MemberRow> = self.members.into_values().filter(|m| m.active).collect();
        members.sort_by(|a, b| (&a.refset, &a.referenced).cmp(&(&b.refset, &b.referenced)));
        for m in members {
            let mut row = vec![m.refset, m.referenced, m.effective, m.module];
            row.extend(m.fields);
            out.push((MEMBER.to_string(), row.join("\t")));
        }
        let mut idents: Vec<_> = self.identifiers.into_iter().collect();
        idents.sort();
        for ((scheme, code), (eff, active, concept, module)) in idents {
            out.push((
                IDENTIFIER.to_string(),
                [
                    scheme.as_str(),
                    &code,
                    &concept,
                    if active { "1" } else { "0" },
                    &eff,
                    &module,
                ]
                .join("\t"),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_fields_are_typed_by_the_file_pattern() {
        let mut c = Rf2Components::default();
        let file = "id\teffectiveTime\tactive\tmoduleId\trefsetId\treferencedComponentId\tmapGroup\tmapTarget\n\
                    a\t20250101\t1\t9\t1000\t22\t1\tK76.89\n\
                    b\t20250101\t0\t9\t1000\t33\t1\tX\n";
        c.read_members(
            "der2_isRefset_TestMapSnapshot_INT_20250101.txt",
            file.as_bytes(),
        );
        let concepts: HashSet<String> = ["22".to_string(), "33".to_string()].into();
        assert_eq!(c.concept_members(&concepts), [("1000".into(), "22".into())]);
        let rows = c.into_components(&concepts);
        assert_eq!(
            rows,
            [(
                MEMBER.to_string(),
                "1000\t22\t20250101\t9\ti:mapGroup=1\ts:mapTarget=K76.89".to_string()
            )]
        );
    }
}
