//! [`IdempotenceStore`] in Valkey, which all nodes share (spec 035).

use std::time::Duration;

use async_trait::async_trait;
use iris_core::idempotence::{Claim, IdempotenceStore, Settlement, Ticket};
use iris_core::{DomainError, DomainResult};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::handle::RedisHandle;

/// Longer than a handover can take. After this, a request that died is forgotten.
const UNDER_WAY: Duration = Duration::from_secs(120);
/// How long a key counts, as with GreenArrow.
const REMEMBERED: Duration = Duration::from_secs(4 * 3_600);

const DONE: &str = "done";
const UNKNOWN: &str = "unknown";

/// Returns what was there. If nothing was, the caller has it now.
const CLAIM: &str = "local before = redis.call('GET', KEYS[1])
if not before then redis.call('SET', KEYS[1], ARGV[1], 'EX', ARGV[2]) end
return before";

/// Replaces or removes the entry, but only the caller's own. One that expired in the
/// meantime counts as its own.
const SETTLE: &str = "local now = redis.call('GET', KEYS[1])
if now and now ~= ARGV[1] then return 0 end
if ARGV[2] == '' then redis.call('DEL', KEYS[1])
else redis.call('SET', KEYS[1], ARGV[2], 'EX', ARGV[3]) end
return 1";

fn failed(e: redis::RedisError) -> DomainError {
    DomainError::dependency(format!("valkey: {e}"))
}

#[derive(Debug, Clone)]
pub struct RedisIdempotenceStore {
    redis: RedisHandle,
}

impl RedisIdempotenceStore {
    #[must_use]
    pub fn new(redis: impl Into<RedisHandle>) -> Self {
        Self {
            redis: redis.into(),
        }
    }
}

#[async_trait]
impl IdempotenceStore for RedisIdempotenceStore {
    async fn claim(&self, credential: Uuid, key: &str) -> DomainResult<Claim> {
        // The key may be long or contain personal data.
        let entry = format!("iris:idem:{credential}:{:x}", Sha256::digest(key));
        let owner = Uuid::new_v4();
        let mut conn = self.redis.get().await?;
        let before: Option<String> = redis::cmd("EVAL")
            .arg(CLAIM)
            .arg(1)
            .arg(&entry)
            .arg(owner.to_string())
            .arg(UNDER_WAY.as_secs())
            .query_async(&mut conn)
            .await
            .map_err(failed)?;
        Ok(match before.as_deref() {
            None => Claim::Granted(Ticket { entry, owner }),
            Some(DONE) => Claim::Done,
            Some(_) => Claim::Busy,
        })
    }

    async fn settle(&self, ticket: &Ticket, settlement: Settlement) -> DomainResult<()> {
        let value = match settlement {
            Settlement::Done => DONE,
            Settlement::Unknown => UNKNOWN,
            Settlement::Free => "",
        };
        let mut conn = self.redis.get().await?;
        redis::cmd("EVAL")
            .arg(SETTLE)
            .arg(1)
            .arg(&ticket.entry)
            .arg(ticket.owner.to_string())
            .arg(value)
            .arg(REMEMBERED.as_secs())
            .query_async::<i64>(&mut conn)
            .await
            .map(|_| ())
            .map_err(failed)
    }
}
