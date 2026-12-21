//! A cloneable connection wrapper that is agnostic to single-node vs. cluster.
//!
//! Both the single-node [`ConnectionManager`] and the
//! [`cluster_async::ClusterConnection`] implement [`redis::aio::ConnectionLike`],
//! so wrapping them in one enum and delegating the three required methods lets
//! the rest of the crate (cache, streams) keep using the [`redis::AsyncCommands`]
//! extension trait unchanged — it is blanket-implemented for any `ConnectionLike`.

use redis::aio::{ConnectionLike, ConnectionManager};
use redis::cluster_async::ClusterConnection;
use redis::{Cmd, Pipeline, RedisFuture, Value};

/// A connection handle that is either a single-node multiplexed manager or an
/// async Redis Cluster connection. Cheap to [`Clone`] (both variants are).
// One long-lived value per process (never a hot collection of these), so the
// inter-variant size difference is immaterial; boxing a connection handle we
// build once would add pointless indirection on every command.
#[allow(clippy::large_enum_variant)]
#[derive(Clone)]
pub enum IrisConn {
    /// Single-node connection (the default).
    Single(ConnectionManager),
    /// Sharded Redis/Valkey Cluster connection.
    Cluster(ClusterConnection),
}

impl std::fmt::Debug for IrisConn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Single(_) => f.write_str("IrisConn::Single"),
            Self::Cluster(_) => f.write_str("IrisConn::Cluster"),
        }
    }
}

impl ConnectionLike for IrisConn {
    fn req_packed_command<'a>(&'a mut self, cmd: &'a Cmd) -> RedisFuture<'a, Value> {
        match self {
            Self::Single(c) => c.req_packed_command(cmd),
            Self::Cluster(c) => c.req_packed_command(cmd),
        }
    }

    fn req_packed_commands<'a>(
        &'a mut self,
        cmd: &'a Pipeline,
        offset: usize,
        count: usize,
    ) -> RedisFuture<'a, Vec<Value>> {
        match self {
            Self::Single(c) => c.req_packed_commands(cmd, offset, count),
            Self::Cluster(c) => c.req_packed_commands(cmd, offset, count),
        }
    }

    fn get_db(&self) -> i64 {
        match self {
            Self::Single(c) => c.get_db(),
            Self::Cluster(c) => c.get_db(),
        }
    }
}
