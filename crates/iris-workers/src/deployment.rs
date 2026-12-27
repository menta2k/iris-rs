//! Moves a deployment from node to node (spec 017). Runs on the leader; a new leader
//! continues, because everything is in the database.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_cluster::next_step;
use iris_core::deployment::{Deployment, DeploymentState, Step};
use iris_core::repo::{AuditRepository, NewAuditEntry};
use iris_core::{DeploymentRepository, DomainResult};

use crate::Job;

const EVERY: Duration = Duration::from_secs(2);

pub struct DeploymentJob {
    repo: Arc<dyn DeploymentRepository>,
    audit: Arc<dyn AuditRepository>,
}

impl std::fmt::Debug for DeploymentJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeploymentJob").finish_non_exhaustive()
    }
}

impl DeploymentJob {
    #[must_use]
    pub fn new(repo: Arc<dyn DeploymentRepository>, audit: Arc<dyn AuditRepository>) -> Self {
        Self { repo, audit }
    }

    async fn record(&self, d: &Deployment, step: &Step) -> DomainResult<()> {
        let (action, success, reason) = match step {
            Step::Stop { reason, .. } => ("deployment.stop", false, Some(reason)),
            Step::Done => ("deployment.done", true, None),
            _ => return Ok(()),
        };
        self.audit
            .record(NewAuditEntry {
                actor_user_id: None,
                actor_email: None,
                action: action.into(),
                target_type: Some("deployment".into()),
                target_id: Some(d.id.to_string()),
                success,
                detail: serde_json::json!({ "version": d.version, "reason": reason }),
                request_id: None,
            })
            .await
    }
}

#[async_trait]
impl Job for DeploymentJob {
    fn name(&self) -> String {
        "deployment".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let Some(d) = self.repo.current().await? else {
            return Ok(());
        };
        if d.state != DeploymentState::Running {
            return Ok(());
        }
        let step = next_step(&d, &self.repo.presence().await?, Utc::now());
        if step != Step::Wait && self.repo.take(d.id, &step).await? {
            tracing::info!(version = d.version, ?step, "deployment goes on");
            self.record(&d, &step).await?;
        }
        Ok(())
    }
}
