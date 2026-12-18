//! Attachment content checks (HL7 validator): `data` must be valid base64,
//! and a stated `size` / `hash` (SHA-1, base64) must match the decoded
//! data.

use super::errors::ErrorKind;
use super::walk::WalkCtx;
use base64::Engine;
use serde_json::Value;
use sha1::{Digest, Sha1};

/// Check an Attachment's `data` against its `size` and `hash`.
pub(super) fn check_attachment(
    ctx: &mut WalkCtx<'_>,
    attachment: &serde_json::Map<String, Value>,
    max_size: Option<u64>,
) {
    let Some(data) = attachment.get("data").and_then(Value::as_str) else {
        return;
    };
    let compact: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    let decoded = match base64::engine::general_purpose::STANDARD.decode(compact.as_bytes()) {
        Ok(bytes) => bytes,
        Err(e) => {
            // Characters outside the alphabet are the base64Binary
            // primitive's own (regex) error; malformed padding or length
            // inside the alphabet is reported here.
            // (So is a length that is no multiple of 4.)
            let alphabet = compact.len().is_multiple_of(4)
                && compact
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='));
            if alphabet {
                ctx.error(
                    ErrorKind::PrimitiveValue,
                    format!("The base64 content in the data element is not valid base64: {e}"),
                );
            }
            return;
        }
    };
    // The profile's `maxSize` extension caps the content.
    if let Some(max) = max_size
        && decoded.len() as u64 > max
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            format!(
                "Attachment size is {} bytes which exceeds the stated limit of {max} bytes",
                decoded.len()
            ),
        );
    }
    // `unsignedInt` up to R4B, `integer64` (a JSON string) from R5.
    if let Some(size) = attachment.get("size").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    }) && size != decoded.len() as u64
    {
        ctx.error(
            ErrorKind::PrimitiveValue,
            format!(
                "Stated Attachment Size {size} does not match actual attachment size {}",
                decoded.len()
            ),
        );
    }
    if let Some(hash) = attachment.get("hash").and_then(Value::as_str) {
        let actual = base64::engine::general_purpose::STANDARD.encode(Sha1::digest(&decoded));
        if hash != actual {
            ctx.error(
                ErrorKind::PrimitiveValue,
                format!(
                    "The hash of the data did not match the data (stated: '{hash}', actual: '{actual}')"
                ),
            );
        }
    }
}
