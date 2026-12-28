//! API keys (spec 025): the own ones, and those of others for who manages users.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::api_key::{check_name, expiry, ApiKey, NewApiKey};
use iris_core::{DomainError, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::users::guard_full_access;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewKeyBody {
    pub name: String,
    /// Left out: it never expires.
    #[serde(default)]
    pub expires_in_days: Option<i64>,
}

/// The user that `actor` wants to manage. For oneself the rules of the own keys apply.
fn managed(actor: &AuthUser, user: &str) -> Result<Uuid, DomainError> {
    let user = id(user, "user")?;
    if actor.0.sub == user.to_string() {
        actor.require_login()?;
    }
    Ok(user)
}

fn id(text: &str, what: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(text).map_err(|_| DomainError::validation(format!("invalid {what} id")))
}

#[utoipa::path(get, path = "/api/v1/auth/api-keys", responses(
    (status = 200, description = "Your keys: `id`, `name`, `hint`, `created_at`, `expires_at`, \
        `last_used_at`, `expired`"),
    (status = 403, description = "Asked with an API key"),
))]
pub async fn list_own(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    let me = u.require_login()?;
    let keys = s.services()?.api_keys.list(me).await?;
    Ok(Json(json!({ "data": keys })))
}

#[utoipa::path(post, path = "/api/v1/auth/api-keys", request_body = NewKeyBody, responses(
    (status = 201, description = "The key, with its value in `key`. It is not shown again"),
    (status = 400, description = "Bad name or expiry, or too many keys"),
    (status = 403, description = "Asked with an API key"),
    (status = 409, description = "You have a key with this name"),
))]
pub async fn create_own(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<NewKeyBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let me = u.require_login()?;
    let svc = s.services()?;
    let made = iris_auth::generate_api_key();
    let new = NewApiKey {
        name: check_name(&b.name)?,
        hint: made.hint,
        hash: made.hash,
        expires_at: expiry(b.expires_in_days, chrono::Utc::now())?,
    };
    let key = svc.api_keys.create(me, new).await?;
    let detail = json!({ "name": key.name, "hint": key.hint, "expires_at": key.expires_at });
    let target = ("api_key", key.id.to_string());
    record_action(svc, &u, "api_key.create", target, true, detail).await;
    let mut data = json!(key);
    data["key"] = made.plain.into();
    Ok((StatusCode::CREATED, Json(json!({ "data": data }))))
}

#[utoipa::path(delete, path = "/api/v1/auth/api-keys/{id}", responses(
    (status = 204, description = "Revoked"),
    (status = 403, description = "Asked with an API key"),
    (status = 404, description = "You have no such key"),
))]
pub async fn delete_own(
    State(s): State<AppState>,
    u: AuthUser,
    Path(key): Path<String>,
) -> Result<StatusCode, ApiError> {
    let me = u.require_login()?;
    revoke(s.services()?, &u, me, id(&key, "key")?).await
}

#[utoipa::path(get, path = "/api/v1/users/{id}/api-keys", responses(
    (status = 200, description = "The keys of a user, as in `/auth/api-keys`"),
    (status = 403, description = "`user:read` is missing"),
))]
pub async fn list_of_user(
    State(s): State<AppState>,
    u: AuthUser,
    Path(user): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::UserRead)?;
    let user = managed(&u, &user)?;
    let keys: Vec<ApiKey> = s.services()?.api_keys.list(user).await?;
    Ok(Json(json!({ "data": keys })))
}

#[utoipa::path(delete, path = "/api/v1/users/{id}/api-keys/{key_id}", responses(
    (status = 204, description = "Revoked"),
    (status = 403, description = "`user:write` is missing, or the user is an owner and you are not"),
    (status = 404, description = "The user has no such key"),
))]
pub async fn delete_of_user(
    State(s): State<AppState>,
    u: AuthUser,
    Path((user, key)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::UserWrite)?;
    let svc = s.services()?;
    let user = managed(&u, &user)?;
    guard_full_access(svc, &u, Some(user), &[]).await?;
    revoke(svc, &u, user, id(&key, "key")?).await
}

async fn revoke(
    svc: &Services,
    actor: &AuthUser,
    user: Uuid,
    key: Uuid,
) -> Result<StatusCode, ApiError> {
    let gone = svc.api_keys.delete(user, key).await?;
    let gone = gone.ok_or_else(|| DomainError::not_found("no such API key"))?;
    let detail = json!({ "name": gone.name, "hint": gone.hint, "user_id": user });
    let target = ("api_key", key.to_string());
    record_action(svc, actor, "api_key.revoke", target, true, detail).await;
    Ok(StatusCode::NO_CONTENT)
}
