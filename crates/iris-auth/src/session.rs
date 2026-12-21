//! Signed, stateless sessions (spec FR-001). An HS256-signed token carries the
//! user id, a snapshot of roles/permissions, whether MFA was completed, and an
//! expiry. The signing secret comes from config/env; a tampered or expired token
//! is rejected on verify.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iris_core::DomainError;
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

/// Claims carried by a session token.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionClaims {
    /// User id (subject).
    pub sub: String,
    pub email: String,
    pub roles: Vec<String>,
    /// Permission wire strings (snapshot at issue time).
    pub perms: Vec<String>,
    /// Whether MFA has been completed for this session.
    pub mfa: bool,
    /// Expiry (unix seconds).
    pub exp: usize,
    /// Issued-at (unix seconds).
    pub iat: usize,
}

impl SessionClaims {
    /// Build claims that expire `ttl` from now.
    #[must_use]
    pub fn new(
        sub: impl Into<String>,
        email: impl Into<String>,
        roles: Vec<String>,
        perms: Vec<String>,
        mfa: bool,
        ttl: Duration,
    ) -> Self {
        let now = unix_now();
        Self {
            sub: sub.into(),
            email: email.into(),
            roles,
            perms,
            mfa,
            iat: now,
            exp: now + ttl.as_secs() as usize,
        }
    }
}

fn unix_now() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as usize)
        .unwrap_or(0)
}

/// Sign `claims` into a token with `secret`.
///
/// # Errors
/// Returns an internal error if encoding fails.
pub fn issue(secret: &str, claims: &SessionClaims) -> Result<String, DomainError> {
    encode(
        &Header::new(Algorithm::HS256),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|e| DomainError::internal(format!("session encode: {e}")))
}

/// Verify a token and return its claims. Rejects tampered or expired tokens.
///
/// # Errors
/// Returns an unauthenticated error if the token is invalid or expired.
pub fn verify(secret: &str, token: &str) -> Result<SessionClaims, DomainError> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    decode::<SessionClaims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )
    .map(|data| data.claims)
    .map_err(|e| DomainError::unauthenticated(format!("invalid session: {e}")))
}
