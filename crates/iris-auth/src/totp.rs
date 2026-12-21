//! TOTP (RFC 6238) MFA: secret generation, provisioning URI, and verification
//! (spec FR-002).

use iris_core::DomainError;
use totp_rs::{Algorithm, Secret, TOTP};

const DIGITS: usize = 6;
const SKEW: u8 = 1;
const STEP: u64 = 30;

/// Generate a new base32-encoded TOTP secret.
#[must_use]
pub fn generate_secret() -> String {
    Secret::generate_secret().to_encoded().to_string()
}

fn totp_from(secret_b32: &str) -> Result<TOTP, DomainError> {
    let bytes = Secret::Encoded(secret_b32.to_string())
        .to_bytes()
        .map_err(|e| DomainError::validation(format!("invalid TOTP secret: {e}")))?;
    // The `otpauth` feature requires issuer/account_name; they do not affect
    // code generation/verification, so fixed placeholders are fine here.
    TOTP::new(
        Algorithm::SHA1,
        DIGITS,
        SKEW,
        STEP,
        bytes,
        Some("iris-rs".to_string()),
        "iris".to_string(),
    )
    .map_err(|e| DomainError::internal(format!("totp init: {e}")))
}

/// Build the `otpauth://` provisioning URI for authenticator apps.
#[must_use]
pub fn provisioning_uri(secret_b32: &str, issuer: &str, account: &str) -> String {
    let enc = |s: &str| s.replace(' ', "%20").replace(':', "%3A");
    format!(
        "otpauth://totp/{issuer}:{account}?secret={secret_b32}&issuer={issuer}&algorithm=SHA1&digits={DIGITS}&period={STEP}",
        issuer = enc(issuer),
        account = enc(account),
    )
}

/// Verify a 6-digit TOTP `code` against `secret_b32` at the current time.
///
/// # Errors
/// Returns a validation error if the secret is malformed.
pub fn verify(secret_b32: &str, code: &str) -> Result<bool, DomainError> {
    let totp = totp_from(secret_b32)?;
    Ok(totp.check_current(code).unwrap_or(false))
}

/// Compute the current code for `secret_b32` (used by tests and for self-checks).
///
/// # Errors
/// Returns an error if the secret is malformed or the clock is before the epoch.
pub fn current_code(secret_b32: &str) -> Result<String, DomainError> {
    let totp = totp_from(secret_b32)?;
    totp.generate_current()
        .map_err(|e| DomainError::internal(format!("totp now: {e}")))
}
