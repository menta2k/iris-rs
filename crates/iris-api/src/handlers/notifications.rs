//! Notification channels: email and signed webhooks (spec 010 US4).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::{
    Destination, DomainError, DomainResult, NewNotificationChannel, Notification,
    NotificationChannel, Permission,
};
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::integrations;
use crate::state::{AppState, Services};

const MAX_NAME_CHARS: usize = 64;
const MAX_TARGET_CHARS: usize = 2048;
const TARGET: &str = "notification_channel";
/// The parts of the email settings that decide who gets to see the password.
const SERVER_SETTINGS: [&str; 4] = ["smtp_host", "smtp_port", "security", "username"];

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

fn yes() -> bool {
    true
}

#[derive(Deserialize, ToSchema)]
pub struct ChannelBody {
    pub name: String,
    /// `email` or `webhook`.
    pub kind: String,
    /// The email address or URL.
    pub target: String,
    /// For email: `smtp_host`, `smtp_port`, `security` (`starttls`, `tls` or `none`),
    /// `username` and `from`.
    #[serde(default)]
    #[schema(value_type = Object)]
    pub config: Option<Value>,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The SMTP password or the key that signs webhooks. Never returned. When
    /// changing a channel, leave it out to keep the current one.
    #[serde(default)]
    pub secret: Option<String>,
}

impl std::fmt::Debug for ChannelBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelBody")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

async fn secret(svc: &Services, id: Uuid) -> DomainResult<Option<String>> {
    let encrypted = svc.notifications.secret_enc(id).await?;
    encrypted
        .map(|e| svc.auth.cipher().decrypt_str(&e))
        .transpose()
}

/// Whether saving `new` would send the stored password somewhere else.
fn redirects_password(old: &NotificationChannel, new: &NewNotificationChannel) -> bool {
    old.kind != new.kind
        || (new.kind == "email"
            && SERVER_SETTINGS
                .iter()
                .any(|s| old.config.get(s) != new.config.get(s)))
}

/// Where a channel sends to, without what could be secret.
fn server(c: &NotificationChannel) -> String {
    if c.kind == "email" {
        let host = c.config["smtp_host"].as_str().unwrap_or_default();
        return format!("{} through {host}", c.target);
    }
    reqwest::Url::parse(&c.target).map_or_else(
        |_| "webhook".into(),
        |url| url.origin().ascii_serialization(),
    )
}

/// Validate what was sent, with the stored secret of `current` if there is no new one.
async fn channel(
    svc: &Services,
    b: ChannelBody,
    current: Option<&NotificationChannel>,
) -> DomainResult<NewNotificationChannel> {
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(DomainError::validation("name must have 1 to 64 characters"));
    }
    let target = b.target.trim();
    if target.len() > MAX_TARGET_CHARS {
        return Err(DomainError::validation("target is too long"));
    }
    let new_secret = b.secret.filter(|s| !s.is_empty());
    let mut channel = NewNotificationChannel {
        name: name.into(),
        kind: b.kind,
        target: target.into(),
        config: b.config.unwrap_or_else(|| json!({})),
        enabled: b.enabled,
        secret_enc: None,
    };
    let secret = match (&new_secret, current) {
        (Some(new), _) => Some(new.clone()),
        (None, Some(c)) if c.has_secret && redirects_password(c, &channel) => {
            return Err(DomainError::validation(
                "enter the secret again, because the server or kind has changed",
            ));
        }
        (None, Some(c)) => secret(svc, c.id).await?,
        (None, None) => None,
    };
    svc.notifier.check(&Destination {
        kind: channel.kind.clone(),
        target: channel.target.clone(),
        config: channel.config.clone(),
        secret,
    })?;
    channel.secret_enc = new_secret
        .map(|s| svc.auth.cipher().encrypt_str(&s))
        .transpose()?;
    Ok(channel)
}

#[utoipa::path(get, path = "/api/v1/notification-channels", responses(
    (status = 200, description = "Channels without their secrets"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let mut items = s.services()?.notifications.list().await?;
    // The path of a webhook is often all that is needed to post there.
    if u.require(Permission::SettingsWrite).is_err() {
        for c in items.iter_mut().filter(|c| c.kind == "webhook") {
            c.target = format!("{}/…", server(c));
        }
    }
    Ok(Json(json!({ "data": items })))
}

