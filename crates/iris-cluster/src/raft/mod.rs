//! The openraft-backed cluster node (tasks T009–T011, wired by T016).
//!
//! Compiled only with the off-by-default `raft` cargo feature, so single-node
//! builds never pull `openraft`/`redb`. Everything here sits behind the same
//! [`crate::state::Leadership`] trait the single-node [`crate::PermanentLeader`]
//! implements, so the rest of the system is agnostic to which one runs.

// openraft's error types are intentionally large (its own crate allows this);
// boxing every storage/RPC result would fight the trait signatures we implement.
#![allow(clippy::result_large_err)]

pub mod database;
pub mod decisions;
pub mod node;
pub mod rpc;
pub mod store;
pub mod transport;
pub mod type_config;

pub use database::NodePeers;
pub use decisions::{Ask, Told};
pub use node::{RaftLeadership, RaftNode};
pub use store::RedbStore;
pub use transport::Signer;
pub use type_config::{ClusterRequest, ClusterResponse, TypeConfig};
