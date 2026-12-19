//! Error types for the Helios Terminology Server.
//!
//! All fallible operations in HTS return [`HtsError`].  The [`IntoResponse`]
//! implementation converts each variant to the appropriate HTTP status code and
//! a FHIR `OperationOutcome` response body, so handlers can propagate errors
//! with the `?` operator without any extra mapping.
//!
//! ## HTTP mapping
//!
//! | Variant | HTTP status | FHIR issue code | tx-issue-type |
//! |---------|-------------|-----------------|---------------|
//! | [`NotFound`] | 404 | `not-found` | `not-found` |
//! | [`NotSupported`] | 501 | `not-supported` | `not-supported` |
//! | [`InvalidRequest`] | 400 | `invalid` | `invalid-data` |
//! | [`Coded`] | 400 | as given | as given |
//! | [`VsInvalid`] | 400 | `invalid` | `vs-invalid` |
//! | [`Internal`] | 500 | `exception` | `exception` |
//! | [`StorageError`] | 500 | `exception` | `exception` |
//! | [`Conflict`] | 409 | `conflict` | `conflict` |
//! | [`PreconditionFailed`] | 412 | `conflict` | `conflict` |
//! | [`TooCostly`] | 422 | `too-costly` | `too-costly` |
//! | [`Busy`] | 503 | `throttled` | `throttled` |
//!
//! [`NotFound`]: HtsError::NotFound
//! [`NotSupported`]: HtsError::NotSupported
//! [`InvalidRequest`]: HtsError::InvalidRequest
//! [`VsInvalid`]: HtsError::VsInvalid
//! [`Internal`]: HtsError::Internal
//! [`StorageError`]: HtsError::StorageError
//! [`Conflict`]: HtsError::Conflict
//! [`PreconditionFailed`]: HtsError::PreconditionFailed
//! [`TooCostly`]: HtsError::TooCostly
//! [`Coded`]: HtsError::Coded
//! [`Busy`]: HtsError::Busy

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
};
use serde_json::json;
use thiserror::Error;

/// All errors that the HTS service can produce.
///
/// Each variant carries a human-readable diagnostic message. For every
/// variant except [`HtsError::Internal`] and [`HtsError::StorageError`] that
/// message is embedded verbatim in the `OperationOutcome.issue[0].details.text`
/// field of the HTTP response. The two server-fault variants are answered with
/// [`SERVER_FAULT_MESSAGE`] and their message is written to the server log
/// instead (upstream #3353). See the module-level documentation for the HTTP
/// status code each variant maps to.
#[derive(Debug, Error)]
#[allow(dead_code)]
pub enum HtsError {
    /// A requested resource (CodeSystem, ValueSet, ConceptMap, or concept) does
    /// not exist in the store.  Maps to HTTP 404.
    #[error("Resource not found: {0}")]
    NotFound(String),

    /// The operation or parameter is valid FHIR but is not implemented by this
    /// server (e.g., SNOMED post-coordination expressions).  Maps to HTTP 501.
    #[error("Operation not supported: {0}")]
    NotSupported(String),

    /// The request body or parameters are malformed, missing required fields,
    /// or violate FHIR operation constraints.  Maps to HTTP 400.
    #[error("Invalid request: {0}")]
    InvalidRequest(String),

    /// A ValueSet definition is itself invalid — for example a compose filter
    /// that omits the required `value`, names an unknown operator, or supplies
    /// a regular expression that fails to compile.  Maps to HTTP 400 with FHIR
    /// issue code `invalid` and a `tx-issue-type=vs-invalid` coding so the
    /// HL7 tx-ecosystem fixtures can distinguish ValueSet-definition errors
    /// from other 400-class request problems.
    #[error("Invalid ValueSet: {0}")]
    VsInvalid(String),

    /// An unexpected server-side error that is not attributable to the caller.
    /// Maps to HTTP 500.
    #[error("Internal error: {0}")]
    Internal(String),

    /// A database or connection-pool error.  Maps to HTTP 500.
    #[error("Storage error: {0}")]
    StorageError(String),

    /// A weaker-ranked source tried to replace content an authoritative
    /// source owns (upstream #2781/#2905). Maps to HTTP 409.
    #[error("Resource conflict: {0}")]
    Conflict(String),

    /// An optimistic-concurrency conflict: the `If-Match` version does not
    /// match the stored version.  Maps to HTTP 412.
    #[error("Precondition failed: {0}")]
    PreconditionFailed(String),

    /// The requested expansion would exceed the server's configured size limit
    /// (`HTS_MAX_EXPANSION_SIZE`).  Maps to HTTP 422 with FHIR issue code
    /// `too-costly`, per the FHIR `$expand` specification.
    #[error("Expansion too costly: {0}")]
    TooCostly(String),

