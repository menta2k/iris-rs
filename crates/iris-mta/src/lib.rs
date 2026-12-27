//! `iris-mta` — the KumoMTA (`kumod`) adapter. Writes the generated policy and
//! triggers reload/restart. A [`StubMta`] records applies in memory so the whole
//! system runs with no live MTA (spec FR-047, research §9).
//!
//! NOTE (spec Assumptions): before implementing the live HTTP/CLI adapter,
//! verify the current KumoMTA admin API and reload/restart semantics against
//! docs.kumomta.com for the target `kumod` version.

use std::sync::Mutex;

use async_trait::async_trait;
use iris_core::{DomainResult, RenderedPolicy};

mod admin;
mod compose;
mod live;
mod metrics;
mod submit;
pub use compose::{text_message, TextMessage};
pub use live::{Hook, LiveKumoMta};
pub use submit::{
    choose_listener, sender_from_header, Destination, Receipt, Rejection, SmtpSubmitter,
    StubSubmitter, Submission, Submitter, Target,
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
    SuspendQueue(String),
    ResumeQueue(String),
    BounceQueue(String),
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
}

impl StubMta {
    #[must_use]
    pub fn new(config_path: impl Into<String>, has_restart_hook: bool) -> Self {
        Self {
            config_path: config_path.into(),
            has_restart_hook,
            last: Mutex::new(None),
        }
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

    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        let summary = match command {
            MtaCommand::SuspendQueue(q) => format!("stub: suspended queue {q}"),
            MtaCommand::ResumeQueue(q) => format!("stub: resumed queue {q}"),
            MtaCommand::BounceQueue(q) => format!("stub: bounced queue {q}"),
            MtaCommand::ReloadService => "stub: reloaded service".to_string(),
            MtaCommand::RestartService => "stub: restarted service".to_string(),
        };
        tracing::info!("{summary}");
        Ok(summary)
    }
}
