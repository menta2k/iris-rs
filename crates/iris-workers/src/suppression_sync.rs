//! The `suppression-sync` worker: repairs the Redis suppression lookup whenever
//! it differs from the durable list (spec 009 FR-003/FR-004). Changes are
//! normally applied right away; this is the safety net.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainResult, SuppressionProjection};

use crate::{Worker, WorkerContext};

const INTERVAL: Duration = Duration::from_secs(1);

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
}

#[async_trait]
impl Worker for SuppressionSyncWorker {
    fn name(&self) -> String {
        "suppression-sync".to_string()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            let updated = self.projection.sync_pending().await?;
            ctx.success();
            if updated > 0 {
                tracing::debug!(updated, "suppression lookup updated");
            }
            tokio::time::sleep(INTERVAL).await;
        }
    }
}
