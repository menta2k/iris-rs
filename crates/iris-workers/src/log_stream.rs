//! The `log-stream` worker (spec FR-038/FR-039, SC-006): consume KumoMTA log
//! records from a Redis stream, store each one once, and suppress recipients
//! whose address was rejected as bad.
//!
//! The ingestion step is factored into [`LogIngestor`] — a pure, dependency-
//! injected unit that is unit-testable without Redis or a database.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::{
    bounce_fault, event_key, is_delivery, is_expiration, is_final, is_hard_bounce, parse_record,
    BounceFault, DomainError, DomainResult, IngestEffect, IngestOutcome, IngestRepository,
    NewMailRecord,
};
use iris_redis::StreamMessage;
use serde_json::Value;

use crate::settings::{failure_effect, SettingsProvider};
use crate::stream_loop::{consume, EntryHandler, Handled, StreamSource};
use crate::{Worker, WorkerContext};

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
    settings: Arc<SettingsProvider>,
    events: Option<Arc<dyn MailEventSink>>,
}

impl std::fmt::Debug for LogIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogIngestor").finish_non_exhaustive()
    }
}

impl LogIngestor {
    #[must_use]
    pub fn new(repo: Arc<dyn IngestRepository>, settings: Arc<SettingsProvider>) -> Self {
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
        if !is_final(&rec.kind) {
            // Stored as the result, it would hide the real one (spec 012 FR-004).
            let inserted = self.repo.ingest_event(rec, &event_key(value)).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        }
        let effect = effect_of(&rec, &*self.settings.current().await?);
        let event = serde_json::json!({
            "topic": "mail",
            "kumo_id": rec.kumo_id,
            "type": rec.kind,
            "recipient": rec.recipient,
            "domain": rec.domain,
        })
        .to_string();

        let outcome = self.repo.ingest_mail(rec, effect).await?;
        if outcome.inserted {
            if let Some(sink) = &self.events {
                sink.publish(event);
            }
        }
        Ok(outcome)
    }
}

/// What this record means for its recipient (spec 009 FR-018).
fn effect_of(rec: &NewMailRecord, settings: &GlobalSettings) -> IngestEffect {
    let Some(address) = rec.recipient.clone() else {
        return IngestEffect::None;
    };
    if is_delivery(&rec.kind) {
        return IngestEffect::Delivered { address };
    }
    let expired = is_expiration(&rec.kind);
    if !expired && !is_hard_bounce(&rec.kind) {
        return IngestEffect::None;
    }
    let cause = [&rec.response, &rec.diagnostic]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let fault = match bounce_fault(&cause) {
        // Waiting in vain is no proof that the address is bad.
        BounceFault::Recipient if expired => BounceFault::Unclear,
        fault => fault,
    };
    failure_effect(settings, fault, address, "hard-bounce".into(), "log")
}

#[async_trait]
impl EntryHandler for LogIngestor {
    /// The record is a JSON string in the entry's `record` field.
    async fn handle(&self, entry: &StreamMessage) -> DomainResult<Handled> {
        let raw = entry
            .fields
            .get("record")
            .ok_or_else(|| DomainError::validation("log entry has no record field"))?;
        let value = serde_json::from_str::<Value>(raw)
            .map_err(|e| DomainError::validation(format!("bad log json: {e}")))?;
        self.ingest(&value).await.map(|_| Handled::Done)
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
