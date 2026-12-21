//! Worker-error sink backed by the `worker_error_logs` hypertable (spec FR-040,
//! SC-009). The [`Supervisor`](crate::Supervisor) records each worker failure
//! here so operators can see crashes and restarts in the Worker Errors view.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::WorkerErrorRepository;

use crate::WorkerErrorSink;

/// A [`WorkerErrorSink`] that persists failures via a [`WorkerErrorRepository`]
/// and mirrors them to the tracing log.
#[derive(Clone)]
pub struct DbErrorSink {
    repo: Arc<dyn WorkerErrorRepository>,
}

impl std::fmt::Debug for DbErrorSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbErrorSink").finish_non_exhaustive()
    }
}

impl DbErrorSink {
    #[must_use]
    pub fn new(repo: Arc<dyn WorkerErrorRepository>) -> Self {
        Self { repo }
    }
}

#[async_trait]
impl WorkerErrorSink for DbErrorSink {
    async fn record(&self, worker: &str, error: &str) {
        tracing::error!(worker, "worker failure: {error}");
        if let Err(e) = self
            .repo
            .record(worker, error, serde_json::json!({}))
            .await
        {
            // A failing error sink must never panic the supervisor.
            tracing::error!("failed to persist worker error: {e}");
        }
    }
}
