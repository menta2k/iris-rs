//! The `dsn` worker (spec FR-030): consume async DSNs, VERP-decode the
//! recipient, classify, capture the message, and auto-suppress per thresholds.
//! Ingestion is factored into [`DsnIngestor`] for dependency-injected testing.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{
    classification_suppresses, classify_bounce, decode_verp, parse_final_recipient,
    verify_verp_return_path, BounceRuleRepository, DomainResult, NewSuppression,
    SuppressionRepository,
};
use iris_redis::Consumer;

use crate::Worker;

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
    bounces: Arc<dyn BounceRuleRepository>,
    suppressions: Arc<dyn SuppressionRepository>,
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
    pub fn new(
        bounces: Arc<dyn BounceRuleRepository>,
        suppressions: Arc<dyn SuppressionRepository>,
        auto_suppress: bool,
    ) -> Self {
        Self {
            bounces,
            suppressions,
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
    /// recovery); `raw` is the message body used for classification + capture.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest(&self, verp: Option<&str>, raw: &str) -> DomainResult<DsnOutcome> {
        let (recipient, authentic) = self.recover_recipient(verp, raw);
        let classification = classify_bounce(raw).to_string();

        self.bounces
            .record_dsn(
                verp,
                recipient.as_deref(),
                Some(&classification),
                Some(raw),
                raw,
            )
            .await?;

        let mut suppressed = false;
        if authentic && self.auto_suppress && classification_suppresses(&classification) {
            if let Some(addr) = &recipient {
                self.suppressions
                    .upsert(NewSuppression {
                        address: addr.clone(),
                        mailclass: String::new(),
                        reason: format!("dsn:{classification}"),
                        source: "dsn".into(),
                        ttl_secs: None,
                    })
                    .await?;
                suppressed = true;
            }
        }
        Ok(DsnOutcome {
            recipient,
            classification,
            suppressed,
        })
    }
}

/// Supervised DSN stream worker. Entries carry `verp` and `raw` fields.
pub struct DsnWorker {
    consumer: Consumer,
    ingestor: DsnIngestor,
}

impl std::fmt::Debug for DsnWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DsnWorker").finish_non_exhaustive()
    }
}

impl DsnWorker {
    #[must_use]
    pub fn new(consumer: Consumer, ingestor: DsnIngestor) -> Self {
        Self { consumer, ingestor }
    }
}

#[async_trait]
impl Worker for DsnWorker {
    fn name(&self) -> String {
        "dsn".to_string()
    }
    async fn run(&self) -> DomainResult<()> {
        loop {
            let batch = self.consumer.read(64, 5_000).await?;
            // Ack-gating (US2 / research D2): ack only on success; a transient
            // failure (e.g. Postgres down) stays pending for redelivery.
            let mut done = Vec::with_capacity(batch.len());
            for msg in batch {
                let verp = msg.fields.get("verp").map(String::as_str);
                let raw = msg.fields.get("raw").map(String::as_str).unwrap_or("");
                match self.ingestor.ingest(verp, raw).await {
                    Ok(_) => done.push(msg.id),
                    Err(e) => {
                        tracing::warn!(id = %msg.id, "dsn ingest failed, leaving pending for retry: {e}")
                    }
                }
            }
            if !done.is_empty() {
                self.consumer.ack(&done).await?;
            }
        }
    }
}
