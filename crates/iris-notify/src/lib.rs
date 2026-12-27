//! `iris-notify` — delivers notifications by email and signed webhooks (spec 010).

mod address;
mod email;
mod webhook;

use std::time::Duration;

use async_trait::async_trait;
use iris_core::{Destination, DomainError, DomainResult, Notification, Notifier};

pub use email::{EmailConfig, Security};
pub use webhook::MIN_SECRET_CHARS;

/// For each step; the receiver may be slow, but the operator waits for the result.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Real delivery.
#[derive(Debug, Clone)]
pub struct LiveNotifier {
    /// Authorities to trust besides the public ones, as PEM.
    pub extra_ca: Option<Vec<u8>>,
    /// Allow webhooks without TLS.
    pub allow_http: bool,
    /// Allow webhooks into private networks and to this host.
    pub allow_private: bool,
    pub timeout: Duration,
}

impl Default for LiveNotifier {
    fn default() -> Self {
        Self {
            extra_ca: None,
            allow_http: false,
            allow_private: false,
            timeout: TIMEOUT,
        }
    }
}

fn unknown(kind: &str) -> DomainError {
    DomainError::validation(format!("kind must be email or webhook, not {kind:?}"))
}

#[async_trait]
impl Notifier for LiveNotifier {
    fn check(&self, destination: &Destination) -> DomainResult<()> {
        match destination.kind.as_str() {
            "email" => email::check(destination).map(|_| ()),
            "webhook" => webhook::check(self, destination).map(|_| ()),
            other => Err(unknown(other)),
        }
    }

    async fn send(&self, to: &Destination, notification: &Notification) -> DomainResult<String> {
        match to.kind.as_str() {
            "email" => email::send(self, to, notification).await,
            "webhook" => webhook::send(self, to, notification).await,
            other => Err(unknown(other)),
        }
    }
}
