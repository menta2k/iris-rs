//! The status of background workers across all nodes (spec 009 US4).

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::DomainResult;

/// Longest stored error text.
pub const MAX_WORKER_ERROR_CHARS: usize = 500;

/// One worker on one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerStatus {
    pub node_id: String,
    pub worker: String,
    /// `starting`, `running`, `waiting` or `stopped`.
    pub state: String,
    pub heartbeat_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    /// Since the process started.
    pub restarts: i64,
    pub last_error: Option<String>,
    pub started_at: DateTime<Utc>,
    /// Silent for over a minute without having stopped. Derived when read.
    pub stalled: bool,
}

impl WorkerStatus {
    /// Doing its job, or about to.
    #[must_use]
    pub fn is_healthy(&self) -> bool {
        !self.stalled && self.state != "waiting"
    }
}

/// Where nodes publish the status of their workers for each other.
#[async_trait]
pub trait WorkerStatusRepository: Send + Sync {
    /// Replace everything known about `node_id`. `clock` is the time on that
    /// node, so that clocks that differ do not distort the ages.
    async fn publish(
        &self,
        node_id: &str,
        clock: DateTime<Utc>,
        workers: &[WorkerStatus],
    ) -> DomainResult<()>;
    /// All nodes, ordered by node and worker.
    async fn list(&self) -> DomainResult<Vec<WorkerStatus>>;
    /// Suppression changes that the fast lookup does not have yet.
    async fn pending_suppression_syncs(&self) -> DomainResult<i64>;
}
