//! Checks the alert rules and sends notifications about incidents (spec 015).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::future::join_all;
use iris_core::alert::{Findings, Incident};
use iris_core::{
    AlertConditions, AlertRepository, Delivery, Destination, DomainResult, IntegrationMode,
    IntegrationStatus, Notification, NotificationRepository, Notifier,
};
use iris_secrets::Cipher;
use serde_json::json;

use crate::Job;

const CHECK_EVERY: Duration = Duration::from_secs(30);
const SEND_EVERY: Duration = Duration::from_secs(5);
/// Sent at the same time.
const BATCH: i64 = 10;
const BATCHES_PER_RUN: usize = 10;

/// Opens and closes incidents.
pub struct AlertsJob {
    alerts: Arc<dyn AlertRepository>,
    conditions: Arc<dyn AlertConditions>,
}

impl std::fmt::Debug for AlertsJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertsJob").finish_non_exhaustive()
    }
}

impl AlertsJob {
    #[must_use]
    pub fn new(alerts: Arc<dyn AlertRepository>, conditions: Arc<dyn AlertConditions>) -> Self {
        Self { alerts, conditions }
    }
}

#[async_trait]
impl Job for AlertsJob {
    fn name(&self) -> String {
        "alerts".into()
    }

    fn interval(&self) -> Duration {
        CHECK_EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let mut failed = None;
        let rules = self.alerts.rules().await?;
        for rule in rules.iter().filter(|r| r.settings.enabled) {
            let settings = &rule.settings;
            // One rule that cannot be checked must not stop the others.
            let findings = match self.conditions.find(settings.kind, &settings.params).await {
                Ok(findings) => findings,
                Err(e) => {
                    failed = Some(e);
                    Findings::not_known()
                }
            };
            if let Err(e) = self.alerts.apply(rule.id, &findings).await {
                failed = Some(e);
            }
        }
        self.alerts.clean_up().await?;
        failed.map_or(Ok(()), Err)
    }
}

/// Sends what is in the outbox.
pub struct AlertSenderJob {
    alerts: Arc<dyn AlertRepository>,
    channels: Arc<dyn NotificationRepository>,
    notifier: Arc<dyn Notifier>,
    cipher: Cipher,
    status: IntegrationStatus,
}

impl std::fmt::Debug for AlertSenderJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AlertSenderJob").finish_non_exhaustive()
    }
}

impl AlertSenderJob {
    /// `status`: whether notifications are really sent.
    #[must_use]
    pub fn new(
        alerts: Arc<dyn AlertRepository>,
        channels: Arc<dyn NotificationRepository>,
        notifier: Arc<dyn Notifier>,
        cipher: Cipher,
        status: IntegrationStatus,
    ) -> Self {
        Self {
            alerts,
            channels,
            notifier,
            cipher,
            status,
        }
    }

    async fn send(&self, delivery: &Delivery) -> DomainResult<()> {
        let what = match delivery.event.as_str() {
            "opened" => "The start",
            "resolved" => "The end",
            _ => "A reminder",
        };
        let channel = self.channels.get(delivery.channel_id).await?;
        let name = &channel.name;
        if !channel.enabled || self.status.mode == IntegrationMode::Disabled {
            let why = if channel.enabled {
                "notifications are turned off"
            } else {
                "the channel is turned off"
            };
            let text = format!("{what} was not sent to {name}: {why}.");
            return self.alerts.failed(delivery.id, &text, true).await;
        }
        if self.status.mode == IntegrationMode::Simulated {
            let text = format!("{what} would have been sent to {name} (simulated).");
            return self.alerts.sent(delivery.id, &text).await;
        }
        let encrypted = self.channels.secret_enc(channel.id).await?;
        let secret = match encrypted.map(|s| self.cipher.decrypt_str(&s)).transpose() {
            Ok(secret) => secret,
            Err(_) => {
                let text = format!(
                    "{what} was not sent to {name}: its secret cannot be read; enter it again."
                );
                return self.alerts.failed(delivery.id, &text, true).await;
            }
        };
        let destination = Destination {
            kind: channel.kind,
            target: channel.target,
            config: channel.config,
            secret,
        };
        let message = notification(delivery, Utc::now());
        match self.notifier.send(&destination, &message).await {
            Ok(_) => {
                let text = format!("{what} was sent to {name}.");
                self.alerts.sent(delivery.id, &text).await
            }
            Err(e) => {
                // Not in the incident: it may contain addresses, and more people read that.
                tracing::warn!(channel = %name, "alert notification failed: {e}");
                let text =
                    format!("{what} could not be sent to {name}. A test of the channel shows why.");
                self.alerts.failed(delivery.id, &text, false).await
            }
        }
    }
}

#[async_trait]
impl Job for AlertSenderJob {
    fn name(&self) -> String {
        "alert-sender".into()
    }

    fn interval(&self) -> Duration {
        SEND_EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        for _ in 0..BATCHES_PER_RUN {
            let due = self.alerts.claim(BATCH).await?;
            if due.is_empty() {
                break;
            }
            let results = join_all(due.iter().map(|d| self.send(d))).await;
            results.into_iter().collect::<DomainResult<Vec<()>>>()?;
        }
        Ok(())
    }
}

/// For example `2 h 5 min`.
fn lasted(incident: &Incident, now: DateTime<Utc>) -> String {
    let end = incident.resolved_at.unwrap_or(now);
    let minutes = (end - incident.started_at).num_minutes().max(0);
    match (minutes / 1_440, minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => "less than a minute".into(),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// What people and programs get.
fn notification(delivery: &Delivery, now: DateTime<Utc>) -> Notification {
    let i = &delivery.incident;
    let resolved = delivery.event == "resolved";
    let (event, mark) = match delivery.event.as_str() {
        "resolved" => ("incident.resolved", "resolved"),
        "opened" => ("incident.opened", i.severity.as_str()),
        _ => ("incident.reminder", i.severity.as_str()),
    };
    let began = i.started_at.format("%Y-%m-%d %H:%M UTC");
    let lines = [
        format!("{}: {}", i.rule, i.subject),
        String::new(),
        if resolved {
            let end = delivery.end.as_deref().unwrap_or("The problem is over.");
            format!("{end} Before: {}", i.summary)
        } else {
            i.summary.clone()
        },
        format!("Since {began}, for {}.", lasted(i, now)),
        format!(
            "Incident {} in Iris, severity {}.",
            i.id,
            i.severity.as_str()
        ),
        String::new(),
    ];
    // An entry later in the outbox may have changed the incident already.
    let state = if resolved { "resolved" } else { "open" };
    Notification {
        event: event.into(),
        subject: format!("[{mark}] {}: {}", i.rule, i.subject)
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect(),
        text: lines.join("\r\n"),
        id: Some(delivery.id),
        incident: Some(json!({
            "id": i.id, "rule": i.rule, "subject": i.subject, "severity": i.severity,
            "state": state, "value": i.value, "started_at": i.started_at,
        })),
    }
}
