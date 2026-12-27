//! Keeps the hourly statistics up to date (spec 013).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{AnalyticsRepository, DomainResult};

use crate::Job;

const EVERY: Duration = Duration::from_secs(60);
/// How long one run counts older mail, for example after an upgrade.
const BACKFILL_BUDGET: Duration = Duration::from_secs(20);

pub struct StatisticsJob {
    repo: Arc<dyn AnalyticsRepository>,
}

impl std::fmt::Debug for StatisticsJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatisticsJob").finish_non_exhaustive()
    }
}

impl StatisticsJob {
    #[must_use]
    pub fn new(repo: Arc<dyn AnalyticsRepository>) -> Self {
        Self { repo }
    }
}

#[async_trait]
impl Job for StatisticsJob {
    fn name(&self) -> String {
        "statistics".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        if self.repo.refresh(BACKFILL_BUDGET).await? {
            tracing::info!("statistics: older mail is still being counted");
        }
        Ok(())
    }
}
