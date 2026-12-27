//! Listing keys across a whole deployment. `SCAN` only covers the node that
//! answers it, so in a cluster every primary has to be asked by name.

use std::collections::BTreeSet;

use iris_core::DomainError;
use redis::cluster_routing::{RoutingInfo, SingleNodeRoutingInfo};
use redis::{Cmd, FromRedisValue, Value};

use crate::conn::IrisConn;

/// Keys requested per round trip.
const PAGE: usize = 500;

/// A node whose keys can be listed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScanNode {
    /// The only node of a non-clustered deployment.
    Only,
    /// One primary of a cluster.
    Primary { host: String, port: u16 },
}

fn map_err(e: redis::RedisError) -> DomainError {
    DomainError::dependency(format!("redis scan: {e}"))
}

/// Every node that owns keys, in a stable order.
pub(crate) async fn nodes(conn: &IrisConn) -> Result<Vec<ScanNode>, DomainError> {
    if matches!(conn, IrisConn::Single(_)) {
        return Ok(vec![ScanNode::Only]);
    }
    let slots: Vec<Value> = redis::cmd("CLUSTER")
        .arg("SLOTS")
        .query_async(&mut conn.clone())
        .await
        .map_err(map_err)?;
    let primaries: BTreeSet<ScanNode> =
        slots
            .iter()
            .map(primary_of_range)
            .collect::<Option<_>>()
            .ok_or_else(|| DomainError::dependency("redis scan: unexpected CLUSTER SLOTS reply"))?;
    if primaries.is_empty() {
        return Err(DomainError::dependency("redis scan: no primary owns keys"));
    }
    Ok(primaries.into_iter().collect())
}

/// `[first, last, [host, port, id, ..], replicas..]` → the primary.
fn primary_of_range(range: &Value) -> Option<ScanNode> {
    let Value::Array(parts) = range else {
        return None;
    };
    let Value::Array(primary) = parts.get(2)? else {
        return None;
    };
    let host = String::from_redis_value(primary.first()?).ok()?;
    let port = u16::from_redis_value(primary.get(1)?).ok()?;
    (!host.is_empty()).then_some(ScanNode::Primary { host, port })
}

/// One `SCAN` step on `node`. Keys that are not valid UTF-8 are skipped.
pub(crate) async fn page(
    conn: &IrisConn,
    node: &ScanNode,
    cursor: u64,
    pattern: &str,
) -> Result<(u64, Vec<String>), DomainError> {
    let mut cmd = Cmd::new();
    cmd.arg("SCAN")
        .arg(cursor)
        .arg("MATCH")
        .arg(pattern)
        .arg("COUNT")
        .arg(PAGE);
    let reply = match (conn, node) {
        (IrisConn::Cluster(c), ScanNode::Primary { host, port }) => {
            let route = RoutingInfo::SingleNode(SingleNodeRoutingInfo::ByAddress {
                host: host.clone(),
                port: *port,
            });
            c.clone().route_command(&cmd, route).await
        }
        (single, _) => cmd.query_async(&mut single.clone()).await,
    }
    .map_err(map_err)?;
    let (next, keys): (u64, Vec<Vec<u8>>) =
        redis::from_owned_redis_value(reply).map_err(map_err)?;
    let keys = keys
        .into_iter()
        .filter_map(|k| {
            String::from_utf8(k)
                .map_err(|_| tracing::warn!("skipping a suppression key that is not UTF-8"))
                .ok()
        })
        .collect();
    Ok((next, keys))
}
