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

/// How much work an event stream holds (spec 009 FR-015).
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamStatus {
    pub stream: String,
    /// Events nobody has read yet; `None` if the server cannot tell.
    pub waiting: Option<u64>,
    /// Events read but not stored yet.
    pub unacknowledged: u64,
    pub oldest_age_secs: Option<u64>,
    /// Events set aside because they can never be stored.
    pub dead_lettered: u64,
}

/// Probes the durable event buffer + Postgres liveness.
#[async_trait]
pub trait BufferProbe: Send + Sync {
    async fn status(&self) -> BufferStatus;
    /// Every ingest stream, or why they cannot be read. Must not hang.
    async fn streams(&self) -> iris_core::DomainResult<Vec<StreamStatus>>;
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
