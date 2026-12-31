//! Redis Streams producer + consumer-group reader with crashed-consumer reclaim.
//! At-least-once delivery: `read` then persist then [`Consumer::ack`]; periodic
//! [`Consumer::reclaim`] re-delivers entries abandoned by a dead consumer.

use std::collections::HashMap;

use iris_core::DomainError;
use redis::streams::{
    StreamAutoClaimReply, StreamInfoGroupsReply, StreamMaxlen, StreamRangeReply, StreamReadOptions,
    StreamReadReply,
};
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

/// Total pending (unacked) entries for a consumer group on a stream — the depth
/// of the durable event buffer (spec 002-cluster-ha US2/US6, T028). Uses the
/// XPENDING summary. A not-yet-created group (`NOGROUP`) means nothing pending,
/// so it returns 0; other Redis errors propagate.
///
/// # Errors
/// Returns a dependency error if the XPENDING command fails for any reason other
/// than the group not existing yet.
/// Backlog stats for a consumer group: the pending (unacked) count and the age
/// of the oldest pending entry (spec 002-cluster-ha US2/US6, T028).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backlog {
    pub pending: u64,
    pub oldest_age_secs: Option<u64>,
}

/// Pending (unacked) count + oldest-pending age for a consumer group, from the
/// XPENDING summary. A not-yet-created group (`NOGROUP`) reports an empty
/// backlog; other Redis errors propagate.
///
/// # Errors
/// Returns a dependency error if the XPENDING command fails for a reason other
/// than the group not existing yet.
pub async fn backlog(conn: &IrisConn, stream: &str, group: &str) -> Result<Backlog, DomainError> {
    // XPENDING <stream> <group> summary: (count, min-id, max-id, [[consumer,count]]).
    type XPendingSummary = (
        i64,
        Option<String>,
        Option<String>,
        Option<Vec<(String, i64)>>,
    );
    let mut c = conn.clone();
    let out: redis::RedisResult<XPendingSummary> = redis::cmd("XPENDING")
        .arg(stream)
        .arg(group)
        .query_async(&mut c)
        .await;
    match out {
        Ok((count, min_id, ..)) => {
            let pending = u64::try_from(count).unwrap_or(0);
            let oldest_age_secs = if pending > 0 {
                min_id.as_deref().and_then(entry_age_secs)
            } else {
                None
            };
            Ok(Backlog {
                pending,
                oldest_age_secs,
            })
        }
        Err(e) if e.code() == Some("NOGROUP") => Ok(Backlog::default()),
        Err(e) => Err(map_err(e)),
    }
}

/// How much work a stream holds for a consumer group (spec 009 FR-015).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StreamStats {
    /// Entries nobody has read yet; `None` if the server cannot tell.
    pub waiting: Option<u64>,
    /// Entries read but not acknowledged.
    pub unacknowledged: u64,
    /// Age of the oldest entry of either kind.
    pub oldest_age_secs: Option<u64>,
    /// Entries set aside because they can never be processed.
    pub dead_lettered: u64,
}

/// The [`StreamStats`] of `stream`. A stream or group that does not exist yet is
/// not an error.
///
/// # Errors
/// Dependency error if Redis fails.
pub async fn stats(conn: &IrisConn, stream: &str, group: &str) -> Result<StreamStats, DomainError> {
    let mut c = conn.clone();
    let dead_lettered = c.xlen(dead_letter_key(stream)).await.map_err(map_err)?;
    // XINFO fails for a stream that does not exist.
    if !c.exists::<_, bool>(stream).await.map_err(map_err)? {
        return Ok(StreamStats {
            waiting: Some(0),
            dead_lettered,
            ..StreamStats::default()
        });
    }
    let groups: StreamInfoGroupsReply = c.xinfo_groups(stream).await.map_err(map_err)?;
    let found = groups.groups.into_iter().find(|g| g.name == group);
    let (waiting, read_up_to) = match found {
        Some(g) => (g.lag.map(|n| n as u64), g.last_delivered_id),
        None => (Some(c.xlen(stream).await.map_err(map_err)?), "0-0".into()),
    };
    let unread = backlog(conn, stream, group).await?;
    let oldest_age_secs = if unread.pending > 0 {
        // Read before anything that is still waiting, so older.
        unread.oldest_age_secs
    } else {
        let next: StreamRangeReply = c
            .xrange_count(stream, format!("({read_up_to}"), "+", 1)
            .await
            .map_err(map_err)?;
        next.ids.first().and_then(|entry| entry_age_secs(&entry.id))
    };
    Ok(StreamStats {
        waiting,
        unacknowledged: unread.pending,
        oldest_age_secs,
        dead_lettered,
    })
}

/// About how many set-aside entries are kept, oldest dropped first. They share
/// the memory of the live streams.
const MAX_DEAD_LETTERS: usize = 10_000;

fn dead_letter_key(stream: &str) -> String {
    format!("{stream}.deadletter")
}

/// Count of unacked entries for a consumer group (convenience over [`backlog`]).
///
/// # Errors
/// As [`backlog`].
pub async fn pending_count(conn: &IrisConn, stream: &str, group: &str) -> Result<u64, DomainError> {
    Ok(backlog(conn, stream, group).await?.pending)
}

/// Age in seconds of a Redis stream entry id of the form `<ms>-<seq>`.
fn entry_age_secs(id: &str) -> Option<u64> {
    let ms: u64 = id.split('-').next()?.parse().ok()?;
    let now_ms = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    Some(now_ms.saturating_sub(ms) / 1000)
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
    /// return a reader. A new group starts at the beginning of the stream, so
    /// entries written before Iris first connected are processed (spec 009
    /// FR-009); an existing group continues where it was.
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
            .arg("0")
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

    /// Preserve a poison (permanently-unprocessable) entry on the dead-letter
    /// stream `<stream>.deadletter`, carrying its original fields plus the
    /// failure reason and source id (spec 002-cluster-ha T028, FR-007). If this
    /// fails the caller must not ack the original, or it is lost. The DLQ lives in the same
    /// Valkey, so it survives a Postgres outage like the buffer itself.
    ///
    /// # Errors
    /// Dependency error if the XADD to the dead-letter stream fails.
    pub async fn dead_letter(
        &self,
        msg: &StreamMessage,
        reason: &str,
    ) -> Result<String, DomainError> {
        let mut conn = self.conn.clone();
        let dlq = dead_letter_key(&self.key);
        let mut fields: Vec<(&str, &str)> = msg
            .fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        fields.push(("_dead_reason", reason));
        fields.push(("_orig_id", msg.id.as_str()));
        conn.xadd_maxlen(&dlq, StreamMaxlen::Approx(MAX_DEAD_LETTERS), "*", &fields)
            .await
            .map_err(map_err)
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
            // Mail may hold bytes that are not UTF-8; the field is kept all the same.
            redis::from_redis_value::<Vec<u8>>(v)
                .ok()
                .map(|bytes| (k.clone(), String::from_utf8_lossy(&bytes).into_owned()))
        })
        .collect();
    StreamMessage { id: id.id, fields }
}
