//! `iris-mta` — the KumoMTA (`kumod`) adapter. Writes the generated policy and
//! triggers reload/restart. A [`StubMta`] records applies in memory so the whole
//! system runs with no live MTA (spec FR-047, research §9).
//!
//! NOTE (spec Assumptions): before implementing the live HTTP/CLI adapter,
//! verify the current KumoMTA admin API and reload/restart semantics against
//! docs.kumomta.com for the target `kumod` version.

use std::sync::Mutex;

use async_trait::async_trait;
use iris_core::node_services::MtaState;
use iris_core::{DomainResult, RenderedPolicy};
use uuid::Uuid;

mod admin;
mod compose;
pub mod inspect;
mod live;
mod metrics;
pub mod mime;
mod submit;
pub use admin::{ActiveSuspension, QueueSample};
pub use compose::{text_message, TextMessage};
pub use live::{Hook, LiveKumoMta};
pub use submit::{
    choose_listener, sender_from_header, Destination, HandoverError, Receipt, Rejection,
    SmtpSubmitter, Stage, StubSubmitter, Submission, Submitter, Target, Times,
};

/// Result of applying a policy to the MTA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyOutcome {
    /// Where the policy was written.
    pub applied_path: String,
    /// Whether a restart (vs reload) was performed.
    pub restarted: bool,
    /// True when a restart was required but no restart hook was configured, so
    /// the apply fell back to a reload and a manual restart is still needed.
    pub manual_restart_required: bool,
    /// Human-readable summary.
    pub summary: String,
}

/// A queue as reported by the MTA.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct QueueInfo {
    pub name: String,
    pub messages: u64,
    pub status: String, // active | suspended
}

/// A queue/service control command the MTA can execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MtaCommand {
    /// Replaces an earlier one for the same queue. `secs`: `None` until resumed. `id` is
    /// Iris' own.
    SuspendQueue {
        queue: String,
        id: Uuid,
        secs: Option<u64>,
    },
    /// By KumoMTA's id.
    CancelSuspension(String),
    /// Cancels all suspensions for exactly this queue, whoever made them.
    ResumeQueue(String),
    /// Bounces what is waiting now.
    BounceQueue(String),
    /// Makes all waiting messages due.
    RetryQueue(String),
    /// Gives the waiting messages of a queue another group (spec 052).
    MoveQueue(iris_core::queue_move::MoveOrder),
    ReloadService,
    RestartService,
}

/// Abstracts driving `kumod`. Business logic depends on this, not on a concrete
/// transport (Principle VI).
#[async_trait]
pub trait MtaAdapter: Send + Sync {
    /// Write `rendered` and reload or restart. `restart` is the caller's decision
    /// (derived from the init-block checksum diff).
    async fn apply_config(
        &self,
        rendered: &RenderedPolicy,
        restart: bool,
    ) -> DomainResult<ApplyOutcome>;

    /// List the MTA's queues (empty in stub mode unless seeded).
    async fn list_queues(&self) -> DomainResult<Vec<QueueInfo>> {
        Ok(Vec::new())
    }

    /// All messages, also those that are being sent right now.
    async fn message_count(&self) -> DomainResult<u64> {
        Ok(0)
    }

    /// Fails if the MTA does not answer or cannot use its policy.
    async fn check(&self) -> DomainResult<()> {
        Ok(())
    }

    /// Looks at up to `limit` messages. `None` if there is no such queue.
    async fn inspect_queue(&self, _queue: &str, _limit: u32) -> DomainResult<Option<QueueSample>> {
        Ok(None)
    }

    /// The suspensions of queues that are in force.
    async fn suspensions(&self) -> DomainResult<Vec<ActiveSuspension>> {
        Ok(Vec::new())
    }

    /// Whether the MTA needs a restart whatever has changed in the policy: it has never
    /// loaded a generated one, or passwords changed since it started.
    fn needs_restart(&self) -> bool {
        false
    }

    /// What is known about KumoMTA on this host. It never fails: problems are the result.
    async fn state(&self) -> MtaState {
        MtaState {
            stub: true,
            ..MtaState::default()
        }
    }

    /// Execute a queue/service control command. Returns a human-readable summary.
    async fn execute(&self, command: MtaCommand) -> DomainResult<String>;
}

