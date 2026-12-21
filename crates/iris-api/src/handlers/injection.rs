//! Injection endpoints (US8): admin credential CRUD (`injection:*`, password
//! never returned) and the GreenArrow-compatible injection listener that
//! authenticates a managed credential and enqueues the message.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::repo::NewInjectionCredential;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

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
    let password_enc = svc.auth.cipher().encrypt_str(&b.password)?;
    let c = svc
        .injection
        .create(NewInjectionCredential {
            name: b.name,
            username: b.username,
            password_enc,
            max_recipients: b.max_recipients,
        })
        .await?;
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
    let enc = svc.auth.cipher().encrypt_str(&b.password)?;
    svc.injection.set_password(id(&pid)?, &enc).await?;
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
    let c = s
        .services()?
        .injection
        .set_enabled(id(&pid)?, b.enabled)
        .await?;
    Ok(Json(json!({ "data": cred_json(&c) })))
}

pub async fn delete_credential(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::InjectionWrite)?;
    s.services()?.injection.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- GreenArrow-compatible injection listener ----

#[derive(Debug, Deserialize)]
pub struct InjectBody {
    pub username: String,
    pub password: String,
    /// Recipient list (GreenArrow `recipients`).
    #[serde(default)]
    pub recipients: Vec<String>,
    /// Raw message, optional in the stub pipeline.
    #[serde(default)]
    pub message: Option<String>,
}

/// Authenticate a managed credential and enqueue the message. This endpoint is
/// NOT behind the RBAC session — it authenticates the injection credential
/// itself (spec FR-044). Invalid/disabled credentials are rejected 401.
pub async fn inject(
    State(s): State<AppState>,
    Json(b): Json<InjectBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let svc = s.services()?;
    let material = svc
        .injection
        .auth_material(&b.username)
        .await?
        .ok_or_else(|| DomainError::unauthenticated("invalid credentials"))?;
    if !material.credential.enabled {
        return Err(DomainError::unauthenticated("credential disabled").into());
    }
    let expected = svc.auth.cipher().decrypt_str(&material.password_enc)?;
    if expected != b.password {
        return Err(DomainError::unauthenticated("invalid credentials").into());
    }
    let max = material.credential.max_recipients as usize;
    if b.recipients.len() > max {
        return Err(DomainError::validation(format!("too many recipients (max {max})")).into());
    }
    // Stub pipeline: accept + acknowledge. A live listener would enqueue to kumod.
    tracing::info!(
        credential = %material.credential.username,
        recipients = b.recipients.len(),
        "injection accepted"
    );
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "data": { "accepted": true, "recipients": b.recipients.len() }
        })),
    ))
}
