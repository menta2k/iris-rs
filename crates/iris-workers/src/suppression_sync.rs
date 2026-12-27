//! The `suppression-sync` worker: repairs the Redis suppression lookup whenever
//! it differs from the durable list (spec 009 FR-003/FR-004). Changes are
//! normally applied right away; this is the safety net.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainResult, SuppressionProjection};
use tokio::time::Instant;

use crate::{Worker, WorkerContext};

const INTERVAL: Duration = Duration::from_secs(1);
const BEAT_EVERY: Duration = Duration::from_secs(20);
/// A round that takes even longer does count as hanging.
const LONGEST_ROUND: Duration = Duration::from_secs(1_800);

pub struct SuppressionSyncWorker {
    projection: Arc<dyn SuppressionProjection>,
}

impl std::fmt::Debug for SuppressionSyncWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SuppressionSyncWorker")
            .finish_non_exhaustive()
    }
}

impl SuppressionSyncWorker {
    #[must_use]
    pub fn new(projection: Arc<dyn SuppressionProjection>) -> Self {
        Self { projection }
    }

    /// One round. It takes long while importing, or while restoring a big list
    /// that Redis lost; that must not look like a hang.
    async fn sync(&self, ctx: &WorkerContext) -> DomainResult<u64> {
        let started = Instant::now();
        let mut beats = tokio::time::interval(BEAT_EVERY);
        let mut round = self.projection.sync_pending();
        loop {
            tokio::select! {
                result = &mut round => return result,
                _ = beats.tick(), if started.elapsed() < LONGEST_ROUND => ctx.beat(),
            }
        }
    }
}

#[async_trait]
impl Worker for SuppressionSyncWorker {
    fn name(&self) -> String {
        "suppression-sync".to_string()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            let updated = self.sync(ctx).await?;
            ctx.success();
            if updated > 0 {
                tracing::debug!(updated, "suppression lookup updated");
            }
            tokio::time::sleep(INTERVAL).await;
        }
    }
}
