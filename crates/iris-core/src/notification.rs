//! Channels that notifications are sent to (spec 010 D7).

use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::DomainResult;

/// A channel without its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotificationChannel {
    pub id: Uuid,
    pub name: String,
    /// `email` or `webhook`.
    pub kind: String,
    /// The email address or URL.
    pub target: String,
    /// Settings that are not secret, such as the SMTP host.
    pub config: Value,
    pub enabled: bool,
    pub has_secret: bool,
}

/// What an operator saves.
#[derive(Clone)]
pub struct NewNotificationChannel {
    pub name: String,
    pub kind: String,
    pub target: String,
    pub config: Value,
    pub enabled: bool,
    /// `None` keeps the stored one.
    pub secret_enc: Option<String>,
}

impl std::fmt::Debug for NewNotificationChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewNotificationChannel")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub trait NotificationRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<NotificationChannel>>;
    async fn get(&self, id: Uuid) -> DomainResult<NotificationChannel>;
    async fn create(&self, new: &NewNotificationChannel) -> DomainResult<NotificationChannel>;
    async fn update(
        &self,
        id: Uuid,
        change: &NewNotificationChannel,
    ) -> DomainResult<NotificationChannel>;
    async fn delete(&self, id: Uuid) -> DomainResult<()>;
    /// The encrypted secret, if there is one.
    async fn secret_enc(&self, id: Uuid) -> DomainResult<Option<String>>;
}
