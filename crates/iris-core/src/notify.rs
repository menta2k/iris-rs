//! System-monitor notifications (US7, FR). A [`Notifier`] abstracts sending a
//! test/alert email so the control plane runs with no SMTP relay configured:
//! the [`StubNotifier`] records sends in memory and always succeeds.

use async_trait::async_trait;

use crate::DomainResult;

/// Sends operational notifications (e.g. the system-monitor test email).
#[async_trait]
pub trait Notifier: Send + Sync {
    /// Send a test notification to `to`. Returns a human-readable summary.
    async fn send_test(&self, to: &str, subject: &str, body: &str) -> DomainResult<String>;
}

/// In-memory notifier used in stub mode. Records every send.
#[derive(Debug, Default)]
pub struct StubNotifier {
    sent: std::sync::Mutex<Vec<(String, String)>>,
}

impl StubNotifier {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The (recipient, subject) pairs recorded so far (for tests).
    #[must_use]
    pub fn sent(&self) -> Vec<(String, String)> {
        self.sent.lock().expect("notifier mutex").clone()
    }
}

#[async_trait]
impl Notifier for StubNotifier {
    async fn send_test(&self, to: &str, subject: &str, _body: &str) -> DomainResult<String> {
        if to.is_empty() {
            return Err(crate::DomainError::validation("recipient required"));
        }
        self.sent
            .lock()
            .expect("notifier mutex")
            .push((to.to_string(), subject.to_string()));
        Ok(format!("stub: queued test notification to {to}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stub_records_sends_and_rejects_empty_recipient() {
        let n = StubNotifier::new();
        let summary = n
            .send_test("ops@example.com", "subject", "body")
            .await
            .unwrap();
        assert!(summary.contains("ops@example.com"));
        assert_eq!(
            n.sent(),
            vec![("ops@example.com".to_string(), "subject".to_string())]
        );
        assert!(n.send_test("", "s", "b").await.is_err());
    }
}
