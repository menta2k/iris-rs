//! The `log-stream` worker (spec FR-038/FR-039, SC-006): consume KumoMTA log
//! records from a Redis stream, store each one once, and suppress recipients
//! whose address was rejected as bad.
//!
//! The ingestion step is factored into [`LogIngestor`] — a pure, dependency-
//! injected unit that is unit-testable without Redis or a database.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{
    bounce_fault, is_hard_bounce, parse_record, BounceFault, DomainError, DomainResult,
    IngestOutcome, IngestRepository, NewMailRecord, NewSuppression,
};
use iris_redis::StreamMessage;
use serde_json::Value;

use crate::stream_loop::{consume, EntryHandler, StreamSource};
use crate::{Worker, WorkerContext};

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

/// A fire-and-forget sink for live mail-record events (wired to the SSE topic in
/// `bin/iris`). Kept trait-shaped so `iris-workers` stays decoupled from axum.
pub trait MailEventSink: Send + Sync {
    /// Publish a compact JSON line describing a newly ingested record.
    fn publish(&self, json: String);
}

/// Parses + persists + auto-suppresses a single log record.
#[derive(Clone)]
pub struct LogIngestor {
    repo: Arc<dyn IngestRepository>,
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
    pub fn new(repo: Arc<dyn IngestRepository>, settings: IngestSettings) -> Self {
        Self {
            repo,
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
    /// Validation error for a record that can never be stored; otherwise
    /// propagates storage errors.
    pub async fn ingest(&self, value: &Value) -> DomainResult<IngestOutcome> {
        let rec = parse_record(value)?;
        let suppression = self.suppression_for(&rec);
        let event = serde_json::json!({
            "topic": "mail",
            "kumo_id": rec.kumo_id,
            "type": rec.kind,
            "recipient": rec.recipient,
            "domain": rec.domain,
        })
        .to_string();

        let outcome = self.repo.ingest_mail(rec, suppression).await?;
        if outcome.inserted {
            if let Some(sink) = &self.events {
                sink.publish(event);
            }
        }
        Ok(outcome)
    }

    /// The suppression this record calls for: only when the recipient's address
    /// itself was permanently rejected (spec 009 FR-018).
    fn suppression_for(&self, rec: &NewMailRecord) -> Option<NewSuppression> {
        if !self.settings.auto_suppress_hard_bounces || !is_hard_bounce(&rec.kind) {
            return None;
        }
        let cause = [&rec.response, &rec.diagnostic]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ");
        if bounce_fault(&cause) != BounceFault::Recipient {
            return None;
        }
        Some(NewSuppression {
            address: rec.recipient.clone()?,
            mailclass: String::new(),
            reason: "hard-bounce".into(),
            source: "log".into(),
            ttl_secs: self.settings.suppression_ttl_secs,
        })
    }
}

#[async_trait]
impl EntryHandler for LogIngestor {
    /// The record is a JSON string in the entry's `record` field.
    async fn handle(&self, entry: &StreamMessage) -> DomainResult<()> {
        let raw = entry
            .fields
            .get("record")
            .ok_or_else(|| DomainError::validation("log entry has no record field"))?;
        let value = serde_json::from_str::<Value>(raw)
            .map_err(|e| DomainError::validation(format!("bad log json: {e}")))?;
        self.ingest(&value).await.map(|_| ())
    }
}

/// The supervised worker: reads the stream and ingests each entry.
#[derive(Debug)]
pub struct LogStreamWorker {
    source: StreamSource,
    ingestor: LogIngestor,
}

impl LogStreamWorker {
    #[must_use]
    pub fn new(source: StreamSource, ingestor: LogIngestor) -> Self {
        Self { source, ingestor }
    }
}

#[async_trait]
impl Worker for LogStreamWorker {
    fn name(&self) -> String {
        "log-stream".to_string()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        consume(&self.source, &self.ingestor, ctx).await
    }
}
