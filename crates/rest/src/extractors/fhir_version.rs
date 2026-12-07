//! FHIR version extractor.
//!
//! Extracts FHIR version information from HTTP headers for use in handlers.

use axum::{
    extract::FromRequestParts,
    http::{StatusCode, request::Parts},
};
use helios_fhir::FhirVersion;

use crate::middleware::content_type::{get_accept_fhir_version, get_content_type_fhir_version};

/// Extractor for FHIR version information from request headers.
///
/// This extractor parses the `fhirVersion` parameter from:
/// - Content-Type header (for writes): `application/fhir+json; fhirVersion=4.0`
/// - Accept header (for reads): `application/fhir+json; fhirVersion=4.0`
///
/// Per the FHIR spec: <https://hl7.org/fhir/http.html#version-parameter>
///
/// # Example
///
/// ```rust,ignore
/// use helios_rest::extractors::FhirVersionExtractor;
/// use helios_fhir::FhirVersion;
///
/// async fn handler(version: FhirVersionExtractor) {
///     // Get the version for a write operation
///     let write_version = version.content_version().unwrap_or(FhirVersion::default());
///
///     // Get the version for a read operation
///     if let Some(requested) = version.accept_version() {
///         // Validate that the stored resource matches the requested version
///     }
/// }
/// ```
#[derive(Debug, Clone)]
pub struct FhirVersionExtractor {
    /// Version from Content-Type header (for writes)
    content_version: Option<FhirVersion>,
    /// Version from Accept header (for reads)
    accept_version: Option<FhirVersion>,
    /// The release of the request's endpoint (FHIR server manager), which
    /// replaces the server default a caller passes in.
    endpoint_default: Option<FhirVersion>,
}

impl FhirVersionExtractor {
    /// Returns the FHIR version from the Content-Type header.
    ///
    /// This is used for write operations (POST, PUT) to determine
    /// what version the incoming resource conforms to.
    pub fn content_version(&self) -> Option<FhirVersion> {
        self.content_version
    }

    /// Returns the FHIR version from the Accept header.
    ///
    /// This is used for read operations (GET) to determine
    /// what version the client is expecting.
    pub fn accept_version(&self) -> Option<FhirVersion> {
        self.accept_version
    }

    /// Returns the FHIR version to use for storage.
    ///
    /// Uses the Content-Type version if specified, otherwise falls back to
    /// the supplied default — callers pass the server's configured default
    /// (`ServerConfig::default_fhir_version`), not the compile-time one.
    ///
    /// With the FHIR server manager, the request's endpoint release takes the
    /// place of `default`.
    pub fn storage_version_or(&self, default: FhirVersion) -> FhirVersion {
        self.content_version
            .or(self.endpoint_default)
            .unwrap_or(default)
    }

    /// Returns the FHIR version a read should be rendered as.
    ///
    /// Uses the Accept version if specified, otherwise falls back to the
    /// supplied default — same contract as [`Self::storage_version_or`].
    pub fn accept_version_or(&self, default: FhirVersion) -> FhirVersion {
        self.accept_version
            .or(self.endpoint_default)
            .unwrap_or(default)
    }

    /// The endpoint release that replaces the server default, if any.
    pub fn endpoint_default(&self) -> Option<FhirVersion> {
        self.endpoint_default
    }
}

impl<S> FromRequestParts<S> for FhirVersionExtractor
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let endpoint_default = parts
            .extensions
            .get::<helios_endpoints::ResolvedEndpoint>()
            .and_then(|r| crate::endpoint::fhir_version_of(r.endpoint.spec.fhir_version));
        // An endpoint serves only its own release (see `pin_to_endpoint`).
        let content_version = crate::endpoint::pin_to_endpoint(
            get_content_type_fhir_version(&parts.headers),
            endpoint_default,
        );
        let accept_version = crate::endpoint::pin_to_endpoint(
            get_accept_fhir_version(&parts.headers),
            endpoint_default,
        );

        Ok(FhirVersionExtractor {
            content_version,
            accept_version,
            endpoint_default,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, header};

    fn create_headers(content_type: Option<&str>, accept: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(ct) = content_type {
            headers.insert(header::CONTENT_TYPE, ct.parse().unwrap());
        }
        if let Some(acc) = accept {
            headers.insert(header::ACCEPT, acc.parse().unwrap());
        }
        headers
    }

    #[test]
    fn test_parse_content_type_version() {
        let headers = create_headers(Some("application/fhir+json; fhirVersion=4.0"), None);
        let version = get_content_type_fhir_version(&headers);
        assert_eq!(version, Some(FhirVersion::default()));
    }

    #[test]
    fn test_parse_accept_version() {
        let headers = create_headers(None, Some("application/fhir+json; fhirVersion=4.0"));
        let version = get_accept_fhir_version(&headers);
        assert_eq!(version, Some(FhirVersion::default()));
    }

    #[test]
    fn test_no_version_returns_none() {
        let headers = create_headers(Some("application/fhir+json"), Some("application/fhir+json"));
        assert_eq!(get_content_type_fhir_version(&headers), None);
        assert_eq!(get_accept_fhir_version(&headers), None);
    }

    #[test]
    fn test_storage_version_default() {
        let extractor = FhirVersionExtractor {
            content_version: None,
            accept_version: None,
            endpoint_default: None,
        };
        assert_eq!(
            extractor.storage_version_or(FhirVersion::default()),
            FhirVersion::default()
        );
    }
}
