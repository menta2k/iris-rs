//! Carries out the retention policies once a day (spec 010 US5).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_core::{DomainError, DomainResult, ErrorKind, RetentionRepository};

use crate::Job;

/// How often to look whether a run is due.
const CHECK_EVERY: Duration = Duration::from_secs(600);

pub struct RetentionJob {
    repo: Arc<dyn RetentionRepository>,
}

impl std::fmt::Debug for RetentionJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetentionJob").finish_non_exhaustive()
    }
}

impl RetentionJob {
    #[must_use]
    pub fn new(repo: Arc<dyn RetentionRepository>) -> Self {
        Self { repo }
    }
}

#[async_trait]
impl Job for RetentionJob {
    fn name(&self) -> String {
        "retention".into()
    }

    fn interval(&self) -> Duration {
        CHECK_EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        self.repo.tidy().await?;
        let state = self.repo.state().await?;
        let recent = |at| Utc::now() - at < chrono::Duration::days(1);
        if state.confirmed_at.is_none() || state.last_run_at.is_some_and(recent) {
            return Ok(());
        }
        let results = match self.repo.run().await {
            // An operator started it at this moment.
            Err(e) if e.kind() == ErrorKind::Conflict => return Ok(()),
            other => other?,
        };
        let failed: Vec<_> = results
            .iter()
            .filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.table)))
            .collect();
        if !failed.is_empty() {
            return Err(DomainError::internal(failed.join("; ")));
        }
        tracing::info!(
            dropped = results.iter().map(|r| r.dropped).sum::<i64>(),
            compressed = results.iter().map(|r| r.compressed).sum::<i64>(),
            "retention done"
        );
        Ok(())
    }
}
