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

impl RspamdAction {
    /// The canonical rspamd action name (as `/checkv2` returns it and as the
    /// `X-Rspamd-Action` header carries it).
    #[must_use]
    pub fn rspamd_name(self) -> &'static str {
        match self {
            RspamdAction::NoAction => "no action",
            RspamdAction::Greylist => "greylist",
            RspamdAction::AddHeader => "add header",
            RspamdAction::Rewrite => "rewrite subject",
            RspamdAction::SoftReject => "soft reject",
            RspamdAction::Reject => "reject",
        }
    }

    /// Whether this verdict marks the message as spam (header-worthy). Greylist and
    /// no-action are not spam; add-header/rewrite/soft-reject/reject are.
    #[must_use]
    pub fn is_spam(self) -> bool {
        matches!(
            self,
            RspamdAction::AddHeader
                | RspamdAction::Rewrite
                | RspamdAction::SoftReject
                | RspamdAction::Reject
        )
    }
}

/// A spam verdict.
#[derive(Debug, Clone, PartialEq)]
pub struct RspamdVerdict {
    pub score: f64,
    pub action: RspamdAction,
    pub symbols: Vec<String>,
}

impl RspamdVerdict {
    /// The enrichment headers to add per the verdict (spec 004 US5, FR-044):
    /// `X-Spam-Score`, `X-Rspamd-Action` always; `X-Spam: Yes` and a
    /// SpamAssassin-style `X-Spam-Status` only when the verdict is spam.
    #[must_use]
    pub fn enrichment_headers(&self) -> Vec<(String, String)> {
        let mut h = vec![
            ("X-Spam-Score".to_string(), format!("{:.2}", self.score)),
            (
                "X-Rspamd-Action".to_string(),
                self.action.rspamd_name().to_string(),
            ),
        ];
        if self.action.is_spam() {
            h.push(("X-Spam".to_string(), "Yes".to_string()));
            h.push((
                "X-Spam-Status".to_string(),
                format!("Yes, score={:.2}", self.score),
            ));
        }
        h
    }

    /// Symbol names sorted deterministically (spec 004 US5, T036).
    #[must_use]
    pub fn sorted_symbols(&self) -> Vec<String> {
        let mut s = self.symbols.clone();
        s.sort();
        s
    }

    /// The result row streamed to the scan-results channel: a stable, sorted,
    /// deterministic record `{msgid, action, score, symbols, reason}` (FR-045).
    #[must_use]
    pub fn result_row(&self, msgid: &str, reason: &str) -> serde_json::Value {
        serde_json::json!({
            "msgid": msgid,
            "action": self.action.rspamd_name(),
            "score": self.score,
            "symbols": self.sorted_symbols(),
            "reason": reason,
        })
    }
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
