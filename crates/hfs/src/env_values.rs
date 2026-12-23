//! `HFS_COMPOSITE_SYNC_MODE`, read by `hfs` outside `ServerConfig` (upstream
//! #3313). Its startup check, like every other `HFS_*` value's, is the table
//! in [`crate::env_check`].

/// Selects how an Elasticsearch-backed composite store syncs its search index.
pub const COMPOSITE_SYNC_MODE_VAR: &str = "HFS_COMPOSITE_SYNC_MODE";

/// A value of `HFS_COMPOSITE_SYNC_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositeSyncMode {
    Synchronous,
    Asynchronous,
    Hybrid,
}

/// Reads `HFS_COMPOSITE_SYNC_MODE`: `synchronous` (or `sync`), `asynchronous`
/// (or `async`), `hybrid`, in any case, surrounding whitespace ignored.
/// `Ok(None)` when `raw` is blank; anything else is an error naming the
/// variable and the value.
pub fn parse_composite_sync_mode(raw: &str) -> Result<Option<CompositeSyncMode>, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "synchronous" | "sync" => Ok(Some(CompositeSyncMode::Synchronous)),
        "asynchronous" | "async" => Ok(Some(CompositeSyncMode::Asynchronous)),
        "hybrid" => Ok(Some(CompositeSyncMode::Hybrid)),
        _ => Err(format!(
            "{COMPOSITE_SYNC_MODE_VAR}={raw:?} is not a sync mode (asynchronous, synchronous or hybrid)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_mode_spellings() {
        for (raw, mode) in [
            ("synchronous", CompositeSyncMode::Synchronous),
            ("SYNC", CompositeSyncMode::Synchronous),
            (" asynchronous ", CompositeSyncMode::Asynchronous),
            ("async", CompositeSyncMode::Asynchronous),
            ("Hybrid", CompositeSyncMode::Hybrid),
        ] {
            assert_eq!(parse_composite_sync_mode(raw), Ok(Some(mode)), "{raw:?}");
        }
        assert_eq!(parse_composite_sync_mode(" "), Ok(None));
        assert!(parse_composite_sync_mode("synch").is_err());
    }
}
