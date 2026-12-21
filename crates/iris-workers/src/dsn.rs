//! The `dsn` worker (spec FR-030): consume async DSNs, VERP-decode the
//! recipient, classify, capture the message, and auto-suppress per thresholds.
//! Ingestion is factored into [`DsnIngestor`] for dependency-injected testing.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{
    classification_suppresses, classify_bounce, decode_verp, BounceRuleRepository, DomainResult,
    NewSuppression, SuppressionRepository,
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
        }
    }

    /// Ingest a raw DSN. `verp` is the envelope return-path (for recipient
    /// recovery); `raw` is the message body used for classification + capture.
    ///
    /// # Errors
    /// Propagates persistence errors.
    pub async fn ingest(&self, verp: Option<&str>, raw: &str) -> DomainResult<DsnOutcome> {
        let recipient = verp.and_then(decode_verp);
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
        if self.auto_suppress && classification_suppresses(&classification) {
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
