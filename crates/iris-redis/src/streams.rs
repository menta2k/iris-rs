//! Redis Streams producer + consumer-group reader with crashed-consumer reclaim.
//! At-least-once delivery: `read` then persist then [`Consumer::ack`]; periodic
//! [`Consumer::reclaim`] re-delivers entries abandoned by a dead consumer.

use std::collections::HashMap;

use iris_core::DomainError;
use redis::streams::{StreamAutoClaimReply, StreamReadOptions, StreamReadReply};
use redis::AsyncCommands;

use crate::conn::IrisConn;

/// One stream entry: its id and string fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamMessage {
    pub id: String,
    pub fields: HashMap<String, String>,
}

fn map_err(e: redis::RedisError) -> DomainError {
    DomainError::dependency(format!("redis stream: {e}"))
}

/// Produces entries onto a stream.
#[derive(Clone)]
pub struct StreamProducer {
    conn: IrisConn,
    key: String,
}

impl std::fmt::Debug for StreamProducer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamProducer")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl StreamProducer {
    #[must_use]
    pub fn new(conn: IrisConn, key: impl Into<String>) -> Self {
        Self {
            conn,
            key: key.into(),
        }
    }

    /// Append an entry (auto id). Returns the generated id.
    ///
    /// # Errors
    /// Dependency error if the XADD fails.
    pub async fn produce(&self, fields: &[(&str, &str)]) -> Result<String, DomainError> {
        let mut conn = self.conn.clone();
        let id: String = conn.xadd(&self.key, "*", fields).await.map_err(map_err)?;
        Ok(id)
    }
}

/// A consumer-group reader for a single stream.
#[derive(Clone)]
pub struct Consumer {
    conn: IrisConn,
    key: String,
    group: String,
    name: String,
}

impl std::fmt::Debug for Consumer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Consumer")
            .field("key", &self.key)
            .field("group", &self.group)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Consumer {
    /// Ensure the consumer group exists (creating the stream if needed), then
    /// return a reader. Reading starts from new entries (`$`) for this group.
    ///
    /// # Errors
    /// Dependency error if group creation fails for a reason other than
    /// "already exists".
    pub async fn connect(
        conn: IrisConn,
        key: impl Into<String>,
        group: impl Into<String>,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let key = key.into();
        let group = group.into();
        let mut c = conn.clone();
        let res: redis::RedisResult<()> = redis::cmd("XGROUP")
            .arg("CREATE")
            .arg(&key)
            .arg(&group)
            .arg("$")
            .arg("MKSTREAM")
            .query_async(&mut c)
            .await;
        if let Err(e) = res {
            // BUSYGROUP = already exists, which is fine.
            if !e.to_string().contains("BUSYGROUP") {
                return Err(map_err(e));
            }
        }
        Ok(Self {
            conn,
            key,
            group,
            name: name.into(),
        })
    }

    /// Read up to `count` new entries, blocking up to `block_ms` milliseconds.
    ///
    /// # Errors
    /// Dependency error if the XREADGROUP fails.
    pub async fn read(
        &self,
        count: usize,
        block_ms: usize,
    ) -> Result<Vec<StreamMessage>, DomainError> {
        let mut conn = self.conn.clone();
        let opts = StreamReadOptions::default()
            .group(&self.group, &self.name)
            .count(count)
            .block(block_ms);
        let reply: StreamReadReply = conn
            .xread_options(&[&self.key], &[">"], &opts)
            .await
            .map_err(map_err)?;
        Ok(flatten(reply))
    }

    /// Acknowledge entries as durably processed.
    ///
    /// # Errors
    /// Dependency error if the XACK fails.
    pub async fn ack(&self, ids: &[String]) -> Result<(), DomainError> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.clone();
        let _: i64 = conn
            .xack(&self.key, &self.group, ids)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    /// Reclaim entries pending (unacked) longer than `min_idle_ms` from any
    /// consumer in the group, assigning them to this consumer.
    ///
    /// # Errors
    /// Dependency error if the XAUTOCLAIM fails.
    pub async fn reclaim(
        &self,
        min_idle_ms: usize,
        count: usize,
    ) -> Result<Vec<StreamMessage>, DomainError> {
        let mut conn = self.conn.clone();
        let reply: StreamAutoClaimReply = redis::cmd("XAUTOCLAIM")
            .arg(&self.key)
            .arg(&self.group)
            .arg(&self.name)
            .arg(min_idle_ms)
            .arg("0")
            .arg("COUNT")
            .arg(count)
            .query_async(&mut conn)
            .await
            .map_err(map_err)?;
        Ok(reply
            .claimed
            .into_iter()
            .map(stream_id_to_message)
            .collect())
    }
}

fn flatten(reply: StreamReadReply) -> Vec<StreamMessage> {
    reply
        .keys
        .into_iter()
        .flat_map(|k| k.ids)
        .map(stream_id_to_message)
        .collect()
}

fn stream_id_to_message(id: redis::streams::StreamId) -> StreamMessage {
    let fields = id
        .map
        .iter()
        .filter_map(|(k, v)| {
            redis::from_redis_value::<String>(v)
                .ok()
                .map(|s| (k.clone(), s))
        })
        .collect();
    StreamMessage { id: id.id, fields }
}