#[utoipa::path(post, path = "/api/v1/notification-channels", request_body = ChannelBody,
    responses(
    (status = 201, description = "Created"),
    (status = 400, description = "Settings that cannot work"),
    (status = 409, description = "The name is taken"),
))]
pub async fn create(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<ChannelBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let new = channel(svc, b, None).await?;
    let created = svc.notifications.create(&new).await?;
    let detail = json!({ "name": created.name, "kind": created.kind, "to": server(&created) });
    let target = (TARGET, created.id.to_string());
    record_action(svc, &u, "notification_channel.create", target, true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": created }))))
}

#[utoipa::path(put, path = "/api/v1/notification-channels/{id}", request_body = ChannelBody,
    params(("id" = Uuid, Path,)), responses(
    (status = 200, description = "Saved"),
    (status = 400, description = "Settings that cannot work"),
    (status = 404, description = "Unknown channel"),
))]
pub async fn update(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Json(b): Json<ChannelBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let current = svc.notifications.get(id(&pid)?).await?;
    let change = channel(svc, b, Some(&current)).await?;
    let saved = svc.notifications.update(current.id, &change).await?;
    let detail = json!({
        "name": saved.name, "kind": saved.kind, "enabled": saved.enabled,
        "to": server(&saved),
        "secret_changed": change.secret_enc.is_some(),
    });
    record_action(
        svc,
        &u,
        "notification_channel.update",
        (TARGET, pid),
        true,
        detail,
    )
    .await;
    Ok(Json(json!({ "data": saved })))
}

#[utoipa::path(delete, path = "/api/v1/notification-channels/{id}",
    params(("id" = Uuid, Path,)), responses((status = 204), (status = 404)))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    svc.notifications.delete(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "notification_channel.delete",
        (TARGET, pid),
        true,
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Send a test to one channel. Returns what the receiver answered.
async fn send_test(svc: &Services, channel: &NotificationChannel) -> DomainResult<String> {
    let destination = Destination {
        kind: channel.kind.clone(),
        target: channel.target.clone(),
        config: channel.config.clone(),
        secret: secret(svc, channel.id).await?,
    };
    let test = Notification {
        event: "test".into(),
        subject: "Iris test notification".into(),
        text: format!(
            "This is a test of the notification channel {}. No action is needed.\r\n",
            channel.name
        ),
        ..Notification::default()
    };
    svc.notifier.send(&destination, &test).await
}

/// Whether to simulate. A single channel can be tested before it is enabled.
fn mode(svc: &Services) -> Result<bool, DomainError> {
    integrations::require_enabled(&svc.integrations.notifications_status(true))
}

/// Send a test message now.
#[utoipa::path(post, path = "/api/v1/notification-channels/{id}/test",
    params(("id" = Uuid, Path,)), responses(
    (status = 200, description = "`answer`: what the receiver said"),
    (status = 404, description = "Unknown channel"),
    (status = 409, description = "Notifications are off"),
    (status = 502, description = "The receiver refused or did not answer"),
))]
pub async fn test(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let simulated = mode(svc)?;
    let channel = svc.notifications.get(id(&pid)?).await?;
    if simulated {
        return Ok(Json(json!({ "data": { "simulated": true } })));
    }
    let result = send_test(svc, &channel).await;
    let detail = json!({ "name": channel.name });
    let done = result.is_ok();
    record_action(
        svc,
        &u,
        "notification_channel.test",
        (TARGET, pid),
        done,
        detail,
    )
    .await;
    Ok(Json(json!({ "data": { "answer": result? } })))
}

/// Send a test to all enabled channels.
#[utoipa::path(post, path = "/api/v1/system-monitor/test", responses(
    (status = 200, description = "All channels delivered; `summary` has their answers"),
    (status = 409, description = "No channel is enabled, or notifications are off"),
    (status = 502, description = "Names the channels that failed, and why"),
))]
pub async fn test_all(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let channels = svc.notifications.list().await?;
    let count = channels.iter().filter(|c| c.enabled).count();
    let status = svc.integrations.notifications_status(count > 0);
    let mode = integrations::require_enabled(&status);
    let simulated = matches!(mode, Ok(true));
    let result = match mode {
        Ok(true) => Ok(json!({ "summary": "simulated: nothing was sent", "simulated": true })),
        Ok(false) => deliver_tests(svc, &channels).await,
        Err(error) => Err(error),
    };
    record_action(
        svc,
        &u,
        "notification_channel.test",
        (TARGET, "all".into()),
        result.is_ok(),
        json!({"simulated": simulated, "channels": count}),
    )
    .await;
    Ok(Json(json!({"data": result?})))
}

async fn deliver_tests(svc: &Services, channels: &[NotificationChannel]) -> DomainResult<Value> {
    let sends = channels.iter().filter(|c| c.enabled).map(|c| async move {
        let result = send_test(svc, c).await;
        (c.name.as_str(), result)
    });
    let results = futures::future::join_all(sends).await;
    let failed = results.iter().any(|(_, r)| r.is_err());
    let lines: Vec<_> = results
        .iter()
        .map(|(name, r)| match r {
            Ok(answer) => format!("{name}: {answer}"),
            Err(e) => format!("{name} failed: {}", e.message),
        })
        .collect();
    let summary = lines.join("; ");
    if failed {
        return Err(DomainError::upstream(summary));
    }
    Ok(json!({ "summary": summary }))
}
