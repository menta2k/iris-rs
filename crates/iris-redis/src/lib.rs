//! `iris-redis` — the Redis event bus (Streams + consumer groups), in-process
//! command queues, and the write-through suppression cache (research §4).

pub mod ackgate;
pub mod cache;
pub mod conn;
pub mod health;
pub mod injauth;
pub mod kick;
pub mod streams;
pub mod throttle;

use iris_core::DomainError;
use redis::aio::ConnectionManager;
use redis::cluster::ClusterClient;

pub use cache::{Cache, SuppressionCache};
pub use conn::IrisConn;
pub use injauth::RedisInjectionAuthCache;
pub use kick::{publish_config_kick, subscribe_config_kick, CONFIG_KICK_CHANNEL};
pub use streams::{Consumer, StreamMessage, StreamProducer};
pub use throttle::throttle_backend_node;

/// Connect to a single Redis node and return a cloneable connection.
///
/// This is the default mode and is unchanged in behaviour: `url` is one
/// `redis://host:port[/db]` URL.
///
/// # Errors
/// Returns a dependency error if the client/connection cannot be established.
pub async fn connect(url: &str) -> Result<IrisConn, DomainError> {
    let client = redis::Client::open(url)
        .map_err(|e| DomainError::dependency(format!("redis open: {e}")))?;
    let manager = ConnectionManager::new(client)
        .await
        .map_err(|e| DomainError::dependency(format!("redis connect: {e}")))?;
    Ok(IrisConn::Single(manager))
}

/// Connect to a Redis/Valkey Cluster from a list of seed node URLs and return a
/// cloneable connection. Each `node` is a `redis://host:port` URL; the client
/// discovers the rest of the topology from the seeds.
///
/// # Errors
/// Returns a dependency error if no seeds are given, or if the cluster client
/// or connection cannot be established.
pub async fn connect_cluster(nodes: Vec<String>) -> Result<IrisConn, DomainError> {
    if nodes.is_empty() {
        return Err(DomainError::dependency(
            "redis cluster: no seed nodes configured",
        ));
    }
    let client = ClusterClient::new(nodes)
        .map_err(|e| DomainError::dependency(format!("redis cluster open: {e}")))?;
    let conn = client
        .get_async_connection()
        .await
        .map_err(|e| DomainError::dependency(format!("redis cluster connect: {e}")))?;
    Ok(IrisConn::Cluster(conn))
}
