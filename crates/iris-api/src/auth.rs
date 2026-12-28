//! Session extraction + server-side RBAC enforcement (spec FR-006, FR-005).
//!
//! `AuthUser` is an axum extractor: it reads the bearer session token, verifies
//! it, and yields the caller's claims. When `auth.dev_bypass` is enabled it
//! short-circuits to a synthetic owner (LOCAL DEV ONLY) — defaulting OFF.
//! Instead of a session there can be an API key (spec 025), which acts as its user.
//! Handlers call [`AuthUser::require`] with the route's required permission.

use std::time::Duration;

use async_trait::async_trait;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use iris_auth::{verify_session, SessionClaims};
use iris_core::{DomainError, ErrorKind, Permission, PermissionSet};
use uuid::Uuid;

use crate::error::ApiError;
use crate::key_audit::{self, KeyRef};
use crate::state::AppState;

/// An authenticated caller.
#[derive(Debug, Clone)]
pub struct AuthUser(pub SessionClaims, pub Option<KeyRef>);

impl AuthUser {
    /// Enforce that this caller holds `required`, else `PermissionDenied`.
    ///
    /// # Errors
    /// Returns a `PermissionDenied` [`DomainError`] when the permission is absent.
    pub fn require(&self, required: Permission) -> Result<(), DomainError> {
        PermissionSet::from_strings(&self.0.perms).authorize(required)
    }

    /// The id of this caller, who must have logged in. A leaked API key must not be
    /// enough to take over the account.
    ///
    /// # Errors
    /// `PermissionDenied` with an API key.
    pub fn require_login(&self) -> Result<Uuid, DomainError> {
        if self.1.is_some() {
            return Err(DomainError::of(
                ErrorKind::PermissionDenied,
                "this needs a login, not an API key",
            ));
        }
        Uuid::parse_str(&self.0.sub).map_err(|_| DomainError::unauthenticated("invalid subject"))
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

async fn by_key(state: &AppState, key: &str) -> Result<AuthUser, ApiError> {
    let hash = iris_auth::hash_api_key(key);
    let Some(found) = state.services()?.api_keys.authenticate(&hash).await? else {
        tracing::warn!("a request with an invalid API key was refused");
        return Err(DomainError::unauthenticated("invalid API key").into());
    };
    let key = KeyRef {
        id: found.key_id,
        name: found.key_name,
    };
    key_audit::note(&key);
    let claims = SessionClaims::new(
        found.user_id.to_string(),
        found.email,
        found.roles,
        found.permissions,
        true,
        Duration::ZERO,
    );
    Ok(AuthUser(claims, Some(key)))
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
            return Ok(AuthUser(dev_owner(), None));
        }
        let token = bearer(parts)?;
        if iris_auth::is_api_key(&token) {
            return by_key(state, &token).await;
        }
        let claims = verify_session(state.session_secret(), &token)?;
        // The token between password and code is for `/auth/mfa/verify` only. Otherwise
        // the password would be enough to enroll MFA anew.
        if !claims.mfa {
            return Err(DomainError::unauthenticated("the MFA code is missing").into());
        }
        Ok(AuthUser(claims, None))
    }
}
