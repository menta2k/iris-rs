//! `/users` + `/roles` handlers (US1). All require `user:*`; privileged actions
//! are audited and guarded by last-owner safety.

use axum::extract::{Path, Query, State};
use axum::Json;
use iris_auth::hash_password;
use iris_core::repo::{NewAuditEntry, NewUser, UserUpdate};
use iris_core::{role, DomainError, Pagination, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    pub page: Option<u32>,
    #[serde(default)]
    pub page_size: Option<u32>,
}

impl PageQuery {
    pub fn pagination(&self) -> Pagination {
        Pagination {
            page: self.page.unwrap_or(1),
            page_size: self.page_size.unwrap_or(50),
        }
        .clamped()
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateUserBody {
    pub email: String,
    pub password: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserBody {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub roles: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct ResetPasswordBody {
    pub new_password: String,
}

fn user_json(u: &iris_core::UserRecord) -> Value {
    json!({
        "id": u.id.to_string(),
        "email": u.email,
        "enabled": u.enabled,
        "mfa_enrolled": u.mfa_enrolled,
        "mfa_confirmed": u.mfa_confirmed,
        "roles": u.roles,
    })
}

pub async fn list_users(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<PageQuery>,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::UserRead)?;
    let page = state.services()?.users.list(q.pagination()).await?;
    Ok(Json(json!({
        "data": page.items.iter().map(user_json).collect::<Vec<_>>(),
        "meta": { "total": page.total, "page": page.page, "page_size": page.page_size },
    })))
}

pub async fn create_user(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreateUserBody>,
) -> Result<(axum::http::StatusCode, Json<Value>), ApiError> {
    user.require(Permission::UserWrite)?;
    let svc = state.services()?;
    let hash = hash_password(&body.password)?;
    let created = svc
        .users
        .create(NewUser {
            email: body.email.to_ascii_lowercase(),
            password_hash: hash,
            enabled: body.enabled,
            roles: body.roles,
        })
        .await?;
    audit(
        svc,
        &user,
        "user.create",
        &created.id.to_string(),
        json!({ "email": created.email }),
    )
    .await;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(json!({ "data": user_json(&created) })),
    ))
}

pub async fn update_user(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<UpdateUserBody>,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::UserWrite)?;
    let svc = state.services()?;
    let id = Uuid::parse_str(&id).map_err(|_| DomainError::validation("invalid user id"))?;

    let target = svc
        .users
        .get(id)
        .await?
        .ok_or_else(|| DomainError::not_found("user not found"))?;

    // Last-owner safety: block disabling or de-owning the final enabled owner.
    let is_owner = target.roles.iter().any(|r| r == role::OWNER);
    if is_owner && target.enabled {
        let losing_owner = body.enabled == Some(false)
            || body
                .roles
                .as_ref()
                .is_some_and(|rs| !rs.iter().any(|r| r == role::OWNER));
        if losing_owner && svc.users.count_enabled_with_role(role::OWNER).await? <= 1 {
            return Err(
                DomainError::conflict("cannot disable or demote the last enabled owner").into(),
            );
        }
    }

    let updated = svc
        .users
        .update(
            id,
            UserUpdate {
                enabled: body.enabled,
                roles: body.roles,
            },
        )
        .await?;
    audit(
        svc,
        &user,
        "user.update",
        &id.to_string(),
        json!({
            "enabled": updated.enabled, "roles": updated.roles,
        }),
    )
    .await;
    Ok(Json(json!({ "data": user_json(&updated) })))
}

pub async fn reset_password(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(body): Json<ResetPasswordBody>,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::UserWrite)?;
    let svc = state.services()?;
    let id = Uuid::parse_str(&id).map_err(|_| DomainError::validation("invalid user id"))?;
    let hash = hash_password(&body.new_password)?;
    svc.users.set_password_hash(id, &hash).await?;
    audit(
        svc,
        &user,
        "user.password_reset",
        &id.to_string(),
        json!({}),
    )
    .await;
    Ok(Json(json!({ "data": { "ok": true } })))
}

pub async fn list_roles(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Value>, ApiError> {
    user.require(Permission::UserRead)?;
    let roles = state.services()?.roles.list().await?;
    let data: Vec<Value> = roles
        .iter()
        .map(|r| {
            json!({
                "id": r.id.to_string(),
                "name": r.name,
                "description": r.description,
                "builtin": r.builtin,
                "permissions": r.permissions,
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })))
}

async fn audit(
    svc: &crate::state::Services,
    actor: &AuthUser,
    action: &str,
    target_id: &str,
    detail: Value,
) {
    let actor_id = Uuid::parse_str(&actor.0.sub).ok();
    crate::audit::record(
        svc.audit.as_ref(),
        NewAuditEntry {
            actor_user_id: actor_id,
            actor_email: Some(actor.0.email.clone()),
            action: action.to_string(),
            target_type: Some("user".into()),
            target_id: Some(target_id.to_string()),
            success: true,
            detail,
            request_id: None,
        },
    )
    .await;
}
