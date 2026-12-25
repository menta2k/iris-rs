//! Cluster event-buffer probe (spec 002-cluster-ha US6, T028). Reports the live
//! ingest backlog — the Valkey consumer-group pending-entries (PEL) depth — and
//! whether Postgres is currently reachable, for `GET /cluster/buffer` and the
//! backpressure signal. The concrete probe spans Redis + Postgres and is wired
//! in the binary; tests use a no-op.

use async_trait::async_trait;

/// Point-in-time event-buffer health. Best-effort: a probe failure is reflected
/// as `postgres_reachable = false` / `pending_count = 0`, never an error.
#[derive(Debug, Clone, Copy)]
pub struct BufferStatus {
    /// Unacked ingest entries buffered in the Valkey PEL (events awaiting a
    /// durable Postgres write).
    pub pending_count: u64,
    /// Age in seconds of the oldest unacked entry, if any.
    pub oldest_pending_age_seconds: Option<u64>,
    /// Whether Postgres answered a liveness query just now.
    pub postgres_reachable: bool,
}

/// Probes the durable event buffer + Postgres liveness.
#[async_trait]
pub trait BufferProbe: Send + Sync {
    async fn status(&self) -> BufferStatus;
}

/// Announces a newly-published config epoch to the cluster (spec 003 US1, FR-004)
/// so peers reconcile promptly instead of waiting for their periodic tick. The
/// concrete kicker (Valkey pub/sub) is wired in the binary; it is optional and
/// best-effort — a failed kick never fails an apply, because the periodic
/// reconcile is the correctness backstop.
#[async_trait]
pub trait ConfigKicker: Send + Sync + std::fmt::Debug {
    async fn kick(&self, epoch: i64);
}
