//! `iris-auth` — password hashing (Argon2id), TOTP MFA, and signed stateless
//! sessions. The RBAC *enforcement* middleware lives in `iris-api`; this crate
//! provides the primitives.

pub mod api_key;
pub mod password;
pub mod session;
pub mod totp;
pub mod usecase;

pub use api_key::{generate_api_key, hash_api_key, is_api_key, GeneratedKey};
pub use password::{hash_password, verify_password};
pub use session::{issue, verify as verify_session, SessionClaims};
pub use usecase::{validate_password, AuthService, CurrentUserView, LoginResult, MfaEnrollment};
