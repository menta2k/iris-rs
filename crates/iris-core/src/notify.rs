//! Sending notifications (spec 010 D7).

use async_trait::async_trait;
use serde_json::Value;
use uuid::Uuid;

use crate::DomainResult;

/// What happened, for people.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notification {
    /// Tells receivers what this is, for example `test`.
    pub event: String,
    pub subject: String,
    pub text: String,
    /// The same when it is sent again, so that receivers can tell.
    pub id: Option<Uuid>,
    /// Of an incident, for programs.
    pub incident: Option<Value>,
}

/// A channel with everything needed to send, so with its secret.
#[derive(Clone)]
pub struct Destination {
    /// `email` or `webhook`.
    pub kind: String,
    pub target: String,
    pub config: Value,
    pub secret: Option<String>,
}

impl std::fmt::Debug for Destination {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Not the target either: webhook URLs can contain tokens.
        f.debug_struct("Destination")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub trait Notifier: Send + Sync {
    /// Refuse settings that could never work.
    ///
    /// # Errors
    /// Says what is wrong.
    fn check(&self, destination: &Destination) -> DomainResult<()>;
    /// Returns what the receiver answered. Its refusal is an error.
    async fn send(&self, to: &Destination, notification: &Notification) -> DomainResult<String>;
}
