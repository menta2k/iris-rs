//! The `log-stream` worker (spec FR-038/FR-039, SC-006): consume KumoMTA log
//! records from a Redis stream, persist them idempotently (dedupe on
//! `kumo_id`), and auto-suppress recipients of hard bounces per global settings.
//!
//! The ingestion step is factored into [`LogIngestor`] — a pure, dependency-
//! injected unit that is unit-testable without Redis or a database.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{is_hard_bounce, parse_record, DomainResult, MailRecordRepository, Suppressor};
use iris_redis::Consumer;
use serde_json::Value;

use crate::Worker;

/// Settings that steer auto-suppression (resolved from global settings).
#[derive(Debug, Clone)]
pub struct IngestSettings {
    pub auto_suppress_hard_bounces: bool,
    pub suppression_ttl_secs: Option<u64>,
}

impl Default for IngestSettings {
    fn default() -> Self {
        Self {
            auto_suppress_hard_bounces: true,
            suppression_ttl_secs: None,
        }
    }
}

/// Outcome of ingesting one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ingested {
    /// A new row was written (false means it was a duplicate).
    pub inserted: bool,
    /// A suppression entry was created for a hard bounce.
    pub suppressed: bool,
}

/// A fire-and-forget sink for live mail-record events (wired to the SSE topic in
/// `bin/iris`). Kept trait-shaped so `iris-workers` stays decoupled from axum.
pub trait MailEventSink: Send + Sync {
    /// Publish a compact JSON line describing a newly ingested record.
    fn publish(&self, json: String);
}

/// Parses + persists + auto-suppresses a single log record.
#[derive(Clone)]
pub struct LogIngestor {
    records: Arc<dyn MailRecordRepository>,
    suppressor: Arc<dyn Suppressor>,
    settings: IngestSettings,
    events: Option<Arc<dyn MailEventSink>>,
}

impl std::fmt::Debug for LogIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogIngestor")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl LogIngestor {
    #[must_use]
    pub fn new(
        records: Arc<dyn MailRecordRepository>,
        suppressor: Arc<dyn Suppressor>,
        settings: IngestSettings,
    ) -> Self {
        Self {
            records,
            suppressor,
            settings,
            events: None,
        }
    }

    /// Attach a live-events sink (SSE). Builder-style, immutable.
    #[must_use]
    pub fn with_events(mut self, events: Arc<dyn MailEventSink>) -> Self {
        self.events = Some(events);
        self
    }

    /// Ingest one already-parsed JSON log record.
    ///
    /// # Errors
    /// Propagates parse/persist/suppress errors.
    pub async fn ingest(&self, value: &Value) -> DomainResult<Ingested> {
        let rec = parse_record(value)?;
        let hard_bounce = is_hard_bounce(&rec.kind);
        let recipient = rec.recipient.clone();
        let event = serde_json::json!({
            "topic": "mail",
            "kumo_id": rec.kumo_id,
            "type": rec.kind,
            "recipient": rec.recipient,
            "domain": rec.domain,
        })
        .to_string();

        let inserted = self.records.insert(rec).await?;
        if inserted {
            if let Some(sink) = &self.events {
                sink.publish(event);
            }
        }

        // Only suppress once (on first insert) to keep redelivery idempotent.
        let mut suppressed = false;
        if inserted && hard_bounce && self.settings.auto_suppress_hard_bounces {
            if let Some(address) = recipient {
                self.suppressor
                    .suppress(&address, "hard-bounce", self.settings.suppression_ttl_secs)
                    .await?;
                suppressed = true;
            }
        }
        Ok(Ingested {
            inserted,
            suppressed,
        })
    }
}

/// The supervised worker: reads the stream in a loop and ingests each entry.
/// Each record is carried in the entry's `record` field as a JSON string.
pub struct LogStreamWorker {
    consumer: Consumer,
    ingestor: LogIngestor,
}

impl std::fmt::Debug for LogStreamWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogStreamWorker").finish_non_exhaustive()
    }
}

impl LogStreamWorker {
    #[must_use]
    pub fn new(consumer: Consumer, ingestor: LogIngestor) -> Self {
        Self { consumer, ingestor }
    }
}

#[async_trait]
impl Worker for LogStreamWorker {
    fn name(&self) -> String {
        "log-stream".to_string()
    }

    async fn run(&self) -> DomainResult<()> {
        loop {
            // First reclaim any work abandoned by a crashed consumer, then read.
            let mut batch = self.consumer.reclaim(30_000, 64).await.unwrap_or_default();
            batch.extend(self.consumer.read(64, 5_000).await?);

            // Ack-gating (spec 002-cluster-ha US2 / research D2): ACK an entry
            // only once it is durably persisted (or is unpersistable "poison").
            // A transient failure — e.g. Postgres unreachable — leaves the entry
            // pending in the consumer group so it is redelivered and retried
            // after recovery. The clustered Valkey is therefore the durable
            // buffer, and redelivery is safe because persistence dedups on
            // `kumo_id`. Nothing is lost during a database outage.
            let mut done = Vec::with_capacity(batch.len());
            for msg in batch {
                match msg.fields.get("record") {
                    Some(raw) => match serde_json::from_str::<Value>(raw) {
                        Ok(value) => match self.ingestor.ingest(&value).await {
                            Ok(_) => done.push(msg.id), // persisted ⇒ safe to ack
                            Err(e) => {
                                // Transient (e.g. DB down): do NOT ack — keep it
                                // buffered for redelivery.
                                tracing::warn!(id = %msg.id, "log ingest failed, leaving pending for retry: {e}");
                            }
                        },
                        // Malformed JSON can never succeed — dead-letter it for
                        // inspection, then ack so it does not wedge the stream.
                        Err(e) => {
                            if let Err(dl) = self
                                .consumer
                                .dead_letter(&msg, &format!("bad log json: {e}"))
                                .await
                            {
                                tracing::warn!(id = %msg.id, "dead-letter write failed: {dl}");
                            }
                            tracing::warn!(id = %msg.id, "bad log json, dead-lettered + acked: {e}");
                            done.push(msg.id);
                        }
                    },
                    // No `record` field ⇒ nothing to persist; ack it.
                    None => done.push(msg.id),
                }
            }
            if !done.is_empty() {
                self.consumer.ack(&done).await?;
            }
        }
    }
}
