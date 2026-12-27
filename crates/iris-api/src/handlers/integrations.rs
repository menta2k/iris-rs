//! Whether integrations are live, simulated or off, and why (spec 010 FR-005/FR-006).

use axum::extract::State;
use axum::Json;
use iris_core::{DomainError, DomainResult, IntegrationMode, IntegrationStatus, Permission};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Why an event processor cannot be tested: nothing sends events to it yet.
pub(crate) const EVENT_PROCESSORS_REASON: &str = "not connected yet";

pub(crate) async fn certificates(svc: &Services) -> DomainResult<IntegrationStatus> {
    let (account, providers) =
        tokio::try_join!(svc.certificates.account(), svc.certificates.dns_providers())?;
    Ok(svc
        .integrations
        .certificates_status(account.is_some(), !providers.is_empty()))
}

pub(crate) async fn notifications(svc: &Services) -> DomainResult<IntegrationStatus> {
    let channels = svc.notifications.list().await?;
    Ok(svc
        .integrations
        .notifications_status(channels.iter().any(|c| c.enabled)))
}

/// Whether to simulate, or a conflict with the reason if the integration is off.
pub(crate) fn require_enabled(status: &IntegrationStatus) -> Result<bool, DomainError> {
    match status.mode {
        IntegrationMode::Live => Ok(false),
        IntegrationMode::Simulated => Ok(true),
        IntegrationMode::Disabled => Err(DomainError::conflict(
            status.reason.as_deref().unwrap_or("turned off"),
        )),
    }
}

/// Mark a result that did not really happen.
pub(crate) fn mark_simulated(mut data: Value, simulated: bool) -> Value {
    if let (true, Some(fields)) = (simulated, data.as_object_mut()) {
        fields.insert("simulated".into(), json!(true));
    }
    data
}

/// The mode of every integration.
#[utoipa::path(get, path = "/api/v1/integrations", responses(
    (status = 200, description = "`name`, `mode` (`live`, `simulated` or `disabled`) and `reason`"),
    (status = 403, description = "`settings:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let svc = s.services()?;
    let all = [
        ("mailbox", svc.integrations.mailbox_status()),
        ("certificates", certificates(svc).await?),
        ("notifications", notifications(svc).await?),
        (
            "event_processors",
            IntegrationStatus::disabled(EVENT_PROCESSORS_REASON),
        ),
    ];
    let data: Vec<_> = all
        .iter()
        .map(|(name, status)| json!({ "name": name, "mode": status.mode, "reason": status.reason }))
        .collect();
    Ok(Json(json!({ "data": data })))
}
