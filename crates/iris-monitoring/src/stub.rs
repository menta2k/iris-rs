//! A deterministic in-process fetcher so the control plane runs with no live
//! mailbox (constitution: stub mode). Placement is derived from the probe token
//! so tests + local dev are reproducible: a token containing `spam` lands in
//! spam, `missing` is not found, anything else lands in the inbox.

use async_trait::async_trait;
use iris_core::DomainResult;

use crate::{Arrival, MailboxCredentials, MailboxFetcher, Placement};

/// A fetcher that fabricates deterministic placements from the probe token.
#[derive(Debug, Default, Clone)]
pub struct StubFetcher;

impl StubFetcher {
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// The placement a token maps to, exposed for tests + the worker.
    #[must_use]
    pub fn placement_for(token: &str) -> Placement {
        let t = token.to_ascii_lowercase();
        if t.contains("missing") {
            Placement::Missing
        } else if t.contains("spam") {
            Placement::Spam
        } else {
            Placement::Inbox
        }
    }
}

#[async_trait]
impl MailboxFetcher for StubFetcher {
    async fn verify(&self, _creds: &MailboxCredentials) -> DomainResult<()> {
        Ok(())
    }

    async fn find(
        &self,
        _creds: &MailboxCredentials,
        tokens: &[String],
    ) -> DomainResult<Vec<Arrival>> {
        let arrival = |token: &String| {
            let placement = Self::placement_for(token);
            (placement != Placement::Missing).then(|| Arrival {
                token: token.clone(),
                placement,
                raw: format!(
                    "Subject: iris probe {token}\r\nX-Iris-Placement: {}\r\n\r\nprobe body\r\n",
                    placement.as_str()
                ),
            })
        };
        Ok(tokens.iter().filter_map(arrival).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_maps_to_placement() {
        assert_eq!(StubFetcher::placement_for("abc-inbox-1"), Placement::Inbox);
        assert_eq!(StubFetcher::placement_for("abc-SPAM-1"), Placement::Spam);
        assert_eq!(
            StubFetcher::placement_for("gone-missing"),
            Placement::Missing
        );
    }

    #[tokio::test]
    async fn everything_arrives_except_missing() {
        let creds = MailboxCredentials {
            protocol: "imap".into(),
            host: "h".into(),
            port: 993,
            username: "u".into(),
            password: "p".into(),
        };
        let tokens = ["tok-spam".to_string(), "tok-missing".to_string()];
        let found = StubFetcher::new().find(&creds, &tokens).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].placement, Placement::Spam);
        assert!(found[0].raw.contains("X-Iris-Placement: spam"));
    }
}
