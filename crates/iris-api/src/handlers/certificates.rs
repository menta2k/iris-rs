//! Certificates from an ACME authority (spec 010 US3).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::integrations;
use crate::state::AppState;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.certificates.list().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Debug, Deserialize)]
pub struct CertBody {
    pub domain: String,
}

pub async fn request(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CertBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let simulated = integrations::require_enabled(&integrations::certificates(svc).await?)?;
    let certificate = svc.certificates.request(&b.domain, None).await?;
    let data = integrations::mark_simulated(json!(certificate), simulated);
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": data }))))
}

pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    s.services()?.certificates.delete(id(&pid)?).await?;
    Ok(StatusCode::NO_CONTENT)
}
