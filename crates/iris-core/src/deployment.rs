//! Configurations that go through the cluster node by node, and nodes in maintenance
//! (spec 017).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::error::DomainResult;

pub const DEFAULT_SOAK_SECS: i32 = 30;
/// KumoMTA needs up to 10 seconds to notice a changed policy.
pub const MIN_SOAK_SECS: i32 = 15;
pub const MAX_SOAK_SECS: i32 = 3_600;
/// A node that reported nothing for so long is off, or Iris is not running there.
pub const NODE_SILENT_SECS: i64 = 60;

/// How a deployment goes through the nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollout {
    pub soak_secs: i32,
    /// All nodes, in this order.
    pub order: Vec<String>,
}

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            #[must_use]
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                match text { $($text => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

text_enum!(DeploymentState {
    Running = "running",
    Stopped = "stopped",
    Done = "done",
    Cancelled = "cancelled",
});

text_enum!(
    /// `Waiting` → `Installing` → `Checking` → `Done`; or `Failed`. `Skipped`: was off, takes
    /// it when it is back. `Excluded`: failed and was left out, keeps what it has.
    TurnState {
        Waiting = "waiting",
        Installing = "installing",
        Checking = "checking",
        Done = "done",
        Failed = "failed",
        Skipped = "skipped",
        Excluded = "excluded",
    }
);

impl TurnState {
    /// Whether the node must keep the configuration it has.
    #[must_use]
    pub fn holds(self) -> bool {
        matches!(self, Self::Waiting | Self::Failed | Self::Excluded)
    }
}

/// One node's part of a deployment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Turn {
    pub node_id: String,
    pub state: TurnState,
    pub started_at: Option<DateTime<Utc>>,
    pub installed_at: Option<DateTime<Utc>>,
    /// Since when KumoMTA answers.
    pub healthy_since: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub checked_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Deployment {
    pub id: i64,
    pub version: i64,
    pub previous_version: Option<i64>,
    pub state: DeploymentState,
    pub soak_secs: i32,
    /// Why it stopped.
    pub reason: Option<String>,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    /// In order.
    pub nodes: Vec<Turn>,
}

/// What is known of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePresence {
    pub node_id: String,
    pub maintenance: bool,
    /// Whether it reported within [`NODE_SILENT_SECS`].
    pub answers: bool,
}

/// What happens next in a running deployment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Wait,
    Start(String),
    Finish(String),
    Skip {
        node: String,
        note: String,
    },
    /// `from`: the state of the node that this was decided from.
    Stop {
        node: String,
        from: TurnState,
        reason: String,
    },
    Done,
}

/// What an operator does about a stopped deployment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The failed node tries again.
    Retry,
    /// It goes on without the failed node.
    Skip,
    /// The nodes keep what they have. Also for a running deployment.
    Cancel,
}

#[async_trait]
pub trait DeploymentRepository: Send + Sync {
    /// The one that is running or stopped.
    async fn current(&self) -> DomainResult<Option<Deployment>>;
    /// Newest first.
    async fn list(&self, limit: i64) -> DomainResult<Vec<Deployment>>;
    async fn presence(&self) -> DomainResult<Vec<NodePresence>>;
    /// Carries out what was decided. Returns whether it still applied.
    async fn take(&self, id: i64, step: &Step) -> DomainResult<bool>;
    /// Returns false if the deployment is not in a state for it.
    async fn resolve(&self, id: i64, resolution: Resolution) -> DomainResult<bool>;

    // By the node whose turn it is:
    async fn turn(&self, id: i64, node_id: &str) -> DomainResult<Option<Turn>>;
    async fn installed(&self, id: i64, node_id: &str) -> DomainResult<()>;
    /// KumoMTA answered.
    async fn healthy(&self, id: i64, node_id: &str) -> DomainResult<()>;
    async fn failed(&self, id: i64, node_id: &str, error: &str) -> DomainResult<()>;
}

/// Since when a node is in maintenance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Maintenance {
    pub since: DateTime<Utc>,
    pub by: String,
    pub reason: String,
    /// Since when the node has a policy that refuses mail, as reported by itself.
    pub refuses_since: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceChange {
    Done,
    NoSuchNode,
    /// No other node would accept mail. Nothing was changed.
    LastNode,
}

#[async_trait]
pub trait MaintenanceRepository: Send + Sync {
    async fn start(
        &self,
        node_id: &str,
        by: &str,
        reason: &str,
        even_if_last: bool,
    ) -> DomainResult<MaintenanceChange>;
    async fn end(&self, node_id: &str) -> DomainResult<MaintenanceChange>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_have_the_names_of_the_database() {
        for name in ["running", "stopped", "done", "cancelled"] {
            assert_eq!(DeploymentState::parse(name).unwrap().as_str(), name);
        }
        for name in [
            "waiting",
            "installing",
            "checking",
            "done",
            "failed",
            "skipped",
            "excluded",
        ] {
            let state = TurnState::parse(name).unwrap();
            assert_eq!(state.as_str(), name);
            assert_eq!(serde_json::to_value(state).unwrap(), name);
        }
        assert_eq!(TurnState::parse("gone"), None);
    }
}
