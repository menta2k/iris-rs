//! Publishes the status of this node's workers, so that any node can show the
//! whole cluster (spec 009 D10).

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use iris_core::{DomainError, DomainResult, WorkerStatus, WorkerStatusRepository};
use tokio::time::MissedTickBehavior;

use crate::{WorkerRegistry, WorkerState};

const INTERVAL: Duration = Duration::from_secs(10);
/// A slower database is treated as unavailable; the next round tries again.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Copies a [`WorkerRegistry`] to the shared store.
#[derive(Clone)]
pub struct StatusPublisher {
    store: Arc<dyn WorkerStatusRepository>,
    registry: WorkerRegistry,
    node_id: String,
}

impl std::fmt::Debug for StatusPublisher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusPublisher")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

impl StatusPublisher {
    pub fn new(
        store: Arc<dyn WorkerStatusRepository>,
        registry: WorkerRegistry,
        node_id: impl Into<String>,
    ) -> Self {
        Self {
            store,
            registry,
            node_id: node_id.into(),
        }
    }

    /// Publish every 10 seconds, for ever. Not a supervised worker: its failures
    /// could not be recorded anywhere, and show as stalled workers.
    pub async fn run(&self) {
        let mut ticks = tokio::time::interval(INTERVAL);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut failing = false;
        loop {
            ticks.tick().await;
            let result = self.publish(None).await;
            if let (Err(e), false) = (&result, failing) {
                tracing::warn!("worker status not published, will keep trying: {e}");
            }
            failing = result.is_err();
        }
    }

    /// Tell the others that this node shuts down on purpose.
    ///
    /// # Errors
    /// The storage error; its workers will then show as stalled.
    pub async fn publish_stopped(&self) -> DomainResult<()> {
        self.publish(Some(WorkerState::Stopped)).await
    }

    async fn publish(&self, state: Option<WorkerState>) -> DomainResult<()> {
        let workers: Vec<WorkerStatus> = self
            .registry
            .snapshot()
            .into_iter()
            .map(|w| WorkerStatus {
                node_id: self.node_id.clone(),
                worker: w.worker,
                state: state.unwrap_or(w.state).as_str().to_string(),
                heartbeat_at: w.heartbeat_at,
                last_success_at: w.last_success_at,
                restarts: i64::try_from(w.restarts).unwrap_or(i64::MAX),
                last_error: w.last_error,
                started_at: w.started_at,
                stalled: false,
            })
            .collect();
        tokio::time::timeout(
            TIMEOUT,
            self.store.publish(&self.node_id, Utc::now(), &workers),
        )
        .await
        .unwrap_or_else(|_| Err(DomainError::dependency("database: timed out")))
    }
}
