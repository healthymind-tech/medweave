//! Materialised value set expansions held in memory, with a text index, so a
//! page or a type-ahead request over a large value set does not read the whole
//! stored expansion again. Shared by both storage backends.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::error::HtsError;
use crate::types::{ExpandRequest, ExpandResponse, ExpansionContains};

/// One materialised expansion held by an in-memory cache,
/// with a text index built on the first filtered request.
pub(crate) struct CachedExpansion {
    codes: Vec<ExpansionContains>,
    /// Expansion warnings (inline ValueSets), returned with every page.
    warnings: Vec<String>,
    /// Implicit ValueSet: text-filtered pages keep expansion order, as
    /// SQLite's implicit index serves them. Otherwise the hits are ranked
    /// with [`crate::backends::sort_typeahead_candidates`], as SQLite's
    /// general path does.
    implicit: bool,
    index: OnceLock<TextIndex>,
}

/// Lower-cased `code` / `display` per entry and a trigram → entry posting
/// index over both — the same matching structure SQLite's in-memory implicit
/// index uses, so a filter costs O(matches) instead of a scan.
struct TextIndex {
    lower: Vec<(String, String)>,
    trigrams: HashMap<[u8; 3], Box<[u32]>>,
}

impl TextIndex {
    fn build(codes: &[ExpansionContains]) -> Self {
        let lower: Vec<(String, String)> = codes
            .iter()
            .map(|c| {
                (
                    c.code.to_lowercase(),
                    c.display.as_deref().unwrap_or("").to_lowercase(),
                )
            })
            .collect();
        let mut trigrams: HashMap<[u8; 3], Vec<u32>> = HashMap::new();
        let mut seen: Vec<[u8; 3]> = Vec::with_capacity(64);
        for (i, (code, display)) in lower.iter().enumerate() {
            seen.clear();
            for text in [code.as_bytes(), display.as_bytes()] {
                for w in text.windows(3) {
                    let tri = [w[0], w[1], w[2]];
                    if !seen.contains(&tri) {
                        seen.push(tri);
                        trigrams.entry(tri).or_default().push(i as u32);
                    }
                }
            }
        }
        TextIndex {
            lower,
            trigrams: trigrams
                .into_iter()
                .map(|(k, v)| (k, v.into_boxed_slice()))
                .collect(),
        }
    }

    /// Entry indices (ascending) whose lower-cased code or display contains
    /// `needle` (already lower-cased).
    fn matches(&self, needle: &str) -> Vec<u32> {
        let hit = |i: u32| {
            let (c, d) = &self.lower[i as usize];
            c.contains(needle) || d.contains(needle)
        };
        let bytes = needle.as_bytes();
        if bytes.len() < 3 {
            return (0..self.lower.len() as u32).filter(|&i| hit(i)).collect();
        }
        let mut lists: Vec<&[u32]> = Vec::new();
        let mut tris: Vec<[u8; 3]> = Vec::new();
        for w in bytes.windows(3) {
            let tri = [w[0], w[1], w[2]];
            if tris.contains(&tri) {
                continue;
            }
            tris.push(tri);
            match self.trigrams.get(&tri) {
                Some(l) => lists.push(l),
                None => return Vec::new(),
            }
        }
        lists.sort_unstable_by_key(|l| l.len());
        let mut cand: Vec<u32> = lists[0].to_vec();
        for l in &lists[1..] {
            if cand.is_empty() {
                break;
            }
            let (mut a, mut b, mut out) = (0, 0, Vec::with_capacity(cand.len()));
            while a < cand.len() && b < l.len() {
                match cand[a].cmp(&l[b]) {
                    std::cmp::Ordering::Equal => {
                        out.push(cand[a]);
                        a += 1;
                        b += 1;
                    }
                    std::cmp::Ordering::Less => a += 1,
                    std::cmp::Ordering::Greater => b += 1,
                }
            }
            cand = out;
        }
        cand.into_iter().filter(|&i| hit(i)).collect()
    }
}

impl CachedExpansion {
    pub(crate) fn new(codes: Vec<ExpansionContains>, implicit: bool) -> Self {
        CachedExpansion {
            codes,
            warnings: Vec::new(),
            implicit,
            index: OnceLock::new(),
        }
    }

    pub(crate) fn with_warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings = warnings;
        self
    }

    fn index(&self) -> &TextIndex {
        self.index.get_or_init(|| TextIndex::build(&self.codes))
    }
}

