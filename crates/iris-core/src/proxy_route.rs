//! Whether every node can send from every address, directly or through the kumo-proxy
//! of the node that has it (spec 021).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::DomainResult;

/// Older reports say nothing about now.
pub const STALE_AFTER_SECS: i32 = 180;
/// The name that a node reports under without a cluster.
pub const SINGLE_NODE: &str = "local";
pub const MAX_DETAIL_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    Works,
    /// The address belongs to another node, which has no proxy.
    NoProxy,
    Unreachable,
    NotAProxy,
    LoginRequired,
    /// Not on the host that must send from it.
    AddressMissing,
    Unknown,
}

impl RouteState {
    pub const ALL: [Self; 7] = [
        Self::Works,
        Self::NoProxy,
        Self::Unreachable,
        Self::NotAProxy,
        Self::LoginRequired,
        Self::AddressMissing,
        Self::Unknown,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Works => "works",
            Self::NoProxy => "no_proxy",
            Self::Unreachable => "unreachable",
            Self::NotAProxy => "not_a_proxy",
            Self::LoginRequired => "login_required",
            Self::AddressMissing => "address_missing",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == text)
    }
}

/// How a node sends from an address, and whether that works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteCheck {
    pub ip: String,
    pub owner_node: Option<String>,
    /// The proxy; `None` if the node uses the address itself, or if there is no proxy.
    pub endpoint: Option<String>,
    pub state: RouteState,
    pub detail: String,
    /// Part of the applied configuration, not only of the one that waits for Apply.
    pub in_use: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteReport {
    pub node_id: String,
    pub check: RouteCheck,
    pub checked_at: DateTime<Utc>,
    /// Not older than [`STALE_AFTER_SECS`], by the clock of the database.
    pub fresh: bool,
}

#[async_trait]
pub trait ProxyRouteRepository: Send + Sync {
    /// Replaces what the node reported before.
    async fn report(&self, node_id: &str, checks: &[RouteCheck]) -> DomainResult<()>;
    async fn list(&self) -> DomainResult<Vec<RouteReport>>;
}
