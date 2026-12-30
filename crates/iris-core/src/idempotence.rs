//! Remembers messages that were handed over, so that a repeated request does not
//! send them again (spec 035).

use async_trait::async_trait;
use uuid::Uuid;

use crate::DomainResult;

/// What is known about a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// Nobody used it. The caller must settle it.
    Granted(Ticket),
    /// Another request is handing the message over, or its outcome is unknown.
    Busy,
    /// The message was handed over.
    Done,
}

/// Lets only the request that claimed a key settle it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub entry: String,
    pub owner: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settlement {
    Done,
    /// The message may have been handed over: nobody may send it again.
    Unknown,
    /// The message was not handed over, so the key can be used again.
    Free,
}

#[async_trait]
pub trait IdempotenceStore: Send + Sync {
    /// Claim `key`, which counts for this credential only.
    async fn claim(&self, credential: Uuid, key: &str) -> DomainResult<Claim>;
    async fn settle(&self, ticket: &Ticket, settlement: Settlement) -> DomainResult<()>;
}