/// Apply the request's text filter, ordering, size cap and `offset`/`count`
/// to a materialised expansion — SQLite's semantics for each:
///
/// * filter: case-insensitive substring of code or display; implicit
///   expansions keep their order, others are typeahead-ranked;
/// * `total` is the exact number of (filtered) matches;
/// * without `count`, more than `max_expansion_size` (filtered) codes is
///   TooCostly — checked on every request, cache hits included.
pub(crate) fn serve_from_cached(
    cached: &CachedExpansion,
    req: &ExpandRequest,
) -> Result<ExpandResponse, HtsError> {
    let offset = req.offset.unwrap_or(0) as usize;
    let count = req.count.map(|c| c as usize).unwrap_or(usize::MAX);
    let (total, page): (usize, Vec<ExpansionContains>) = match req.filter.as_deref() {
        None => (
            cached.codes.len(),
            cached
                .codes
                .iter()
                .skip(offset)
                .take(count)
                .cloned()
                .collect(),
        ),
        Some(f) => {
            let lower = f.to_lowercase();
            let hits = cached.index().matches(&lower);
            let total = hits.len();
            if cached.implicit {
                let page = hits
                    .iter()
                    .skip(offset)
                    .take(count)
                    .map(|&i| cached.codes[i as usize].clone())
                    .collect();
                (total, page)
            } else {
                let mut ranked: Vec<ExpansionContains> = hits
                    .iter()
                    .map(|&i| cached.codes[i as usize].clone())
                    .collect();
                crate::backends::sort_typeahead_candidates(&mut ranked, &lower);
                (total, ranked.into_iter().skip(offset).take(count).collect())
            }
        }
    };
    if req.count.is_none() {
        if let Some(cap) = req.max_expansion_size {
            if total as u64 > u64::from(cap) {
                return Err(HtsError::TooCostly(format!(
                    "ValueSet expansion contains {total} codes which exceeds the server \
                     limit of {cap} (set HTS_MAX_EXPANSION_SIZE to raise it)"
                )));
            }
        }
    }
    Ok(ExpandResponse {
        total: Some(total as u32),
        offset: req.offset,
        contains: page,
        warnings: cached.warnings.clone(),
    })
}

/// Stored value sets' expansions by value set id (SQLite).
///
/// Holds a bounded number of codes over all entries. [`Self::clear`] starts a
/// new generation, and an expansion read from the database before that is not
/// accepted afterwards, so a request racing a write cannot put the old content
/// back.
#[derive(Default)]
pub(crate) struct StoredExpansions {
    entries: HashMap<String, std::sync::Arc<CachedExpansion>>,
    codes: usize,
    generation: u64,
}

/// Codes held over all entries: a few value sets the size of SNOMED CT's
/// clinical findings.
const STORED_EXPANSIONS_MAX_CODES: usize = 600_000;

impl StoredExpansions {
    pub(crate) fn get(&self, vs_id: &str) -> Option<std::sync::Arc<CachedExpansion>> {
        self.entries.get(vs_id).cloned()
    }

    /// To be read before the database, and given to [`Self::insert`].
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn insert(
        &mut self,
        generation: u64,
        vs_id: &str,
        expansion: std::sync::Arc<CachedExpansion>,
    ) {
        let n = expansion.codes.len();
        if generation != self.generation || n > STORED_EXPANSIONS_MAX_CODES {
            return;
        }
        if self.codes + n > STORED_EXPANSIONS_MAX_CODES {
            self.entries.clear();
            self.codes = 0;
        }
        if let Some(old) = self.entries.insert(vs_id.to_owned(), expansion) {
            self.codes -= old.codes.len();
        }
        self.codes += n;
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.codes = 0;
        self.generation += 1;
    }
}

/// Lets one request at a time read a given value set's expansion from the
/// database: a burst of requests for a large one that is not held yet would
/// otherwise each read and build all of it, which took seconds and gigabytes.
#[derive(Default)]
pub(crate) struct LoadLocks([std::sync::Mutex<()>; 16]);

impl LoadLocks {
    /// Waits for a request already reading this value set. Look in the cache
    /// again once it returns.
    pub(crate) fn wait(&self, vs_id: &str) -> std::sync::MutexGuard<'_, ()> {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
        let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(vs_id);
        self.0[h as usize % self.0.len()]
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn expansion(n: usize) -> Arc<CachedExpansion> {
        Arc::new(CachedExpansion::new(
            vec![ExpansionContains::default(); n],
            false,
        ))
    }

    #[test]
    fn an_expansion_read_before_a_write_is_not_cached_after_it() {
        let mut c = StoredExpansions::default();
        let before = c.generation();
        c.clear();
        c.insert(before, "vs", expansion(1));
        assert!(c.get("vs").is_none());
        c.insert(c.generation(), "vs", expansion(1));
        assert!(c.get("vs").is_some());
    }

    #[test]
    fn the_number_of_codes_held_is_bounded() {
        let mut c = StoredExpansions::default();
        let g = c.generation();
        c.insert(g, "a", expansion(STORED_EXPANSIONS_MAX_CODES - 1));
        c.insert(g, "a", expansion(STORED_EXPANSIONS_MAX_CODES - 1));
        assert!(c.get("a").is_some());
        c.insert(g, "b", expansion(2));
        assert!(c.get("a").is_none() && c.get("b").is_some());
        c.insert(g, "c", expansion(STORED_EXPANSIONS_MAX_CODES + 1));
        assert!(c.get("c").is_none() && c.get("b").is_some());
    }
}
