//! `iris-rspamd` — rspamd scanning client. A [`StubRspamd`] returns a benign
//! verdict so inbound scanning runs with no live scanner (spec FR-047).

use async_trait::async_trait;
use iris_core::DomainResult;

/// The action rspamd recommends for a scanned message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RspamdAction {
    NoAction,
    Greylist,
    AddHeader,
    Rewrite,
    SoftReject,
    Reject,
}

/// A spam verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct RspamdVerdict {
    pub score: f64,
    pub action: RspamdAction,
    pub symbols: Vec<String>,
}

/// Abstracts an rspamd scanner.
#[async_trait]
pub trait RspamdClient: Send + Sync {
    /// Scan a raw message, returning the verdict.
    async fn scan(&self, raw_message: &[u8]) -> DomainResult<RspamdVerdict>;
}

/// Stub that always returns a benign (no-action, zero-score) verdict.
#[derive(Debug, Default)]
pub struct StubRspamd;

#[async_trait]
impl RspamdClient for StubRspamd {
    async fn scan(&self, _raw_message: &[u8]) -> DomainResult<RspamdVerdict> {
        Ok(RspamdVerdict {
            score: 0.0,
            action: RspamdAction::NoAction,
            symbols: vec![],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stub_returns_benign_verdict() {
        let v = StubRspamd.scan(b"From: a@b.c\r\n\r\nhi").await.unwrap();
        assert_eq!(v.score, 0.0);
        assert_eq!(v.action, RspamdAction::NoAction);
        assert!(v.symbols.is_empty());
        // Copy/eq derives exercised.
        assert_eq!(RspamdAction::Reject, RspamdAction::Reject);
        assert_ne!(RspamdAction::Reject, RspamdAction::NoAction);
    }
}
