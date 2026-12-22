//! Core leadership types. Terms are monotonic and act as the fencing token
//! (research D1/D4); a stale term can never be treated as current because
//! [`LeadershipState::is_leader`] also requires quorum and callers compare terms
//! with `Ord`.

use std::fmt;

/// Stable, unique identity of a cluster node (from config `cluster.node_id`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeId(String);

impl NodeId {
    #[must_use]
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A Raft term — monotonically increasing. Doubles as the fencing token for the
/// config-apply compare-and-set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Term(u64);

impl Term {
    pub const ZERO: Term = Term(0);

    #[must_use]
    pub const fn new(t: u64) -> Self {
        Self(t)
    }
    /// The next term. Monotonic by construction.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0 + 1)
    }
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for Term {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Raft role of this node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Leader,
    Follower,
    Learner,
}

/// A point-in-time view of leadership as seen by a single node.
#[derive(Debug, Clone)]
pub struct LeadershipState {
    pub node_id: NodeId,
    pub role: Role,
    pub term: Term,
    pub leader_id: Option<NodeId>,
    /// Whether this node currently sees a majority. A node without quorum must
    /// not act as leader even if it still believes it is one (no split-brain).
    pub has_quorum: bool,
}

impl LeadershipState {
    /// True only when this node is the leader **and** has quorum — the single
    /// precondition for applying configuration.
    #[must_use]
    pub fn is_leader(&self) -> bool {
        self.role == Role::Leader && self.has_quorum
    }
}

/// Health of one cluster member, as seen from the local node's Raft metrics.
#[derive(Debug, Clone)]
pub struct MemberHealth {
    pub node_id: NodeId,
    /// Whether the member is a voting member (vs a learner).
    pub is_voter: bool,
    /// Whether this member is the current leader.
    pub is_leader: bool,
    /// Reachability from this node's view: `Some(true)`/`Some(false)` when known
    /// (the leader tracks replication to each follower), `None` when this node
    /// cannot tell (e.g. a follower only knows about the leader).
    pub reachable: Option<bool>,
}

/// A cluster-wide overview assembled from the local node's Raft metrics. On the
/// leader this reflects per-follower replication health; on a follower it still
/// lists the configured members and the known leader.
#[derive(Debug, Clone)]
pub struct ClusterOverview {
    pub term: Term,
    pub leader_id: Option<NodeId>,
    pub has_quorum: bool,
    pub members: Vec<MemberHealth>,
}

/// The coordination layer behind a uniform interface. Both the permanent-leader
/// shim (single-node default) and the Raft node implement it.
pub trait Leadership: Send + Sync {
    /// The current leadership view on this node.
    fn state(&self) -> LeadershipState;

    /// Convenience: is this node the quorum-backed leader right now?
    fn is_leader(&self) -> bool {
        self.state().is_leader()
    }

    /// The current term (fencing token).
    fn current_term(&self) -> Term {
        self.state().term
    }

    /// A cluster-wide overview. The default derives a single-node overview from
    /// [`Self::state`] (correct for the permanent-leader shim); the Raft node
    /// overrides it with real membership + replication health from its metrics.
    fn cluster_overview(&self) -> ClusterOverview {
        let st = self.state();
        ClusterOverview {
            term: st.term,
            leader_id: st.leader_id.clone(),
            has_quorum: st.has_quorum,
            members: vec![MemberHealth {
                node_id: st.node_id.clone(),
                is_voter: true,
                is_leader: st.is_leader(),
                reachable: Some(true),
            }],
        }
    }
}
