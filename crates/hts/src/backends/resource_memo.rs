//! Stored resources an operation reads again and again, held in memory.

use std::collections::HashMap;
use std::sync::RwLock;

use serde_json::Value;

use crate::types::ResourceSearchQuery;

/// Results kept, and the size above which one is not: a code system stored
/// with its whole `concept[]` would cost more to hold than to read.
const MAX_ENTRIES: usize = 2_000;
const MAX_BYTES: usize = 128 * 1024;

/// Search results by query. [`Self::clear`] starts a new generation, and a
/// result read from the database before that is not accepted afterwards, so a
/// request racing a write cannot put the old content back.
#[derive(Default)]
pub(crate) struct ResourceMemo(RwLock<Inner>);

#[derive(Default)]
struct Inner {
    generation: u64,
    results: HashMap<String, Vec<Value>>,
}

impl ResourceMemo {
    fn key(kind: &str, query: &ResourceSearchQuery) -> String {
        // Every field of the query is in its debug form.
        format!("{kind} {query:?}")
    }

    /// The held result, else the generation to give to [`Self::insert`].
    pub(crate) fn get(&self, kind: &str, query: &ResourceSearchQuery) -> Result<Vec<Value>, u64> {
        let Ok(inner) = self.0.read() else {
            return Err(u64::MAX);
        };
        match inner.results.get(&Self::key(kind, query)) {
            Some(hit) => Ok(hit.clone()),
            None => Err(inner.generation),
        }
    }

    pub(crate) fn insert(
        &self,
        generation: u64,
        kind: &str,
        query: &ResourceSearchQuery,
        result: &[Value],
    ) {
        if !fits(result) {
            return;
        }
        if let Ok(mut inner) = self.0.write()
            && inner.generation == generation
        {
            crate::backends::bounded_cache_insert(
                &mut inner.results,
                Self::key(kind, query),
                result.to_vec(),
                MAX_ENTRIES,
            );
        }
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut inner) = self.0.write() {
            inner.generation += 1;
            inner.results.clear();
        }
    }
}

/// Whether `result` serializes to at most [`MAX_BYTES`]; stops writing there.
fn fits(result: &[Value]) -> bool {
    struct Budget(usize);
    impl std::io::Write for Budget {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_sub(buf.len())
                .ok_or_else(|| std::io::Error::other("over budget"))?;
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Budget(MAX_BYTES), result).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn query(url: &str) -> ResourceSearchQuery {
        ResourceSearchQuery {
            url: Some(url.into()),
            count: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn a_result_read_before_a_write_is_not_kept_after_it() {
        let m = ResourceMemo::default();
        let before = m.get("CodeSystem", &query("u")).unwrap_err();
        m.clear();
        m.insert(before, "CodeSystem", &query("u"), &[json!({"old": 1})]);
        let now = m.get("CodeSystem", &query("u")).unwrap_err();
        m.insert(now, "CodeSystem", &query("u"), &[json!({"new": 1})]);
        assert_eq!(
            m.get("CodeSystem", &query("u")).unwrap(),
            vec![json!({"new": 1})]
        );
        assert!(m.get("ValueSet", &query("u")).is_err());
        assert!(m.get("CodeSystem", &query("v")).is_err());
        m.clear();
        assert!(m.get("CodeSystem", &query("u")).is_err());
    }

    #[test]
    fn a_large_result_is_not_kept() {
        let m = ResourceMemo::default();
        let g = m.get("CodeSystem", &query("u")).unwrap_err();
        m.insert(
            g,
            "CodeSystem",
            &query("u"),
            &[json!("x".repeat(MAX_BYTES))],
        );
        assert!(m.get("CodeSystem", &query("u")).is_err());
    }
}
