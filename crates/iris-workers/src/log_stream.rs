//! The `log-stream` worker (spec FR-038/FR-039, SC-006): consume KumoMTA log
//! records from a Redis stream, store each one once, and suppress recipients
//! whose address was rejected as bad.
//!
//! The ingestion step is factored into [`LogIngestor`] — a pure, dependency-
//! injected unit that is unit-testable without Redis or a database.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::cause::{recognise, Cause};
use iris_core::cause_policy::Failed;
use iris_core::{
    event_key, is_delivery, is_expiration, is_final, is_hard_bounce, parse_record, DomainError,
    DomainResult, IngestEffect, IngestOutcome, IngestRepository, NewMailRecord,
};
use iris_redis::StreamMessage;
use serde_json::Value;

use crate::settings::{failure_effect, Failure, LiveSettings, SettingsProvider};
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
        if rec.kind.eq_ignore_ascii_case(ATTEMPT) {
            // A failed attempt counts for the policy of its cause (spec 037).
            let (cause, effect) = effect_of(&rec, &self.settings.live().await?);
            let rec = NewMailRecord { cause, ..rec };
            return self
                .repo
                .ingest_attempt(rec, &event_key(value), effect)
                .await;
        }
        if !is_final(&rec.kind) {
            // Stored as the result, it would hide the real one (spec 012 FR-004).
            let inserted = self.repo.ingest_event(rec, &event_key(value)).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        }
        let (cause, effect) = effect_of(&rec, &self.settings.live().await?);
        let rec = NewMailRecord { cause, ..rec };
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

/// KumoMTA's name for an attempt that the other server put off.
const ATTEMPT: &str = "TransientFailure";
/// Iris or KumoMTA refused the mail when it was submitted.
const REJECTION: &str = "Rejection";

/// The cause of the failure this record reports, as stored with it, and what the record
/// means for its recipient (spec 009 FR-018, spec 037).
fn effect_of(rec: &NewMailRecord, live: &LiveSettings) -> (Option<String>, IngestEffect) {
    let Some(address) = rec.recipient.clone() else {
        return (None, IngestEffect::None);
    };
    // A mailbox of an own inbound route (spec 042): what its server answers, good or bad,
    // says nothing about sending to that address elsewhere.
    let own_route = rec
        .queue
        .as_deref()
        .is_some_and(iris_core::lmtp::is_route_queue);
    if is_delivery(&rec.kind) {
        let effect = if own_route {
            IngestEffect::None
        } else {
            IngestEffect::Delivered { address }
        };
        return (None, effect);
    }
    let answer = [&rec.response, &rec.diagnostic]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let expired = is_expiration(&rec.kind);
    if own_route {
        let failed = !rec.kind.eq_ignore_ascii_case(REJECTION);
        let cause = name(recognise(&answer)).filter(|_| failed && !expired);
        return (cause, IngestEffect::None);
    }
    let failed = if rec.kind.eq_ignore_ascii_case(ATTEMPT) {
        Failed::Attempt
    } else if expired || is_hard_bounce(&rec.kind) {
        Failed::Finally { expired }
    } else {
        // Of our own refusals only a missing domain says something about the recipient.
        let missing =
            rec.kind.eq_ignore_ascii_case(REJECTION) && recognise(&answer) == Cause::DomainMissing;
        return (
            missing.then(|| name(Cause::DomainMissing)).flatten(),
            IngestEffect::None,
        );
    };
    let (cause, effect) = failure_effect(
        live,
        Failure {
            address,
            response: &answer,
            failed,
            hard_reason: "hard-bounce".into(),
            source: "log",
            own: rec.peer.is_none(),
        },
    );
    // An expired message says only that it waited too long.
    (name(cause).filter(|_| !expired), effect)
}

/// As stored; nothing for an answer that was not recognised.
fn name(cause: Cause) -> Option<String> {
    (cause != Cause::Unknown).then(|| cause.as_str().to_string())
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
