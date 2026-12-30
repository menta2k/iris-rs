//! `iris-redis` — the Redis event bus (Streams + consumer groups), in-process
//! command queues, and the write-through suppression cache (research §4).

pub mod ackgate;
pub mod cache;
pub mod conn;
pub mod handle;
pub mod health;
pub mod idempotence;
pub mod injauth;
pub mod kick;
pub mod scan;
pub mod streams;
pub mod throttle;
pub mod topology;
pub mod warmup;

use std::time::Duration;

use iris_core::DomainError;
use redis::aio::{ConnectionManager, ConnectionManagerConfig};
use redis::cluster::ClusterClient;

pub use cache::{Cache, SuppressionCache};
pub use conn::IrisConn;
pub use handle::RedisHandle;
pub use idempotence::RedisIdempotenceStore;
pub use injauth::RedisInjectionAuthCache;
pub use kick::{publish_config_kick, subscribe_config_kick, CONFIG_KICK_CHANNEL};
pub use scan::ScanNode;
pub use streams::{Consumer, StreamMessage, StreamProducer};
pub use throttle::throttle_backend_node;
pub use warmup::RedisWarmupLimits;

/// How long one attempt to reach Redis may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a command may take. Must exceed the longest blocking stream read
/// (5s), and keeps a silently dropped connection from hanging a caller forever.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(15);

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
    let config = ConnectionManagerConfig::new()
        .set_connection_timeout(CONNECT_TIMEOUT)
        .set_response_timeout(RESPONSE_TIMEOUT)
        .set_number_of_retries(1);
    let manager = ConnectionManager::new_with_config(client, config)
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
    let client = ClusterClient::builder(nodes)
        .connection_timeout(CONNECT_TIMEOUT)
        .response_timeout(RESPONSE_TIMEOUT)
        .build()
        .map_err(|e| DomainError::dependency(format!("redis cluster open: {e}")))?;
    let conn = client
        .get_async_connection()
        .await
        .map_err(|e| DomainError::dependency(format!("redis cluster connect: {e}")))?;
    Ok(IrisConn::Cluster(conn))
}
