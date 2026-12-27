//! Moves a deployment from node to node (spec 017). Runs on the leader; a new leader
//! continues, because everything is in the database.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_cluster::next_step;
use iris_core::deployment::{Deployment, DeploymentState, Step, TurnState};
use iris_core::repo::{AuditRepository, NewAuditEntry};
use iris_core::{DeploymentRepository, DomainResult};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::Job;

const EVERY: Duration = Duration::from_secs(2);
/// After such a pause, for example of the database, the nodes could not report either.
const PAUSE: Duration = Duration::from_secs(10);
/// So they get this long before their silence counts.
const PATIENCE: Duration = Duration::from_secs(40);

#[derive(Debug, Default)]
struct Watch {
    last_look: Option<Instant>,
    patient_until: Option<Instant>,
}

impl Watch {
    /// Notes that everything could be read just now. True if that was not so shortly
    /// before, so that old reports prove nothing.
    fn after_pause(&mut self, now: Instant) -> bool {
        if self.last_look.is_none_or(|last| now - last > PAUSE) {
            self.patient_until = Some(now + PATIENCE);
        }
        self.last_look = Some(now);
        self.patient_until.is_some_and(|until| now < until)
    }
}

pub struct DeploymentJob {
    repo: Arc<dyn DeploymentRepository>,
    audit: Arc<dyn AuditRepository>,
    watch: Mutex<Watch>,
}

impl std::fmt::Debug for DeploymentJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeploymentJob").finish_non_exhaustive()
    }
}

impl DeploymentJob {
    #[must_use]
    pub fn new(repo: Arc<dyn DeploymentRepository>, audit: Arc<dyn AuditRepository>) -> Self {
        Self {
            repo,
            audit,
            watch: Mutex::default(),
        }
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
        let current = self.repo.current().await?;
        let presence = self.repo.presence().await?;
        let after_pause = self.watch.lock().await.after_pause(Instant::now());
        let Some(d) = current else {
            return Ok(());
        };
        if d.state != DeploymentState::Running {
            return Ok(());
        }
        let step = next_step(&d, &presence, Utc::now());
        let silent = matches!(&step, Step::Stop { from, .. } if *from != TurnState::Failed);
        if silent && after_pause {
            return Ok(());
        }
        if step != Step::Wait && self.repo.take(d.id, &step).await? {
            tracing::info!(version = d.version, ?step, "deployment goes on");
            self.record(&d, &step).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_counts_only_after_looking_long_enough() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut look = |secs| watch.after_pause(start + Duration::from_secs(secs));
        assert!(look(0), "a new leader");
        assert!((1..20).all(|i| look(i * 2)));
        assert!(!look(40));
        assert!(!look(50));
        assert!(look(61), "the database was away");
        assert!((62..101).all(&mut look));
        assert!(!look(101));
    }
}
