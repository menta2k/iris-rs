//! Injection endpoints (US8): admin credential CRUD (`injection:*`, password
//! never returned) and `/api/v1/inject`, which authenticates a managed credential and
//! hands the message to KumoMTA. GreenArrow's format is in [`super::greenarrow`].

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::repo::NewInjectionCredential;
use iris_core::{DomainError, DomainResult, InjectionCredential, Permission};
use iris_mta::{sender_from_header, Receipt, Submission};
use iris_selftest::report::{CheckCategory, CheckResult};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::integrations::mark_simulated;
use crate::state::{AppState, Services};

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

fn cred_json(c: &iris_core::InjectionCredential) -> Value {
    // NOTE: password intentionally absent.
    json!({
        "id": c.id, "name": c.name, "username": c.username,
        "enabled": c.enabled, "max_recipients": c.max_recipients,
    })
}

/// The injection port of this node, for Self Test, if it has one.
pub(crate) fn check(svc: &Services) -> Option<CheckResult> {
    let observed = Some(format!("listens on {}", svc.injection_address.as_ref()?));
    let (category, node, name) = (CheckCategory::Services, "This node", "Injection port");
    Some(CheckResult::pass(category, node, name, observed))
}

// ---- Admin CRUD ----

pub async fn list_credentials(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::InjectionRead)?;
    let items = s.services()?.injection.list().await?;
    Ok(Json(
        json!({ "data": items.iter().map(cred_json).collect::<Vec<_>>() }),
    ))
}

const TARGET: &str = "injection_credential";

#[derive(Debug, Deserialize)]
pub struct CredentialBody {
    pub name: String,
    pub username: String,
    pub password: String,
    #[serde(default = "default_max")]
    pub max_recipients: i32,
}
fn default_max() -> i32 {
    1000
}

pub async fn create_credential(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CredentialBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::InjectionWrite)?;
    let svc = s.services()?;
    let password_enc = svc
        .auth
        .cipher()
        .encrypt_str(super::credential_password(&b.password)?)?;
    let c = svc
        .injection
        .create(NewInjectionCredential {
            name: b.name,
            username: b.username,
            password_enc,
            max_recipients: b.max_recipients,
        })
        .await?;
    let detail = json!({ "username": c.username, "max_recipients": c.max_recipients });
    let target = (TARGET, c.id.to_string());
    record_action(svc, &u, "injection_credential.create", target, true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": cred_json(&c) }))))
}

#[derive(Debug, Deserialize)]
pub struct PasswordBody {
    pub password: String,
}

pub async fn set_password(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<PasswordBody>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::InjectionWrite)?;
    let svc = s.services()?;
    let enc = svc
        .auth
        .cipher()
        .encrypt_str(super::credential_password(&b.password)?)?;
    svc.injection.set_password(id(&pid)?, &enc).await?;
    let action = "injection_credential.set_password";
    record_action(svc, &u, action, (TARGET, pid), true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct EnabledBody {
    pub enabled: bool,
}

pub async fn set_enabled(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<EnabledBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::InjectionWrite)?;
    let svc = s.services()?;
    let c = svc.injection.set_enabled(id(&pid)?, b.enabled).await?;
    let detail = json!({ "enabled": b.enabled });
    let action = "injection_credential.set_enabled";
    record_action(svc, &u, action, (TARGET, pid), true, detail).await;
    Ok(Json(json!({ "data": cred_json(&c) })))
}

pub async fn delete_credential(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::InjectionWrite)?;
    let svc = s.services()?;
    svc.injection.delete(id(&pid)?).await?;
    let action = "injection_credential.delete";
    record_action(svc, &u, action, (TARGET, pid), true, json!({})).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---- GreenArrow-compatible injection listener ----

/// The largest accepted request. It is held in memory, also before the
/// credential is checked.
pub const MAX_BODY_BYTES: usize = 25 << 20;

#[derive(Deserialize)]
pub struct InjectBody {
    pub username: String,
    pub password: String,
    /// Addresses.
    #[serde(default)]
    pub recipients: Vec<String>,
    /// Envelope sender. Default: the address in the `From` header.
    #[serde(default)]
    pub sender: Option<String>,
    /// Headers and body.
    #[serde(default)]
    pub message: Option<String>,
}

impl std::fmt::Debug for InjectBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InjectBody")
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

