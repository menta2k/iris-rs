//! Authentication & MFA use cases (US1, spec FR-001…FR-009).
//!
//! `AuthService` composes the identity repositories, the secret cipher, and the
//! session signer into the operations the API exposes. It owns the security
//! rules: constant-ish failure for bad credentials, MFA step-up, last-owner
//! safety, and audit of every attempt.

use std::sync::Arc;
use std::time::Duration;

use iris_core::repo::{NewAuditEntry, NewUser};
use iris_core::{
    role, AuditRepository, DomainError, DomainResult, ErrorKind, RoleRepository, UserCredentials,
    UserRepository,
};
use iris_secrets::Cipher;
use uuid::Uuid;

use crate::password::{hash_password, verify_password};
use crate::session::{issue, verify as verify_session, SessionClaims};
use crate::totp;

const ISSUER: &str = "iris-rs";

/// Outcome of a password login (step 1).
#[derive(Debug, Clone)]
pub enum LoginResult {
    /// Login complete; `token` is a full session.
    Complete { token: String },
    /// A second factor is required; pass `mfa_token` + the TOTP code to `verify_mfa`.
    MfaRequired { mfa_token: String },
}

/// Current-user view (safe to serialize).
#[derive(Debug, Clone)]
pub struct CurrentUserView {
    pub id: String,
    pub email: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
}

/// MFA enrollment material handed to the client once.
#[derive(Debug, Clone)]
pub struct MfaEnrollment {
    pub secret: String,
    pub otpauth_uri: String,
}

/// Composed authentication service.
#[derive(Clone)]
pub struct AuthService {
    users: Arc<dyn UserRepository>,
    roles: Arc<dyn RoleRepository>,
    audit: Arc<dyn AuditRepository>,
    cipher: Cipher,
    session_secret: String,
    session_ttl: Duration,
    mfa_token_ttl: Duration,
}

impl std::fmt::Debug for AuthService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthService")
            .field("session_ttl", &self.session_ttl)
            .finish_non_exhaustive()
    }
}

impl AuthService {
    #[must_use]
    pub fn new(
        users: Arc<dyn UserRepository>,
        roles: Arc<dyn RoleRepository>,
        audit: Arc<dyn AuditRepository>,
        cipher: Cipher,
        session_secret: String,
        session_ttl: Duration,
    ) -> Self {
        Self {
            users,
            roles,
            audit,
            cipher,
            session_secret,
            session_ttl,
            mfa_token_ttl: Duration::from_secs(300),
        }
    }

    /// The shared secret cipher (for encrypting other at-rest secrets, e.g. DKIM
    /// private keys). Reusing one key keeps secret management centralized.
    #[must_use]
    pub fn cipher(&self) -> &Cipher {
        &self.cipher
    }

    async fn audit(&self, entry: NewAuditEntry) {
        if let Err(e) = self.audit.record(entry).await {
            tracing::error!("audit write failed: {e}");
        }
    }

    async fn resolve_perms(&self, roles: &[String]) -> DomainResult<Vec<String>> {
        self.roles.permissions_for_roles(roles).await
    }

    async fn issue_full(&self, creds: &UserCredentials) -> DomainResult<String> {
        let perms = self.resolve_perms(&creds.roles).await?;
        let claims = SessionClaims::new(
            creds.id.to_string(),
            creds.email.clone(),
            creds.roles.clone(),
            perms,
            true,
            self.session_ttl,
        );
        issue(&self.session_secret, &claims)
    }

