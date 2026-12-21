//! Session extraction + server-side RBAC enforcement (spec FR-006, FR-005).
//!
//! `AuthUser` is an axum extractor: it reads the bearer session token, verifies
//! it, and yields the caller's claims. When `auth.dev_bypass` is enabled it
//! short-circuits to a synthetic owner (LOCAL DEV ONLY) — defaulting OFF.
//! Handlers call [`AuthUser::require`] with the route's required permission.

use async_trait::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use iris_auth::{verify_session, SessionClaims};
use iris_core::{DomainError, Permission, PermissionSet};

use crate::error::ApiError;
use crate::state::AppState;

/// An authenticated caller.
#[derive(Debug, Clone)]
pub struct AuthUser(pub SessionClaims);

impl AuthUser {
    /// Enforce that this caller holds `required`, else `PermissionDenied`.
    ///
    /// # Errors
    /// Returns a `PermissionDenied` [`DomainError`] when the permission is absent.
    pub fn require(&self, required: Permission) -> Result<(), DomainError> {
        PermissionSet::from_strings(&self.0.perms).authorize(required)
    }

    /// Whether MFA has been completed for this session.
    #[must_use]
    pub fn mfa_completed(&self) -> bool {
        self.0.mfa
    }
}

fn dev_owner() -> SessionClaims {
    SessionClaims {
        sub: "dev-bypass".into(),
        email: "dev@localhost".into(),
        roles: vec!["owner".into()],
        perms: vec!["*".into()],
        mfa: true,
        iat: 0,
        exp: usize::MAX,
    }
}

fn bearer(parts: &Parts) -> Result<String, DomainError> {
    let header = parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| DomainError::unauthenticated("missing Authorization header"))?;
    let token = header
        .strip_prefix("Bearer ")
        .or_else(|| header.strip_prefix("bearer "))
        .ok_or_else(|| DomainError::unauthenticated("expected Bearer token"))?;
    Ok(token.trim().to_string())
}

#[async_trait]
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if state.dev_bypass() {
            return Ok(AuthUser(dev_owner()));
        }
        let token = bearer(parts)?;
        let claims = verify_session(state.session_secret(), &token)?;
        Ok(AuthUser(claims))
    }
}
