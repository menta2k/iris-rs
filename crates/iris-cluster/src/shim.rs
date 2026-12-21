//! The permanent-leader shim: the [`Leadership`] used when clustering is
//! disabled (the default). This node is always leader, at a fixed term, with
//! trivial quorum — no peers, no Raft, no embedded store (research D8). It keeps
//! the single-node data path and the fenced-apply path identical to clustered
//! mode, just degenerate, so there is only one code path to test.

use crate::state::{Leadership, LeadershipState, NodeId, Role, Term};

/// Single-node leadership: permanently leader at term 1 with quorum.
#[derive(Debug, Clone)]
pub struct PermanentLeader {
    node_id: NodeId,
}

impl PermanentLeader {
    #[must_use]
    pub fn new(node_id: impl Into<String>) -> Self {
        Self {
            node_id: NodeId::new(node_id),
        }
    }
}

impl Default for PermanentLeader {
    fn default() -> Self {
        Self::new("iris-1")
    }
}

impl Leadership for PermanentLeader {
    fn state(&self) -> LeadershipState {
        LeadershipState {
            node_id: self.node_id.clone(),
            role: Role::Leader,
            term: Term::new(1),
            leader_id: Some(self.node_id.clone()),
            has_quorum: true,
        }
    }
}