/// In-memory stub MTA. Records the last applied policy; never touches disk or a
/// live process.
#[derive(Debug, Default)]
pub struct StubMta {
    config_path: String,
    has_restart_hook: bool,
    last: Mutex<Option<(RenderedPolicy, bool)>>,
    suspensions: Mutex<Vec<ActiveSuspension>>,
    queues: Mutex<Vec<QueueInfo>>,
}

impl StubMta {
    #[must_use]
    pub fn new(config_path: impl Into<String>, has_restart_hook: bool) -> Self {
        Self {
            config_path: config_path.into(),
            has_restart_hook,
            last: Mutex::new(None),
            suspensions: Mutex::default(),
            queues: Mutex::default(),
        }
    }

    /// Queues with waiting mail, for tests. A move empties its queue.
    pub fn seed_queues(&self, queues: &[(&str, u64)]) {
        let queue = |(name, messages): &(&str, u64)| QueueInfo {
            name: (*name).to_string(),
            messages: *messages,
            status: "active".into(),
        };
        *self.queues.lock().expect("stub mutex") = queues.iter().map(queue).collect();
    }

    /// The last applied policy, if any (for tests/preview).
    #[must_use]
    pub fn last_applied(&self) -> Option<RenderedPolicy> {
        self.last
            .lock()
            .expect("stub mutex")
            .as_ref()
            .map(|(p, _)| p.clone())
    }
}

#[async_trait]
impl MtaAdapter for StubMta {
    async fn apply_config(
        &self,
        rendered: &RenderedPolicy,
        restart: bool,
    ) -> DomainResult<ApplyOutcome> {
        let manual_restart_required = restart && !self.has_restart_hook;
        let effective_restart = restart && self.has_restart_hook;
        *self.last.lock().expect("stub mutex") = Some((rendered.clone(), effective_restart));
        let summary = if manual_restart_required {
            "stub: wrote policy, reloaded (restart required but no restart hook — manual restart needed)"
        } else if effective_restart {
            "stub: wrote policy and restarted"
        } else {
            "stub: wrote policy and reloaded"
        };
        tracing::info!(checksum = %rendered.checksum, restart = effective_restart, "stub apply");
        Ok(ApplyOutcome {
            applied_path: self.config_path.clone(),
            restarted: effective_restart,
            manual_restart_required,
            summary: summary.to_string(),
        })
    }

    async fn list_queues(&self) -> DomainResult<Vec<QueueInfo>> {
        Ok(self.queues.lock().expect("stub mutex").clone())
    }

    async fn suspensions(&self) -> DomainResult<Vec<ActiveSuspension>> {
        Ok(self.suspensions.lock().expect("stub mutex").clone())
    }

    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        let keep = |keep: &dyn Fn(&ActiveSuspension) -> bool| {
            self.suspensions.lock().expect("stub mutex").retain(keep);
        };
        let summary = match command {
            MtaCommand::SuspendQueue { queue, id, .. } => {
                keep(&|s| !s.is_for(&queue));
                let suspension = ActiveSuspension::of_iris(id.to_string(), id, &queue);
                self.suspensions
                    .lock()
                    .expect("stub mutex")
                    .push(suspension);
                format!("stub: suspended queue {queue}")
            }
            MtaCommand::CancelSuspension(id) => {
                keep(&|s| s.id != id);
                "stub: cancelled a suspension".to_string()
            }
            MtaCommand::ResumeQueue(q) => {
                keep(&|s| !s.is_for(&q));
                format!("stub: resumed queue {q}")
            }
            MtaCommand::RetryQueue(q) => format!("stub: retried queue {q}"),
            MtaCommand::MoveQueue(o) => {
                let mut queues = self.queues.lock().expect("stub mutex");
                queues.retain(|q| q.name != o.queue);
                format!("stub: moved queue {} to {}", o.queue, o.target)
            }
            MtaCommand::BounceQueue(q) => format!("stub: bounced queue {q}"),
            MtaCommand::ReloadService => "stub: reloaded service".to_string(),
            MtaCommand::RestartService => "stub: restarted service".to_string(),
        };
        tracing::info!("{summary}");
        Ok(summary)
    }
}
