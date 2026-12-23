//! `iris-workers` — supervised background tasks (the stream consumers and
//! schedulers). The [`Supervisor`] spawns each [`Worker`] as a restart-on-panic
//! Tokio task with backoff; failures are recorded to a [`WorkerErrorSink`]
//! (spec FR-045, SC-009). Concrete workers land per user story (US3+).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::DomainResult;
use tokio::task::JoinHandle;

pub mod acme;
pub mod config_reconcile;
pub mod dmarc;
pub mod dsn;
pub mod errlog;
pub mod fbl;
pub mod log_stream;
pub mod monitoring;
pub mod periodic;
pub mod rspamd;
pub mod service_control;

pub use acme::{AcmeRenewer, AcmeRenewerWorker};
pub use config_reconcile::{
    ConfigReconciler, DkimMaterializer, InjectionCredentialMaterializer, WebhookSecretMaterializer,
};
// The trait moved to iris-core (shared by the reconcile worker and the standalone
// apply path); keep re-exporting it here for callers that used iris_workers::SecretMaterializer.
pub use dmarc::{DmarcIngestor, DmarcWorker};
pub use dsn::{DsnIngestor, DsnOutcome, DsnWorker};
pub use errlog::DbErrorSink;
pub use fbl::{FblIngestor, FblOutcome};
pub use iris_core::SecretMaterializer;
pub use log_stream::{IngestSettings, Ingested, LogIngestor, LogStreamWorker, MailEventSink};
pub use monitoring::{MonitoringReconciler, MonitoringWorker};
pub use periodic::{PeriodicWorker, RetentionRunner};
pub use rspamd::{RspamdIngestor, RspamdWorker};
pub use service_control::{ServiceControlWorker, ServiceController};

/// A supervised background task. `run` is long-running; returning `Ok(())` means
/// a graceful stop (no restart), `Err` or a panic triggers a restart.
#[async_trait]
pub trait Worker: Send + Sync + 'static {
    fn name(&self) -> String;
    async fn run(&self) -> DomainResult<()>;
}

/// Sink for worker failures (spec FR-040). `iris-db` implements this against the
/// `worker_error_logs` hypertable; a logging-only default is provided here.
#[async_trait]
pub trait WorkerErrorSink: Send + Sync + 'static {
    async fn record(&self, worker: &str, error: &str);
}

/// A sink that only logs (used until the DB-backed sink is wired in US3).
#[derive(Debug, Default)]
pub struct TracingSink;

#[async_trait]
impl WorkerErrorSink for TracingSink {
    async fn record(&self, worker: &str, error: &str) {
        tracing::error!(worker, "worker failure: {error}");
    }
}

/// Spawns and restarts workers.
#[derive(Clone)]
pub struct Supervisor {
    sink: Arc<dyn WorkerErrorSink>,
    backoff: Duration,
}

impl std::fmt::Debug for Supervisor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Supervisor")
            .field("backoff", &self.backoff)
            .finish_non_exhaustive()
    }
}

impl Supervisor {
    #[must_use]
    pub fn new(sink: Arc<dyn WorkerErrorSink>, backoff: Duration) -> Self {
        Self { sink, backoff }
    }

    /// Spawn `worker`, restarting it on panic or error after a backoff. The
    /// returned handle completes only when the worker stops gracefully.
    pub fn spawn(&self, worker: Arc<dyn Worker>) -> JoinHandle<()> {
        let sink = self.sink.clone();
        let backoff = self.backoff;
        tokio::spawn(async move {
            let name = worker.name();
            loop {
                let w = worker.clone();
                // Run inside a child task so a panic is caught as a JoinError.
                let outcome = tokio::spawn(async move { w.run().await }).await;
                match outcome {
                    Ok(Ok(())) => {
                        tracing::info!(worker = %name, "worker stopped gracefully");
                        break;
                    }
                    Ok(Err(e)) => {
                        sink.record(&name, &e.to_string()).await;
                    }
                    Err(join_err) if join_err.is_panic() => {
                        sink.record(&name, "worker panicked").await;
                    }
                    Err(_) => {
                        // Task cancelled (runtime shutdown): stop.
                        break;
                    }
                }
                tokio::time::sleep(backoff).await;
            }
        })
    }
}