    /// A problem with the request whose OperationOutcome issue needs an
    /// explicit classification — FHIR issue code, `tx-issue-type` code and
    /// FHIRPath expression — e.g. an unknown code passed to `$subsumes`
    /// (`code-invalid` / `invalid-code` at `codeA`). Maps to HTTP 400.
    #[error("{}", .0.text)]
    Coded(Box<CodedIssue>),

    /// The server is already running as much of this kind of work as it
    /// allows at once (upstream #3332). The caller may retry. Maps to HTTP 503
    /// with a `Retry-After` header and FHIR issue code `throttled`.
    #[error("Server busy: {0}")]
    Busy(String),
}

/// The issue carried by [`HtsError::Coded`].
#[derive(Debug, Clone)]
pub struct CodedIssue {
    /// FHIR `OperationOutcome.issue.code`.
    pub code: &'static str,
    /// `http://hl7.org/fhir/tools/CodeSystem/tx-issue-type` code.
    pub tx_code: &'static str,
    /// Human-readable `details.text`.
    pub text: String,
    /// FHIRPath `expression` naming the offending request parameter.
    pub expression: Option<String>,
}

/// The text a response carries in place of the message of an
/// [`HtsError::Internal`] or [`HtsError::StorageError`].
pub const SERVER_FAULT_MESSAGE: &str = "The server could not complete the request because of an internal error. \
     The detail was written to the server log.";

/// The `Retry-After` value, in seconds, sent with [`HtsError::Busy`].
pub const BUSY_RETRY_AFTER_SECS: u64 = 5;

impl HtsError {
    /// Whether this is a server-side fault whose message must not reach a
    /// client: it can carry database driver or connection-pool text.
    pub fn is_server_fault(&self) -> bool {
        matches!(self, HtsError::Internal(_) | HtsError::StorageError(_))
    }

    /// The message to put in a response body.
    ///
    /// [`SERVER_FAULT_MESSAGE`] for a server fault, the variant's own message
    /// otherwise.
    pub fn client_message(&self) -> &str {
        match self {
            HtsError::Internal(_) | HtsError::StorageError(_) => SERVER_FAULT_MESSAGE,
            HtsError::Coded(issue) => issue.text.as_str(),
            HtsError::NotFound(msg)
            | HtsError::NotSupported(msg)
            | HtsError::InvalidRequest(msg)
            | HtsError::VsInvalid(msg)
            | HtsError::Conflict(msg)
            | HtsError::PreconditionFailed(msg)
            | HtsError::TooCostly(msg)
            | HtsError::Busy(msg) => msg,
        }
    }

    /// Writes the withheld message of a server fault to the log at `error`.
    ///
    /// Does nothing for the other variants. The event is recorded inside the
    /// current request span, which names the method and path.
    pub fn log_server_fault(&self) {
        if self.is_server_fault() {
            tracing::error!(error = %self, "HTS request failed with a server fault");
        }
    }

    /// The `too-costly` error for an expansion of `total` codes over `limit`.
    ///
    /// `subject` names what was expanded (`"ValueSet expansion"`,
    /// `"Implicit ValueSet expansion"`). The limit in force is
    /// `HTS_MAX_EXPANSION_SIZE` unless the request moved it with the
    /// `X-TOO-COSTLY-THRESHOLD` header, which can raise it no further than
    /// `HTS_MAX_EXPANSION_SIZE_CEILING`, so the message names both settings.
    pub fn expansion_too_costly(subject: &str, total: impl std::fmt::Display, limit: u32) -> Self {
        HtsError::TooCostly(format!(
            "{subject} contains {total} codes which exceeds the server limit of {limit} \
             (HTS_MAX_EXPANSION_SIZE; the X-TOO-COSTLY-THRESHOLD header can move it \
             for one request, up to HTS_MAX_EXPANSION_SIZE_CEILING)"
        ))
    }

    /// Whether this is the refusal of an expansion for its size: more codes
    /// (or hierarchy entries) than the limit in force.
    ///
    /// `$expand` reports these in tx.fhir.org's wording ("… expansion has too
    /// many codes to produce (>N)"). Every other `too-costly` refusal — the
    /// hierarchy-term budget of a compose, the hierarchy depth bound, an
    /// abandoned request — keeps its own message, which names the real
    /// reason.
    pub fn is_expansion_size_refusal(&self) -> bool {
        match self {
            HtsError::TooCostly(msg) => {
                msg.contains("exceeds the server limit of")
                    || msg.contains("more than the limit of")
                    || msg.contains("too many codes to produce")
            }
            _ => false,
        }
    }

