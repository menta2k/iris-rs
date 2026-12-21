//! A deterministic in-process fetcher so the control plane runs with no live
//! mailbox (constitution: stub mode). Placement is derived from the probe token
//! so tests + local dev are reproducible: a token containing `spam` lands in
//! spam, `missing` is not found, anything else lands in the inbox.

use async_trait::async_trait;
use iris_core::DomainResult;

use crate::{MailboxCredentials, MailboxFetcher, Placement};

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

    async fn fetch_placement(
        &self,
        _creds: &MailboxCredentials,
        token: &str,
    ) -> DomainResult<(Placement, Option<String>)> {
        let placement = Self::placement_for(token);
        let raw = match placement {
            Placement::Missing => None,
            _ => Some(format!(
                "Subject: iris probe {token}\r\nX-Iris-Placement: {}\r\n\r\nprobe body\r\n",
                placement.as_str()
            )),
        };
        Ok((placement, raw))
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
    async fn fetch_returns_raw_except_when_missing() {
        let f = StubFetcher::new();
        let c = MailboxCredentials {
            host: "h".into(),
            port: 993,
            username: "u".into(),
            password: "p".into(),
        };
        let (p, raw) = f.fetch_placement(&c, "tok-spam").await.unwrap();
        assert_eq!(p, Placement::Spam);
        assert!(raw.unwrap().contains("X-Iris-Placement: spam"));
        let (p, raw) = f.fetch_placement(&c, "tok-missing").await.unwrap();
        assert_eq!(p, Placement::Missing);
        assert!(raw.is_none());
    }
}
