//! The `dsn` worker (spec FR-030): consume async DSNs, VERP-decode the
//! recipient, classify, capture the message, and suppress a bad recipient.
//! Ingestion is factored into [`DsnIngestor`] for dependency-injected testing.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{
    bounce_fault, classify_bounce, decode_verp, dsn_failure_text, parse_final_recipient,
    verify_verp_return_path, BounceFault, DomainResult, IngestRepository, NewDsn, NewSuppression,
};
use iris_redis::StreamMessage;

use crate::stream_loop::{consume, EntryHandler, StreamSource};
use crate::{Worker, WorkerContext};

/// Result of ingesting one DSN.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DsnOutcome {
    pub recipient: Option<String>,
    pub classification: String,
    pub suppressed: bool,
}

/// Parses + classifies + captures + auto-suppresses a single DSN.
#[derive(Clone)]
pub struct DsnIngestor {
    repo: Arc<dyn IngestRepository>,
    auto_suppress: bool,
    /// When set (spec 004 US1), the return-path is an HMAC VERP address: it is
    /// verified before the bounce can suppress anyone (a forged return-path never
    /// correlates — SC-002), and the failed recipient is recovered from the DSN
    /// body's `Final-Recipient`. When `None`, the legacy recipient-embedded VERP
    /// decode is used.
    verp_secret: Option<String>,
    verp_hmac_len: usize,
}

impl std::fmt::Debug for DsnIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DsnIngestor")
            .field("auto_suppress", &self.auto_suppress)
            .finish_non_exhaustive()
    }
}

impl DsnIngestor {
    #[must_use]
    pub fn new(repo: Arc<dyn IngestRepository>, auto_suppress: bool) -> Self {
        Self {
            repo,
            auto_suppress,
            verp_secret: None,
            verp_hmac_len: iris_core::VERP_DEFAULT_HMAC_LEN,
        }
    }

    /// Enable HMAC VERP verification (spec 004 US1). A bounce whose return-path
    /// does not verify against `secret` is recorded but NEVER suppresses anyone
    /// (SC-002). Builder-style, immutable.
    #[must_use]
    pub fn with_verp_secret(mut self, secret: impl Into<String>, hmac_len: usize) -> Self {
        self.verp_secret = Some(secret.into());
        self.verp_hmac_len = hmac_len;
        self
    }

    /// Recover the failed recipient from the return-path + DSN body, returning
    /// `(recipient, authentic)`. With an HMAC VERP secret configured, `authentic`
    /// is false unless the return-path verifies, and the recipient comes from the
    /// DSN body's `Final-Recipient`. Without a secret, the legacy decode is used
    /// and `authentic` is true (back-compat).
    fn recover_recipient(&self, verp: Option<&str>, raw: &str) -> (Option<String>, bool) {
        match &self.verp_secret {
            Some(secret) => {
                let verified = verp.and_then(|v| {
                    verify_verp_return_path(v, secret.as_bytes(), self.verp_hmac_len)
                });
                if verified.is_none() {
                    // Forged / non-VERP / tampered return-path: do not suppress.
                    return (parse_final_recipient(raw), false);
                }
                // Authentic bounce: recover the failed address from the body,
                // falling back to a legacy VERP decode of the return-path.
                let recipient = parse_final_recipient(raw).or_else(|| verp.and_then(decode_verp));
                (recipient, true)
            }
            None => (verp.and_then(decode_verp), true),
        }
    }

    /// Ingest a raw DSN. `verp` is the envelope return-path (for recipient
    /// recovery), `raw` the whole message, and `stream_id` the stream entry it
    /// came from, so that a redelivered entry is stored once.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest(
        &self,
        verp: Option<&str>,
        raw: &str,
        stream_id: Option<&str>,
    ) -> DomainResult<DsnOutcome> {
        let (recipient, authentic) = self.recover_recipient(verp, raw);
        let classification = classify_bounce(raw).to_string();

        // Only the recipient's own fault suppresses (spec 009 FR-018).
        let suppresses = authentic
            && self.auto_suppress
            && bounce_fault(&dsn_failure_text(raw)) == BounceFault::Recipient;
        let suppression = recipient
            .clone()
            .filter(|_| suppresses)
            .map(|address| NewSuppression {
                address,
                mailclass: String::new(),
                reason: format!("dsn:{classification}"),
                source: "dsn".into(),
                ttl_secs: None,
            });
        let dsn = NewDsn {
            stream_id: stream_id.map(str::to_string),
            verp: verp.map(str::to_string),
            recipient: recipient.clone(),
            classification: classification.clone(),
            raw: raw.to_string(),
        };
        let outcome = self.repo.ingest_dsn(dsn, suppression).await?;
        Ok(DsnOutcome {
            recipient,
            classification,
            suppressed: outcome.suppressed,
        })
    }
}

#[async_trait]
impl EntryHandler for DsnIngestor {
    /// Entries carry `verp` and `raw` fields.
    async fn handle(&self, entry: &StreamMessage) -> DomainResult<()> {
        let verp = entry.fields.get("verp").map(String::as_str);
        let raw = entry.fields.get("raw").map_or("", String::as_str);
        self.ingest(verp, raw, Some(&entry.id)).await.map(|_| ())
    }
}

/// Supervised DSN stream worker.
#[derive(Debug)]
pub struct DsnWorker {
    source: StreamSource,
    ingestor: DsnIngestor,
}

impl DsnWorker {
    #[must_use]
    pub fn new(source: StreamSource, ingestor: DsnIngestor) -> Self {
        Self { source, ingestor }
    }
}

#[async_trait]
impl Worker for DsnWorker {
    fn name(&self) -> String {
        "dsn".to_string()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        consume(&self.source, &self.ingestor, ctx).await
    }
}
