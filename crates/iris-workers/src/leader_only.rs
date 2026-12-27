//! Runs a [`Job`] on the leader only (spec 010 FR-016, D9). On the other nodes
//! the worker waits, so that one of them continues when the leader is lost.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_cluster::Leadership;
use iris_core::DomainResult;

use crate::{Worker, WorkerContext};

/// How often leadership is checked, also while the job runs.
const CHECK_EVERY: Duration = Duration::from_secs(5);

/// Work that must happen once per cluster.
#[async_trait]
pub trait Job: Send + Sync + 'static {
    fn name(&self) -> String;
    /// The pause between two runs.
    fn interval(&self) -> Duration;
    /// One run. It can be dropped at any `await` when this node stops being the
    /// leader. Two nodes may briefly overlap, so rows have to be claimed.
    async fn tick(&self) -> DomainResult<()>;
}

/// The worker that runs a [`Job`].
pub struct LeaderOnly<J: ?Sized> {
    leadership: Arc<dyn Leadership>,
    job: Arc<J>,
}

impl<J: ?Sized> std::fmt::Debug for LeaderOnly<J> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LeaderOnly").finish_non_exhaustive()
    }
}

impl<J: Job + ?Sized> LeaderOnly<J> {
    #[must_use]
    pub fn new(job: Arc<J>, leadership: Arc<dyn Leadership>) -> Self {
        Self { leadership, job }
    }

    /// Sleep while reporting that the worker is alive.
    async fn wait(&self, ctx: &WorkerContext, duration: Duration) {
        let mut left = duration;
        while !left.is_zero() {
            ctx.beat();
            let step = left.min(CHECK_EVERY);
            tokio::time::sleep(step).await;
            left -= step;
        }
    }

    /// Run the job once. `None` if leadership was lost before it finished.
    async fn run_once(&self, ctx: &WorkerContext) -> Option<DomainResult<()>> {
        let mut tick = self.job.tick();
        let mut checks = tokio::time::interval(CHECK_EVERY);
        loop {
            tokio::select! {
                biased;
                _ = checks.tick() => {
                    if !self.leadership.is_leader() {
                        return None;
                    }
                    ctx.beat();
                }
                result = &mut tick => return Some(result),
            }
        }
    }
}

#[async_trait]
impl<J: Job + ?Sized> Worker for LeaderOnly<J> {
    fn name(&self) -> String {
        self.job.name()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            let pause = match self.run_once(ctx).await {
                Some(result) => {
                    result?;
                    ctx.success();
                    self.job.interval()
                }
                None => CHECK_EVERY,
            };
            self.wait(ctx, pause).await;
        }
    }
}
