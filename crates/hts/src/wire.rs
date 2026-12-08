//! The FHIR release HTS answers in on the wire.
//!
//! A standalone `hts` binary is built for one release and answers in it
//! (`/metadata` `fhirVersion`, `$translate` `equivalence` vs R5's
//! `relationship`, `$expand` `property` as R4 extensions vs R5 elements,
//! `$closure` targets). When several releases are compiled in, the newest
//! decides, as before.
//!
//! Embedded in HFS, the terminology service is shared by endpoints of every
//! release the binary has (R4, R4B, R5), and its answers must not change with
//! the set of releases compiled in: HFS [pins](pin) it to the server's
//! default release (`HFS_DEFAULT_FHIR_VERSION`), so an R4 deployment answers
//! R4 whether or not R4B and R5 are built in.

use std::sync::RwLock;

/// A FHIR release, as far as the shape of terminology answers goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireRelease {
    R4,
    R4B,
    R5,
    R6,
}

impl WireRelease {
    /// `"R4"`, `"R4B"`, `"R5"`, `"R6"` (case-insensitive); anything else is `None`.
    pub fn parse(label: &str) -> Option<Self> {
        match label.trim().to_ascii_uppercase().as_str() {
            "R4" => Some(Self::R4),
            "R4B" => Some(Self::R4B),
            "R5" => Some(Self::R5),
            "R6" => Some(Self::R6),
            _ => None,
        }
    }

    /// The CapabilityStatement `fhirVersion`.
    pub fn fhir_version(self) -> &'static str {
        match self {
            Self::R4 => "4.0.1",
            Self::R4B => "4.3.0",
            Self::R5 => "5.0.0",
            Self::R6 => "6.0.0",
        }
    }

    /// R5 and later name `$translate` matches `relationship`, carry
    /// `$expand` properties as elements, and so on.
    pub fn r5_class(self) -> bool {
        matches!(self, Self::R5 | Self::R6)
    }

    /// The release this build answers in when nothing is pinned: the newest
    /// compiled in.
    pub fn compiled() -> Self {
        if cfg!(feature = "R6") {
            Self::R6
        } else if cfg!(feature = "R5") {
            Self::R5
        } else if cfg!(feature = "R4B") {
            Self::R4B
        } else {
            Self::R4
        }
    }
}

static PINNED: RwLock<Option<WireRelease>> = RwLock::new(None);

/// Pins the release HTS answers in (HFS: its default release). `None`
/// returns to the compiled-in choice.
pub fn pin(release: Option<WireRelease>) {
    *PINNED.write().unwrap_or_else(|p| p.into_inner()) = release;
}

/// The release HTS answers in.
pub fn current() -> WireRelease {
    PINNED
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .unwrap_or_else(WireRelease::compiled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_shapes() {
        assert_eq!(WireRelease::parse("r4b"), Some(WireRelease::R4B));
        assert_eq!(WireRelease::parse("x"), None);
        assert_eq!(WireRelease::R4.fhir_version(), "4.0.1");
        assert!(!WireRelease::R4B.r5_class());
        assert!(WireRelease::R5.r5_class());
    }
}