/// Compare without revealing, by how long it takes, how much of it is right.
fn same_secret(a: &str, b: &str) -> bool {
    let (a, b) = (Sha256::digest(a), Sha256::digest(b));
    a.iter().zip(&b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

/// Longer names and passwords are not looked up.
const MAX_LOGIN: usize = 1024;

/// The start of a user name, for the log.
pub(crate) fn shown(username: &str) -> String {
    username.chars().take(64).collect()
}

/// The credential, if user name and password are right and it is enabled.
pub(crate) async fn authenticate(
    svc: &Services,
    username: &str,
    password: &str,
) -> DomainResult<InjectionCredential> {
    let invalid = || DomainError::unauthenticated("invalid or disabled credential");
    if username.len() > MAX_LOGIN || password.len() > MAX_LOGIN {
        return Err(invalid());
    }
    let material = svc
        .injection
        .auth_material(username)
        .await?
        .ok_or_else(invalid)?;
    let expected = svc.auth.cipher().decrypt_str(&material.password_enc)?;
    if !same_secret(&expected, password) || !material.credential.enabled {
        return Err(invalid());
    }
    Ok(material.credential)
}

fn submission(b: InjectBody, credential: &InjectionCredential) -> DomainResult<Submission> {
    if b.recipients.is_empty() {
        return Err(DomainError::validation("recipients are required"));
    }
    let max = usize::try_from(credential.max_recipients).unwrap_or(0);
    if b.recipients.len() > max {
        return Err(DomainError::validation(format!(
            "too many recipients (max {max})"
        )));
    }
    let message = b
        .message
        .filter(|m| !m.trim().is_empty())
        .ok_or_else(|| DomainError::validation("message is required"))?;
    let sender = b
        .sender
        .filter(|s| !s.trim().is_empty())
        .or_else(|| sender_from_header(&message))
        .ok_or_else(|| {
            DomainError::validation("sender is required, or a From header in the message")
        })?;
    Ok(Submission {
        sender,
        recipients: b.recipients,
        message,
        credentials: Some((b.username, b.password)),
    })
}

/// Hand a message to KumoMTA. The credential is in the body, not in a session
/// (spec FR-044). 202 means that KumoMTA has stored it (spec 010 FR-001).
#[utoipa::path(post, path = "/api/v1/inject",
    request_body(content = Object, description = "`username`, `password`, `recipients`, `message` \
        and optionally `sender`, which defaults to the `From` header"),
    responses(
        (status = 202, description = "Stored for delivery to `recipients` recipients; `rejected` \
            names the others with the `reason`"),
        (status = 400, description = "Message, sender or recipients are missing or malformed"),
        (status = 401, description = "Invalid or disabled credential"),
        (status = 413, description = "The request is larger than 25 MiB"),
        (status = 422, description = "Every recipient was permanently rejected"),
        (status = 503, description = "The mail server is unavailable or refused temporarily; \
            nothing is known to be stored, so try again"),
    ))]
pub async fn inject(
    State(s): State<AppState>,
    Json(b): Json<InjectBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let svc = s.services()?;
    let credential = authenticate(svc, &b.username, &b.password)
        .await
        .inspect_err(|e| {
            tracing::warn!(username = ?shown(&b.username), "injection refused: {}", e.message);
        })?;
    let submission = submission(b, &credential)?;
    let receipt = svc.submitter.submit(&submission).await?;
    tracing::info!(
        credential = %credential.username,
        accepted = receipt.accepted,
        rejected = receipt.rejected.len(),
        "injection"
    );
    if receipt.accepted == 0 {
        return Err(refused(&receipt).into());
    }
    let rejected: Vec<_> = receipt
        .rejected
        .iter()
        .map(|r| json!({ "address": r.address, "reason": r.reason }))
        .collect();
    let data = json!({
        "accepted": true, "recipients": receipt.accepted, "rejected": rejected,
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "data": mark_simulated(data, receipt.simulated) })),
    ))
}

/// One temporary refusal is enough to make another attempt worthwhile.
fn refused(receipt: &Receipt) -> DomainError {
    let reasons: Vec<_> = receipt
        .rejected
        .iter()
        .map(|r| format!("{}: {}", r.address, r.reason))
        .collect();
    let message = format!("no recipient was accepted: {}", reasons.join("; "));
    if receipt.rejected.iter().all(|r| r.permanent) {
        DomainError::rejected(message)
    } else {
        DomainError::dependency(message)
    }
}
