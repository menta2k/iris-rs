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

/// Feature-scoped tracing target for config-propagation observability (spec 003
/// T002, Principle VII). Log lines on the propagation path carry `node_id`,
/// `config.epoch`/`epoch`, and `adopted_epoch` fields so convergence and drift are
/// filterable with `RUST_LOG=iris::config_propagation=debug`.
pub const CONFIG_PROPAGATION_TARGET: &str = "iris::config_propagation";

pub mod apply_guard;
pub mod database;
pub mod deployment;
pub mod reconcile;
pub mod registry;
pub mod rollout;
pub mod shim;
pub mod state;
pub mod switch;

#[cfg(feature = "raft")]
pub mod raft;

pub use apply_guard::{gate_apply, superseded_during_apply, ApplyGate, EpochStore};
pub use deployment::next_step;
pub use reconcile::{reconcile_decision, ReconcileDecision};
pub use registry::{validate_and_register, RegisterOutcome};
pub use rollout::{classify, restart_gate, InstallClass, RolloutGate};
pub use shim::PermanentLeader;
pub use state::{ClusterOverview, Leadership, LeadershipState, MemberHealth, NodeId, Role, Term};

#[cfg(feature = "raft")]
pub use raft::{RaftLeadership, RaftNode};
