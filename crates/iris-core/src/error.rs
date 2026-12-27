//! The domain error type, transport-agnostic. `iris-api` maps [`ErrorKind`] to
//! HTTP status codes; `iris-core` itself knows nothing about HTTP (Principle VI).

use std::fmt;

/// Stable, machine-readable error kinds. The API layer maps these to HTTP
/// statuses and the wire `error.code` string (spec FR-049).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Input failed validation at a boundary → 400 `VALIDATION`.
    Validation,
    /// No authenticated session → 401 `UNAUTHENTICATED`.
    Unauthenticated,
    /// Authenticated but missing a required permission → 403 `PERMISSION_DENIED`.
    PermissionDenied,
    /// Target not found → 404 `NOT_FOUND`.
    NotFound,
    /// State conflict (e.g. unique violation, optimistic-lock) → 409 `CONFLICT`.
    Conflict,
    /// A dependency (DB, Redis, MTA, external API) failed → 502/503 `DEPENDENCY`.
    Dependency,
    /// The request is fine but can never succeed → 422 `REJECTED`.
    Rejected,
    /// A system that was asked to act answered with an error → 502 `UPSTREAM`.
    Upstream,
    /// An unexpected internal error → 500 `INTERNAL`.
    Internal,
}

impl ErrorKind {
    /// The canonical wire code string for this kind.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            ErrorKind::Validation => "VALIDATION",
            ErrorKind::Unauthenticated => "UNAUTHENTICATED",
            ErrorKind::PermissionDenied => "PERMISSION_DENIED",
            ErrorKind::NotFound => "NOT_FOUND",
            ErrorKind::Conflict => "CONFLICT",
            ErrorKind::Dependency => "DEPENDENCY",
            ErrorKind::Rejected => "REJECTED",
            ErrorKind::Upstream => "UPSTREAM",
            ErrorKind::Internal => "INTERNAL",
        }
    }
}

/// A domain error: a [`kind`](DomainError::kind) plus a human-readable message
/// and an optional machine-readable `code` override. Never carries secrets.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{code}: {message}")]
pub struct DomainError {
    kind: ErrorKind,
    /// Wire code; defaults to `kind.code()` but may be a more specific slug.
    pub code: String,
    pub message: String,
    /// More for programs, e.g. what exactly is in the way. Never secrets.
    pub details: Option<Box<serde_json::Value>>,
}

impl DomainError {
    #[must_use]
    pub fn new(kind: ErrorKind, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind,
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    /// Construct with the kind's default code.
    #[must_use]
    pub fn of(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            code: kind.code().to_string(),
            message: message.into(),
            details: None,
        }
    }

    #[must_use]
    pub fn with_details(self, details: serde_json::Value) -> Self {
        Self {
            details: Some(Box::new(details)),
            ..self
        }
    }

    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    // Ergonomic constructors ------------------------------------------------
    #[must_use]
    pub fn validation(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Validation, message)
    }
    #[must_use]
    pub fn unauthenticated(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Unauthenticated, message)
    }
    #[must_use]
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::NotFound, message)
    }
    #[must_use]
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Conflict, message)
    }
    #[must_use]
    pub fn dependency(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Dependency, message)
    }
    #[must_use]
    pub fn rejected(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Rejected, message)
    }
    #[must_use]
    pub fn upstream(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Upstream, message)
    }
    #[must_use]
    pub fn internal(message: impl Into<String>) -> Self {
        Self::of(ErrorKind::Internal, message)
    }
}

/// Convenience alias used across the workspace.
pub type DomainResult<T> = Result<T, DomainError>;

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_codes_are_stable() {
        assert_eq!(ErrorKind::Validation.code(), "VALIDATION");
        assert_eq!(ErrorKind::Unauthenticated.code(), "UNAUTHENTICATED");
        assert_eq!(ErrorKind::PermissionDenied.code(), "PERMISSION_DENIED");
        assert_eq!(ErrorKind::NotFound.code(), "NOT_FOUND");
        assert_eq!(ErrorKind::Conflict.code(), "CONFLICT");
        assert_eq!(ErrorKind::Dependency.code(), "DEPENDENCY");
        assert_eq!(ErrorKind::Rejected.code(), "REJECTED");
        assert_eq!(ErrorKind::Upstream.code(), "UPSTREAM");
        assert_eq!(ErrorKind::Internal.code(), "INTERNAL");
    }

    #[test]
    fn constructors_set_kind_and_default_code() {
        let e = DomainError::validation("bad");
        assert_eq!(e.kind(), ErrorKind::Validation);
        assert_eq!(e.code, "VALIDATION");
        assert_eq!(e.message, "bad");
        assert!(format!("{e}").contains("VALIDATION"));

        assert_eq!(DomainError::not_found("x").kind(), ErrorKind::NotFound);
        assert_eq!(DomainError::conflict("x").kind(), ErrorKind::Conflict);
        assert_eq!(
            DomainError::unauthenticated("x").kind(),
            ErrorKind::Unauthenticated
        );
        assert_eq!(DomainError::dependency("x").kind(), ErrorKind::Dependency);
        assert_eq!(DomainError::internal("x").kind(), ErrorKind::Internal);
    }

    #[test]
    fn explicit_code_override_is_kept() {
        let e = DomainError::new(ErrorKind::Conflict, "DUPLICATE_DOMAIN", "exists");
        assert_eq!(e.code, "DUPLICATE_DOMAIN");
        assert_eq!(e.kind(), ErrorKind::Conflict);
    }
}
