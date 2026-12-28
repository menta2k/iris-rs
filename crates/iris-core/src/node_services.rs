//! What each node says about the programs that Iris needs there: KumoMTA and rspamd
//! (spec 022).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DomainResult;

/// Older reports say nothing about now.
pub const STALE_AFTER_SECS: i32 = 180;

/// Which policy the running KumoMTA loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyUse {
    Iris,
    Other,
    /// Its process is not visible, for example because it is in another container.
    #[default]
    #[serde(other)]
    Unknown,
}

/// How Iris restarts KumoMTA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestartWay {
    /// Set up by `iris kumomta install`, or a hook of the operator.
    Ready,
    /// `systemctl` without root: works only if somebody has allowed it.
    NeedsRights,
    Missing,
    #[default]
    #[serde(other)]
    Unknown,
}

/// KumoMTA as Iris finds it on its own host. A newer version may report more.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MtaState {
    /// Iris only pretends to have a KumoMTA.
    pub stub: bool,
    pub installed: bool,
    /// Its process is visible.
    pub running: bool,
    /// Why KumoMTA does not answer; `None` if it does.
    pub problem: Option<String>,
    pub policy: PolicyUse,
    /// What KumoMTA was started with.
    pub loads: Option<String>,
    /// Where Iris writes.
    pub config_path: String,
    pub config_present: bool,
    /// Why Iris cannot write there.
    pub write_problem: Option<String>,
    pub restart: RestartWay,
}

/// The spam filter that the policy of a node asks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RspamdState {
    /// The policy asks it.
    pub used: bool,
    /// Why it does not answer; `None` if it does or is not used.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NodeServices {
    pub mta: MtaState,
    pub rspamd: RspamdState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeReport {
    pub node_id: String,
    pub state: NodeServices,
    pub checked_at: DateTime<Utc>,
    /// Not older than [`STALE_AFTER_SECS`], by the clock of the database.
    pub fresh: bool,
}

#[async_trait]
pub trait NodeServicesRepository: Send + Sync {
    /// Replaces what the node reported before.
    async fn report(&self, node_id: &str, state: &NodeServices) -> DomainResult<()>;
    async fn list(&self) -> DomainResult<Vec<NodeReport>>;
}