    /// Password login (step 1). Returns either a complete session or an MFA challenge.
    pub async fn login(&self, email: &str, password: &str) -> DomainResult<LoginResult> {
        let creds = self.users.credentials_by_email(email).await?;
        let unauth = || DomainError::unauthenticated("invalid credentials");

        // Verify against a real or a dummy hash either way to avoid user enumeration.
        let (ok, creds) = match creds {
            Some(c) if c.enabled => (
                verify_password(password, &c.password_hash).unwrap_or(false),
                Some(c),
            ),
            _ => {
                let _ = verify_password(password, DUMMY_HASH);
                (false, None)
            }
        };

        let Some(creds) = creds.filter(|_| ok) else {
            self.audit(NewAuditEntry {
                actor_user_id: None,
                actor_email: Some(email.to_string()),
                action: "auth.login".into(),
                target_type: None,
                target_id: None,
                success: false,
                detail: serde_json::json!({ "reason": "invalid_credentials" }),
                request_id: None,
            })
            .await;
            return Err(unauth());
        };

        if creds.mfa_confirmed {
            // Step-up: issue a short-lived pre-auth token (mfa = false).
            let claims = SessionClaims::new(
                creds.id.to_string(),
                creds.email.clone(),
                vec![],
                vec![],
                false,
                self.mfa_token_ttl,
            );
            let mfa_token = issue(&self.session_secret, &claims)?;
            self.audit(NewAuditEntry {
                actor_user_id: Some(creds.id),
                actor_email: Some(creds.email.clone()),
                action: "auth.login.step1".into(),
                target_type: None,
                target_id: None,
                success: true,
                detail: serde_json::json!({ "mfa_required": true }),
                request_id: None,
            })
            .await;
            return Ok(LoginResult::MfaRequired { mfa_token });
        }

        let token = self.issue_full(&creds).await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(creds.id),
            actor_email: Some(creds.email.clone()),
            action: "auth.login".into(),
            target_type: None,
            target_id: None,
            success: true,
            detail: serde_json::json!({ "mfa_required": false }),
            request_id: None,
        })
        .await;
        Ok(LoginResult::Complete { token })
    }

    /// MFA verify (step 2): exchange the pre-auth token + TOTP code for a session.
    pub async fn verify_mfa(&self, mfa_token: &str, code: &str) -> DomainResult<String> {
        let claims = verify_session(&self.session_secret, mfa_token)?;
        if claims.mfa {
            return Err(DomainError::validation("not an MFA step-up token"));
        }
        let id = parse_id(&claims.sub)?;
        let creds = self
            .users
            .credentials_by_id(id)
            .await?
            .filter(|c| c.enabled)
            .ok_or_else(|| DomainError::unauthenticated("invalid session"))?;

        let secret_enc = creds
            .mfa_secret_enc
            .as_ref()
            .filter(|_| creds.mfa_confirmed)
            .ok_or_else(|| DomainError::validation("MFA not enrolled"))?;
        let secret = self.cipher.decrypt_str(secret_enc)?;

        if !totp::verify(&secret, code)? {
            self.audit(NewAuditEntry {
                actor_user_id: Some(creds.id),
                actor_email: Some(creds.email.clone()),
                action: "auth.mfa.verify".into(),
                target_type: None,
                target_id: None,
                success: false,
                detail: serde_json::json!({}),
                request_id: None,
            })
            .await;
            return Err(DomainError::unauthenticated("invalid MFA code"));
        }

        let token = self.issue_full(&creds).await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(creds.id),
            actor_email: Some(creds.email.clone()),
            action: "auth.mfa.verify".into(),
            target_type: None,
            target_id: None,
            success: true,
            detail: serde_json::json!({}),
            request_id: None,
        })
        .await;
        Ok(token)
    }

    /// Current user, with roles/permissions re-resolved from the database.
    pub async fn current_user(&self, user_id: &str) -> DomainResult<CurrentUserView> {
        let id = parse_id(user_id)?;
        let user = self
            .users
            .get(id)
            .await?
            .ok_or_else(|| DomainError::not_found("user not found"))?;
        let permissions = self.resolve_perms(&user.roles).await?;
        Ok(CurrentUserView {
            id: user.id.to_string(),
            email: user.email,
            roles: user.roles,
            permissions,
        })
    }

    /// Change the caller's own password (verifies the current one first).
    pub async fn change_password(
        &self,
        user_id: &str,
        current: &str,
        new: &str,
    ) -> DomainResult<()> {
        validate_password(new)?;
        let id = parse_id(user_id)?;
        let creds = self
            .users
            .credentials_by_id(id)
            .await?
            .ok_or_else(|| DomainError::not_found("user not found"))?;
        if !verify_password(current, &creds.password_hash)? {
            return Err(DomainError::unauthenticated(
                "current password is incorrect",
            ));
        }
        let hash = hash_password(new)?;
        self.users.set_password_hash(id, &hash).await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(id),
            actor_email: Some(creds.email),
            action: "auth.password.change".into(),
            target_type: Some("user".into()),
            target_id: Some(user_id.to_string()),
            success: true,
            detail: serde_json::json!({}),
            request_id: None,
        })
        .await;
        Ok(())
    }

    /// Begin MFA enrollment: generate + store (encrypted) a secret, unconfirmed.
    pub async fn mfa_enroll(&self, user_id: &str) -> DomainResult<MfaEnrollment> {
        let id = parse_id(user_id)?;
        let user = self
            .users
            .get(id)
            .await?
            .ok_or_else(|| DomainError::not_found("user not found"))?;
        let secret = totp::generate_secret();
        let enc = self.cipher.encrypt_str(&secret)?;
        self.users.set_mfa_secret(id, &enc).await?;
        let otpauth_uri = totp::provisioning_uri(&secret, ISSUER, &user.email);
        Ok(MfaEnrollment {
            secret,
            otpauth_uri,
        })
    }

    /// Confirm MFA enrollment with a code from the authenticator.
    pub async fn mfa_confirm(&self, user_id: &str, code: &str) -> DomainResult<()> {
        let id = parse_id(user_id)?;
        let creds = self
            .users
            .credentials_by_id(id)
            .await?
            .ok_or_else(|| DomainError::not_found("user not found"))?;
        let secret_enc = creds
            .mfa_secret_enc
            .as_ref()
            .ok_or_else(|| DomainError::validation("no pending MFA enrollment"))?;
        let secret = self.cipher.decrypt_str(secret_enc)?;
        if !totp::verify(&secret, code)? {
            return Err(DomainError::validation("invalid MFA code"));
        }
        self.users.confirm_mfa(id).await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(id),
            actor_email: Some(creds.email),
            action: "auth.mfa.confirm".into(),
            target_type: None,
            target_id: None,
            success: true,
            detail: serde_json::json!({}),
            request_id: None,
        })
        .await;
        Ok(())
    }

    /// Disable MFA for the caller (requires a valid current code).
    pub async fn mfa_disable(&self, user_id: &str, code: &str) -> DomainResult<()> {
        let id = parse_id(user_id)?;
        let creds = self
            .users
            .credentials_by_id(id)
            .await?
            .ok_or_else(|| DomainError::not_found("user not found"))?;
        let secret_enc = creds
            .mfa_secret_enc
            .as_ref()
            .filter(|_| creds.mfa_confirmed)
            .ok_or_else(|| DomainError::validation("MFA is not enabled"))?;
        let secret = self.cipher.decrypt_str(secret_enc)?;
        if !totp::verify(&secret, code)? {
            return Err(DomainError::unauthenticated("invalid MFA code"));
        }
        self.users.clear_mfa(id).await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(id),
            actor_email: Some(creds.email),
            action: "auth.mfa.disable".into(),
            target_type: None,
            target_id: None,
            success: true,
            detail: serde_json::json!({}),
            request_id: None,
        })
        .await;
        Ok(())
    }

    /// Create the first owner from env **only** when the users table is empty
    /// (spec FR-009). Returns `true` if an owner was created.
    pub async fn ensure_bootstrap_owner(&self, email: &str, password: &str) -> DomainResult<bool> {
        if self.users.count().await? > 0 {
            return Ok(false);
        }
        validate_password(password)?;
        let hash = hash_password(password)?;
        let user = self
            .users
            .create(NewUser {
                email: email.to_ascii_lowercase(),
                password_hash: hash,
                enabled: true,
                roles: vec![role::OWNER.to_string()],
            })
            .await?;
        self.audit(NewAuditEntry {
            actor_user_id: Some(user.id),
            actor_email: Some(user.email.clone()),
            action: "auth.bootstrap_owner".into(),
            target_type: Some("user".into()),
            target_id: Some(user.id.to_string()),
            success: true,
            detail: serde_json::json!({}),
            request_id: None,
        })
        .await;
        tracing::info!(email = %user.email, "bootstrapped first owner");
        Ok(true)
    }
}

fn parse_id(s: &str) -> DomainResult<Uuid> {
    Uuid::parse_str(s).map_err(|_| DomainError::of(ErrorKind::Unauthenticated, "invalid subject"))
}

/// Minimal password policy enforced at the boundary (spec security-by-default).
pub fn validate_password(pw: &str) -> DomainResult<()> {
    if pw.chars().count() < 12 {
        return Err(DomainError::validation(
            "password must be at least 12 characters",
        ));
    }
    Ok(())
}

// A fixed argon2id hash of a random string, used to equalize timing for unknown
// users. Never matches a real password.
const DUMMY_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHRzb21lc2FsdA$QWx3YXlzRmFpbHNUb01hdGNoVmFsdWVIZXJl";

#[cfg(test)]
mod tests {
    use super::validate_password;

    #[test]
    fn user_password_minimum_counts_unicode_scalars_and_preserves_spaces() {
        assert!(validate_password(&"🔑".repeat(11)).is_err());
        assert!(validate_password(&"🔑".repeat(12)).is_ok());
        assert!(validate_password(" 1234567890 ").is_ok());
    }
}
