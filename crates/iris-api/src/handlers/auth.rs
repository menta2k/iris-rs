//! `/auth/*` handlers (US1). Login + MFA are public; the rest require a session.

use axum::extract::State;
use axum::Json;
use iris_auth::LoginResult;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct MfaVerifyBody {
    pub mfa_token: String,
    pub code: String,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordBody {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct CodeBody {
    pub code: String,
}

pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginBody>,
) -> Result<Json<Value>, ApiError> {
    let svc = &state.services()?.auth;
    let reply = match svc.login(&body.email, &body.password).await? {
        LoginResult::Complete { token } => {
            json!({ "token": token, "mfa_required": false, "mfa_token": Value::Null })
        }
        LoginResult::MfaRequired { mfa_token } => {
            json!({ "token": Value::Null, "mfa_required": true, "mfa_token": mfa_token })
        }
    };
    Ok(Json(reply))
}

pub async fn mfa_verify(
    State(state): State<AppState>,
    Json(body): Json<MfaVerifyBody>,
) -> Result<Json<Value>, ApiError> {
    let token = state
        .services()?
        .auth
        .verify_mfa(&body.mfa_token, &body.code)
        .await?;
    Ok(Json(
        json!({ "token": token, "mfa_required": false, "mfa_token": Value::Null }),
    ))
}

pub async fn me(State(state): State<AppState>, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let view = state.services()?.auth.current_user(&user.0.sub).await?;
    Ok(Json(json!({
        "id": view.id,
        "email": view.email,
        "roles": view.roles,
        "permissions": view.permissions,
    })))
}

pub async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ChangePasswordBody>,
) -> Result<Json<Value>, ApiError> {
    user.require_login()?;
    state
        .services()?
        .auth
        .change_password(&user.0.sub, &body.current_password, &body.new_password)
        .await?;
    Ok(Json(json!({ "data": { "ok": true } })))
}

pub async fn logout() -> Json<Value> {
    // Stateless sessions: the client discards the token. 200 for symmetry.
    Json(json!({ "data": { "ok": true } }))
}

pub async fn mfa_enroll(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Value>, ApiError> {
    user.require_login()?;
    let e = state.services()?.auth.mfa_enroll(&user.0.sub).await?;
    Ok(Json(
        json!({ "data": { "secret": e.secret, "otpauth_uri": e.otpauth_uri } }),
    ))
}

pub async fn mfa_confirm(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CodeBody>,
) -> Result<Json<Value>, ApiError> {
    user.require_login()?;
    state
        .services()?
        .auth
        .mfa_confirm(&user.0.sub, &body.code)
        .await?;
    Ok(Json(json!({ "data": { "ok": true } })))
}

pub async fn mfa_disable(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CodeBody>,
) -> Result<Json<Value>, ApiError> {
    user.require_login()?;
    state
        .services()?
        .auth
        .mfa_disable(&user.0.sub, &body.code)
        .await?;
    Ok(Json(json!({ "data": { "ok": true } })))
}
