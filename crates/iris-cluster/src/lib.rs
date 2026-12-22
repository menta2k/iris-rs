//! `iris-cluster` — cluster coordination for iris-rs HA (spec `002-cluster-ha`).
//!
//! This crate owns leadership, fencing of the config-apply path, and (in a later
//! increment) the Raft-backed node. Two things matter for correctness:
//!
//! * **Single-node is the default.** When clustering is disabled, the
//!   [`shim::PermanentLeader`] is this node's [`Leadership`]: it is always leader
//!   at a fixed term with trivial quorum, needs no peers or embedded store, and
//!   keeps behavior identical to the pre-cluster release (research D8).
//! * **Apply is fenced.** [`apply_guard::gate_apply`] gates a config apply on
//!   leadership + quorum and then a monotonic epoch compare-and-set, so a deposed
//!   leader (older term) can never apply (research D4).
//!
//! The openraft-backed [`Leadership`] implementation (storage, RPC, secure
//! transport — tasks T009–T011) lives in the [`raft`] module, behind the
//! off-by-default `raft` cargo feature, and slots in behind the same trait.

pub mod apply_guard;
pub mod shim;
pub mod state;

#[cfg(feature = "raft")]
pub mod raft;

pub use apply_guard::{gate_apply, superseded_during_apply, ApplyGate, EpochStore};
pub use shim::PermanentLeader;
pub use state::{ClusterOverview, Leadership, LeadershipState, MemberHealth, NodeId, Role, Term};

#[cfg(feature = "raft")]
pub use raft::{RaftLeadership, RaftNode};
