//! The `rspamd-ingest` worker (spec FR-033): consume rspamd scan verdicts and
//! persist them. Ingestion is factored into [`RspamdIngestor`] for testing.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult, RspamdRepository};
use iris_redis::Consumer;
use serde_json::Value;

use crate::{Worker, WorkerContext};

/// Parses + persists a single rspamd verdict.
#[derive(Clone)]
pub struct RspamdIngestor {
    results: Arc<dyn RspamdRepository>,
}

impl std::fmt::Debug for RspamdIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RspamdIngestor").finish_non_exhaustive()
    }
}

impl RspamdIngestor {
    #[must_use]
    pub fn new(results: Arc<dyn RspamdRepository>) -> Self {
        Self { results }
    }

    /// Ingest one rspamd result object: `{ message_id, score, action, symbols }`.
    ///
    /// # Errors
    /// Validation error if `message_id` is missing; otherwise persistence errors.
    pub async fn ingest(&self, value: &Value) -> DomainResult<()> {
        let message_id = value
            .get("message_id")
            .and_then(Value::as_str)
            .ok_or_else(|| DomainError::validation("rspamd result missing message_id"))?;
        let score = value.get("score").and_then(Value::as_f64).unwrap_or(0.0);
        let action = value
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("no action");
        let symbols = value
            .get("symbols")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        self.results
            .record(message_id, score, action, symbols)
            .await
    }
}

/// Supervised rspamd-results stream worker. Entries carry a `result` JSON field.
pub struct RspamdWorker {
    consumer: Consumer,
    ingestor: RspamdIngestor,
}

impl std::fmt::Debug for RspamdWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RspamdWorker").finish_non_exhaustive()
    }
}

impl RspamdWorker {
    #[must_use]
    pub fn new(consumer: Consumer, ingestor: RspamdIngestor) -> Self {
        Self { consumer, ingestor }
    }
}

#[async_trait]
impl Worker for RspamdWorker {
    fn name(&self) -> String {
        "rspamd-ingest".to_string()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            let batch = self.consumer.read(64, 5_000).await?;
            // Ack-gating (US2 / research D2): ack on success or on unparseable
            // "poison"; a transient failure (e.g. Postgres down) stays pending.
            let mut done = Vec::with_capacity(batch.len());
            for msg in batch {
                match msg.fields.get("result") {
                    Some(raw) => match serde_json::from_str::<Value>(raw) {
                        Ok(v) => match self.ingestor.ingest(&v).await {
                            Ok(()) => done.push(msg.id),
                            Err(e) => {
                                tracing::warn!(id = %msg.id, "rspamd ingest failed, leaving pending for retry: {e}")
                            }
                        },
                        Err(e) => {
                            if let Err(dl) = self
                                .consumer
                                .dead_letter(&msg, &format!("bad rspamd json: {e}"))
                                .await
                            {
                                tracing::warn!(id = %msg.id, "dead-letter write failed: {dl}");
                            }
                            tracing::warn!(id = %msg.id, "bad rspamd json, dead-lettered + acked: {e}");
                            done.push(msg.id);
                        }
                    },
                    None => done.push(msg.id),
                }
            }
            if !done.is_empty() {
                self.consumer.ack(&done).await?;
            }
        }
    }
}
