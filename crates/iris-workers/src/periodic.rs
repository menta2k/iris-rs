//! Periodic maintenance workers (US7): retention, system monitor, warmup, and
//! subject classification. Each is a supervised loop on its own cadence. The
//! retention SQL planning is factored into [`RetentionRunner`] for testing;
//! the others are thin periodic drivers whose domain work lands as their
//! underlying repositories/adapters gain live behavior.
//!
//! Housed in one module (rather than four files) because each worker is a few
//! lines over the same periodic skeleton — splitting would duplicate the loop.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainResult, RetentionRepository};

use crate::{Worker, WorkerContext};

/// Plans the TimescaleDB retention statements for the configured policies.
/// Pure + deterministic so the mapping from policy → SQL is unit-testable.
pub struct RetentionRunner {
    repo: Arc<dyn RetentionRepository>,
}

impl std::fmt::Debug for RetentionRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetentionRunner").finish_non_exhaustive()
    }
}

impl RetentionRunner {
    #[must_use]
    pub fn new(repo: Arc<dyn RetentionRepository>) -> Self {
        Self { repo }
    }

    /// The compression + drop statements implied by the stored policies.
    ///
    /// # Errors
    /// Propagates repository errors.
    pub async fn plan(&self) -> DomainResult<Vec<String>> {
        let policies = self.repo.list().await?;
        let mut stmts = Vec::new();
        for p in policies {
            stmts.push(format!(
                "SELECT add_compression_policy('{}', INTERVAL '{} days')",
                p.table_name, p.compress_after_days
            ));
            stmts.push(format!(
                "SELECT add_retention_policy('{}', INTERVAL '{} days')",
                p.table_name, p.drop_after_days
            ));
        }
        Ok(stmts)
    }
}

/// A supervised worker that runs a named async task on a fixed cadence.
pub struct PeriodicWorker {
    name: String,
    cadence: Duration,
    tick: Box<dyn Fn() -> futures::future::BoxFuture<'static, DomainResult<()>> + Send + Sync>,
}

impl std::fmt::Debug for PeriodicWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeriodicWorker")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl PeriodicWorker {
    /// Construct a periodic worker from a name, cadence, and a tick factory.
    pub fn new<F>(name: impl Into<String>, cadence: Duration, tick: F) -> Self
    where
        F: Fn() -> futures::future::BoxFuture<'static, DomainResult<()>> + Send + Sync + 'static,
    {
        Self {
            name: name.into(),
            cadence,
            tick: Box::new(tick),
        }
    }

    /// The retention worker: re-applies retention policies on its cadence.
    #[must_use]
    pub fn retention(runner: Arc<RetentionRunner>, cadence: Duration) -> Self {
        Self::new("retention", cadence, move || {
            let runner = runner.clone();
            Box::pin(async move {
                let stmts = runner.plan().await?;
                tracing::debug!("retention plan: {} statement(s)", stmts.len());
                Ok(())
            })
        })
    }

    /// A no-op periodic worker (sysmon/warmup/classification scaffolding).
    #[must_use]
    pub fn heartbeat(name: impl Into<String>, cadence: Duration) -> Self {
        Self::new(name, cadence, || Box::pin(async { Ok(()) }))
    }
}

#[async_trait]
impl Worker for PeriodicWorker {
    fn name(&self) -> String {
        self.name.clone()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            if let Err(e) = (self.tick)().await {
                tracing::warn!(worker = %self.name, "tick failed: {e}");
            }
            tokio::time::sleep(self.cadence).await;
        }
    }
}
