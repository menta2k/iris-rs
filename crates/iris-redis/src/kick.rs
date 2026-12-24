//! Config-propagation "kick" (spec 003 US1, FR-004). When the leader publishes a
//! new config epoch to `config_state`, it PUBLISHes the epoch on a Valkey channel
//! so every node reconciles promptly instead of waiting for its periodic tick.
//!
//! The kick is an optimization, not a correctness requirement: a missed kick is
//! harmless because the periodic reconcile is the backstop. So publishing is
//! best-effort and its failure never fails a publish.

use std::sync::Arc;

use futures::StreamExt;
use redis::AsyncCommands;
use tokio::sync::Notify;

use crate::conn::IrisConn;

/// The pub/sub channel carrying the newly-published config epoch.
pub const CONFIG_KICK_CHANNEL: &str = "iris.config.kick";

/// Publish a kick announcing that config `epoch` is now the published state.
/// Best-effort: returns the number of subscribers notified, or an error the
/// caller is expected to log-and-ignore (the periodic reconcile still converges).
///
/// # Errors
/// Returns the underlying Redis error if the PUBLISH command fails.
pub async fn publish_config_kick(conn: &mut IrisConn, epoch: i64) -> redis::RedisResult<i64> {
    conn.publish(CONFIG_KICK_CHANNEL, epoch).await
}

/// Subscribe to the config-kick channel and signal `wake` on every kick, so a
/// reconcile worker can converge promptly instead of waiting for its periodic
/// tick. Runs until the connection drops; the caller re-spawns on return. Single
/// node only — a dedicated pub/sub connection is opened from `url` (Redis Cluster
/// pub/sub is not covered here; those deployments rely on the periodic tick).
///
/// # Errors
/// Returns the underlying Redis error if the connection or subscribe fails.
pub async fn subscribe_config_kick(url: &str, wake: Arc<Notify>) -> redis::RedisResult<()> {
    let client = redis::Client::open(url)?;
    let mut pubsub = client.get_async_pubsub().await?;
    pubsub.subscribe(CONFIG_KICK_CHANNEL).await?;
    let mut messages = pubsub.on_message();
    while let Some(msg) = messages.next().await {
        match msg.get_payload::<i64>() {
            Ok(epoch) => {
                tracing::debug!(epoch, "config kick received");
                wake.notify_one();
            }
            Err(e) => tracing::warn!(error = %e, "ignoring malformed config kick payload"),
        }
    }
    Ok(())
}
