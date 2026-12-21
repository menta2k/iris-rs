//! Password hashing with Argon2id (constitution Principle VIII).

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use iris_core::DomainError;
use rand::rngs::OsRng;

/// Hash a plaintext password into a PHC string suitable for storage.
///
/// # Errors
/// Returns an internal error if hashing fails.
pub fn hash_password(plaintext: &str) -> Result<String, DomainError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(plaintext.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| DomainError::internal(format!("password hash: {e}")))
}

/// Verify a plaintext password against a stored PHC hash. Returns `false` for a
/// mismatch; an error only if the stored hash is malformed.
///
/// # Errors
/// Returns an internal error if the stored hash cannot be parsed.
pub fn verify_password(plaintext: &str, phc_hash: &str) -> Result<bool, DomainError> {
    let parsed = PasswordHash::new(phc_hash)
        .map_err(|e| DomainError::internal(format!("bad stored hash: {e}")))?;
    Ok(Argon2::default()
        .verify_password(plaintext.as_bytes(), &parsed)
        .is_ok())
}