    /// An [`HtsError::Coded`] error.
    pub fn coded(
        code: &'static str,
        tx_code: &'static str,
        text: impl Into<String>,
        expression: Option<&str>,
    ) -> Self {
        HtsError::Coded(Box::new(CodedIssue {
            code,
            tx_code,
            text: text.into(),
            expression: expression.map(str::to_owned),
        }))
    }

    /// The HTTP status this error is reported with.
    pub fn status(&self) -> StatusCode {
        match self {
            HtsError::NotFound(_) => StatusCode::NOT_FOUND,
            HtsError::NotSupported(_) => StatusCode::NOT_IMPLEMENTED,
            HtsError::InvalidRequest(_) | HtsError::VsInvalid(_) | HtsError::Coded(_) => {
                StatusCode::BAD_REQUEST
            }
            HtsError::Internal(_) | HtsError::StorageError(_) => StatusCode::INTERNAL_SERVER_ERROR,
            HtsError::Conflict(_) => StatusCode::CONFLICT,
            HtsError::PreconditionFailed(_) => StatusCode::PRECONDITION_FAILED,
            HtsError::TooCostly(_) => StatusCode::UNPROCESSABLE_ENTITY,
            HtsError::Busy(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    /// The FHIR `OperationOutcome` this error is reported as — the response
    /// body of a failed operation, and the resource of a failed batch entry.
    pub fn to_operation_outcome(&self) -> serde_json::Value {
        if let HtsError::TooCostly(msg) = self {
            // The IG `big/expand-no-limit-outcome` fixture expects the
            // `operationoutcome-message-id` extension `VALUESET_TOO_COSTLY`
            // (optional for tx.fhir.org) and, like every issue, a
            // `tx-issue-type` coding (`too-costly`) in `details`.
            return json!({
                "resourceType": "OperationOutcome",
                "issue": [{
                    "extension": [{
                        "url": "http://hl7.org/fhir/StructureDefinition/operationoutcome-message-id",
                        "valueString": "VALUESET_TOO_COSTLY",
                    }],
                    "severity": "error",
                    "code": "too-costly",
                    "details": {
                        "coding": [{
                            "system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                            "code": "too-costly",
                        }],
                        "text": msg,
                    },
                }]
            });
        }

        // (FHIR-issue-code, tx-issue-type, text, expression)
        // The FHIR issue `code` and the `tx-issue-type` coding usually differ
        // only in vocabulary: a malformed request is `invalid` / `invalid-data`
        // (tx-issue-type has no `invalid` code), a bad ValueSet definition is
        // `invalid` / `vs-invalid`.
        let (code, tx_issue_type, text, expression): (&str, &str, &str, Option<&str>) = match self {
            HtsError::NotFound(msg) => ("not-found", "not-found", msg.as_str(), None),
            HtsError::NotSupported(msg) => ("not-supported", "not-supported", msg.as_str(), None),
            HtsError::InvalidRequest(msg) => ("invalid", "invalid-data", msg.as_str(), None),
            HtsError::VsInvalid(msg) => ("invalid", "vs-invalid", msg.as_str(), None),
            // The detail is logged (`log_server_fault`), never sent (#3353).
            HtsError::Internal(_) | HtsError::StorageError(_) => {
                ("exception", "exception", SERVER_FAULT_MESSAGE, None)
            }
            HtsError::Conflict(msg) | HtsError::PreconditionFailed(msg) => {
                ("conflict", "conflict", msg.as_str(), None)
            }
            HtsError::Coded(issue) => (
                issue.code,
                issue.tx_code,
                issue.text.as_str(),
                issue.expression.as_deref(),
            ),
            HtsError::TooCostly(_) => unreachable!("handled above"),
            HtsError::Busy(msg) => ("throttled", "throttled", msg.as_str(), None),
        };

        // The message goes in `details.text` only, with the tx-issue-type
        // coding beside it. The HL7 IG validator strips issues that have
        // `diagnostics` but no `details`, and on some operations
        // (CodeSystem/$validate-code) rejects a `diagnostics` that
        // duplicates `details.text`.
        let mut issue = json!({
            "severity": "error",
            "code": code,
            "details": {
                "coding": [{
                    "system": "http://hl7.org/fhir/tools/CodeSystem/tx-issue-type",
                    "code": tx_issue_type,
                }],
                "text": text,
            },
        });
        if let Some(expr) = expression {
            issue["expression"] = json!([expr]);
        }
        if let HtsError::NotFound(msg) = self {
            let id = if msg.starts_with("Unable to find included value set '") {
                Some("VS_EXP_IMPORT_UNK_PINNED")
            } else if msg.starts_with("The System URI could not be determined for the code '")
                && msg.ends_with("it includes could not be found")
            {
                Some("UNABLE_TO_INFER_CODESYSTEM_UNKNOWN_SYSTEM")
            } else {
                None
            };
            if let Some(id) = id {
                issue["extension"] = json!([{
                    "url": "http://hl7.org/fhir/StructureDefinition/operationoutcome-message-id",
                    "valueString": id,
                }]);
            }
        }
        json!({"resourceType": "OperationOutcome", "issue": [issue]})
    }
}

/// Converts an [`HtsError`] into an Axum HTTP response: the
/// [`HtsError::status`] with the [`HtsError::to_operation_outcome`] body.
impl IntoResponse for HtsError {
    fn into_response(self) -> Response {
        self.log_server_fault();
        let mut response = (self.status(), Json(self.to_operation_outcome())).into_response();
        if matches!(self, HtsError::Busy(_)) {
            response
                .headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from(BUSY_RETRY_AFTER_SECS));
        }
        response
    }
}

#[cfg(test)]
mod outcome_tests {
    use super::*;

    fn tx_code(e: &HtsError) -> String {
        e.to_operation_outcome()["issue"][0]["details"]["coding"][0]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// Every error issue carries a tx-issue-type coding from that code
    /// system (tx-ecosystem: "every issue is expected to carry both").
    #[test]
    fn every_error_carries_a_tx_issue_type() {
        assert_eq!(
            tx_code(&HtsError::InvalidRequest("x".into())),
            "invalid-data"
        );
        assert_eq!(tx_code(&HtsError::VsInvalid("x".into())), "vs-invalid");
        assert_eq!(tx_code(&HtsError::NotFound("x".into())), "not-found");
        assert_eq!(tx_code(&HtsError::TooCostly("x".into())), "too-costly");
        let coded = HtsError::coded("code-invalid", "invalid-code", "x", Some("codeA"));
        assert_eq!(tx_code(&coded), "invalid-code");
        assert_eq!(coded.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            coded.to_operation_outcome()["issue"][0]["expression"],
            json!(["codeA"])
        );
        // The text is in details.text only (no duplicate `diagnostics`).
        assert!(
            coded.to_operation_outcome()["issue"][0]
                .get("diagnostics")
                .is_none()
        );
    }

    #[test]
    fn server_faults_are_withheld_and_busy_is_a_retryable_503() {
        let storage = HtsError::StorageError("connection lost to 10.0.0.5".into());
        assert_eq!(storage.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let text = storage.to_operation_outcome()["issue"][0]["details"]["text"].clone();
        assert_eq!(text, SERVER_FAULT_MESSAGE);
        assert_eq!(storage.client_message(), SERVER_FAULT_MESSAGE);
        let busy = HtsError::Busy("too many expansions".into()).into_response();
        assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            busy.headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok()),
            Some(BUSY_RETRY_AFTER_SECS.to_string().as_str())
        );
    }

    /// The refusals for size `$expand` rewords, and the other too-costly
    /// refusals that keep their own reason. Each message is the one its
    /// producer writes (`expansion_too_costly`, the SQLite and PostgreSQL
    /// expansion caps, `operations::expand`'s implicit-set cap; the compose
    /// budget, the closure cap, an abandoned request).
    #[test]
    fn only_size_refusals_are_expansion_size_refusals() {
        for size in [
            HtsError::expansion_too_costly("ValueSet expansion", 20, 10),
            HtsError::TooCostly(
                "ValueSet expansion contains 20 codes which exceeds the server limit of 10 \
                 (set HTS_MAX_EXPANSION_SIZE to raise it)"
                    .into(),
            ),
            HtsError::TooCostly(
                "The value set 'http://x/vs' has 20 codes, more than the limit of 10".into(),
            ),
            // A stored expansion's cap (`stored_expansion`).
            HtsError::TooCostly(
                "The value set expansion has too many codes to produce (>10)".into(),
            ),
        ] {
            assert!(size.is_expansion_size_refusal(), "{size}");
        }
        let half = json!({"property": "constraint", "op": "=",
                          "value": vec!["<< 1"; 600].join(" OR ")});
        let over_budget = json!({"include": [{"system": "s", "filter": [half.clone(), half]}]});
        for other in [
            crate::ecl::check_compose_focus_budget(&over_budget).unwrap_err(),
            HtsError::TooCostly(
                "$closure accepts at most 1000 concepts per request, got 1001".into(),
            ),
            HtsError::TooCostly(
                "the request was abandoned before its database work finished".into(),
            ),
            HtsError::NotFound("exceeds the server limit of".into()),
        ] {
            assert!(!other.is_expansion_size_refusal(), "{other}");
        }
    }
}
