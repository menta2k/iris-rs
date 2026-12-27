//! The loop shared by workers that read a Redis stream (spec 009 US2).
//!
//! An entry is acknowledged only once it is stored, or set aside because it can
//! never be stored. After a temporary failure it stays pending and is delivered
//! again, so Redis is the buffer during a database outage. Storing is
//! idempotent, which makes the repeated delivery safe.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult, ErrorKind};
use iris_redis::{Consumer, RedisHandle, StreamMessage};

use crate::WorkerContext;

/// Entries requested per read.
const BATCH: usize = 64;
/// How long to wait for new entries. Must stay below the Redis response timeout.
const BLOCK_MS: usize = 5_000;
/// Give up on a batch when nothing has succeeded for this long: the database is
/// then most likely down, and each attempt may take a full timeout. Quick
/// failures do not end the batch, so that a few bad entries, which come first
/// whenever they are delivered again, cannot block the ones behind them.
const PATIENCE: Duration = Duration::from_secs(10);
/// Default for [`StreamSource::reclaim_after`].
const RECLAIM_AFTER: Duration = Duration::from_secs(15);

/// Where a worker reads from. The connection is made when the worker runs, so it
/// can be created while Redis is down.
#[derive(Debug, Clone)]
pub struct StreamSource {
    pub redis: RedisHandle,
    pub stream: String,
    pub group: String,
    /// Must differ between nodes that share a group.
    pub consumer: String,
    /// Entries unacknowledged for this long are delivered again.
    pub reclaim_after: Duration,
}

impl StreamSource {
    #[must_use]
    pub fn new(
        redis: RedisHandle,
        stream: impl Into<String>,
        group: impl Into<String>,
        consumer: impl Into<String>,
    ) -> Self {
        Self {
            redis,
            stream: stream.into(),
            group: group.into(),
            consumer: consumer.into(),
            reclaim_after: RECLAIM_AFTER,
        }
    }

    async fn connect(&self) -> DomainResult<Consumer> {
        let conn = self.redis.get().await?;
        Consumer::connect(conn, &self.stream, &self.group, &self.consumer).await
    }
}

/// What became of an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handled {
    Done,
    /// Something it needs has not arrived. It stays pending and is delivered
    /// again, which is not a failure.
    NotYet,
}

/// Stores one entry. A validation error means it can never be stored.
#[async_trait]
pub(crate) trait EntryHandler: Send + Sync {
    async fn handle(&self, entry: &StreamMessage) -> DomainResult<Handled>;
}

/// Read `source` and pass each entry to `handler`, until something fails that
/// needs a restart of the worker.
pub(crate) async fn consume(
    source: &StreamSource,
    handler: &dyn EntryHandler,
    ctx: &WorkerContext,
) -> DomainResult<()> {
    let consumer = source.connect().await?;
    let reclaim_ms = usize::try_from(source.reclaim_after.as_millis()).unwrap_or(usize::MAX);
    loop {
        ctx.beat();
        let mut batch = consumer.reclaim(reclaim_ms, BATCH).await?;
        // With work in hand, do not wait for more. (0 would wait forever.)
        let block_ms = if batch.is_empty() { BLOCK_MS } else { 1 };
        batch.extend(consumer.read(BATCH, block_ms).await?);

        let outcome = process(&consumer, handler, &batch).await;
        consumer.ack(&outcome.done).await?;
        if !outcome.done.is_empty() {
            ctx.success();
        }
        if let Some(error) = outcome.stopped_by {
            return Err(error);
        }
    }
}

#[derive(Debug, Default)]
struct BatchOutcome {
    /// Entries that are finished and may be acknowledged.
    done: Vec<String>,
    /// Set when nothing could be stored (any more).
    stopped_by: Option<DomainError>,
}

async fn process(
    consumer: &Consumer,
    handler: &dyn EntryHandler,
    batch: &[StreamMessage],
) -> BatchOutcome {
    let mut outcome = BatchOutcome::default();
    let mut last_error = None;
    let mut failed = 0_usize;
    let mut last_progress = Instant::now();
    for entry in batch {
        let result = match handler.handle(entry).await {
            Err(e) if e.kind() == ErrorKind::Validation => {
                set_aside(consumer, entry, &e).await.map(|()| Handled::Done)
            }
            other => other,
        };
        match result {
            Ok(Handled::NotYet) => last_progress = Instant::now(),
            Ok(Handled::Done) => {
                last_progress = Instant::now();
                outcome.done.push(entry.id.clone());
            }
            Err(e) => {
                tracing::debug!(id = %entry.id, "event not stored: {e}");
                failed += 1;
                last_error = Some(e);
                if last_progress.elapsed() >= PATIENCE {
                    break;
                }
            }
        }
    }
    if let Some(e) = last_error {
        tracing::warn!(failed, "events not stored, they will be retried: {e}");
        if outcome.done.is_empty() || last_progress.elapsed() >= PATIENCE {
            outcome.stopped_by = Some(e);
        }
    }
    outcome
}

/// Move an entry that can never be stored to the dead-letter stream. If that
/// fails the entry stays where it is.
async fn set_aside(
    consumer: &Consumer,
    entry: &StreamMessage,
    reason: &DomainError,
) -> DomainResult<()> {
    consumer.dead_letter(entry, &reason.message).await?;
    tracing::warn!(id = %entry.id, "event set aside, it can never be stored: {reason}");
    Ok(())
}
