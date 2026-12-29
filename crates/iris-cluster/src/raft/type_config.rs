//! openraft type configuration for the iris-rs cluster node (task T009).
//!
//! The replicated state machine holds ONLY the cluster metadata from
//! `data-model.md` §A — the last-applied config epoch + checksum
//! ([`ClusterRequest`]). Term, leader id and membership are tracked by openraft
//! itself (its log + vote + membership), never duplicated here. No secrets and
//! no event data ever enter this type config or the store.

use std::io::Cursor;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// openraft node id. We use a `u64` (openraft's default) derived deterministically
/// from the stable string node name so every node computes the same id for a
/// given peer regardless of peer-list ordering. See [`node_key`].
pub type RaftNodeId = u64;

/// openraft per-node data: the internal RPC base URL of the node.
pub type RaftNode = openraft::BasicNode;

openraft::declare_raft_types!(
    /// Concrete openraft types for the iris cluster. Defaults fill `NodeId = u64`,
    /// `Node = BasicNode`, `Entry = Entry<Self>`, `SnapshotData = Cursor<Vec<u8>>`,
    /// `Responder = OneshotResponder`, `AsyncRuntime = TokioRuntime`.
    pub TypeConfig:
        D = ClusterRequest,
        R = ClusterResponse,
);

/// A replicated command applied to every node's metadata state machine.
///
/// This is the ENTIRE application payload Raft replicates — intentionally tiny
/// (research D1): the committed config epoch and its deterministic checksum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClusterRequest {
    /// Record that configuration at `epoch` (== the leader's Raft term at apply
    /// time) with the given policy `checksum` has been committed cluster-wide.
    SetAppliedConfig { epoch: u64, checksum: String },
    /// About the database (spec 033). A node before that version cannot read it, so the first
    /// one is only written once all nodes have it.
    Database(crate::switch::Change),
}

/// The response returned from applying a [`ClusterRequest`] to the state machine.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ClusterResponse {
    /// The config epoch recorded after applying the entry.
    pub applied_epoch: u64,
    /// For [`ClusterRequest::Database`]: another decision came first.
    #[serde(default)]
    pub refused: bool,
}

/// Snapshot payload type alias (openraft's default in-memory cursor).
pub type SnapshotData = Cursor<Vec<u8>>;

/// Deterministically map a stable node name (e.g. `"iris-1"`) to the `u64`
/// openraft node id: the first 8 bytes of its SHA-256, big-endian. Stable across
/// processes and independent of peer ordering, so all nodes agree on ids.
#[must_use]
pub fn node_key(name: &str) -> RaftNodeId {
    let digest = Sha256::digest(name.as_bytes());
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(buf)
}
