//! What blocklists say about the sending addresses (spec 015, extended by 016).

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::DomainResult;

/// The answer of one list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpListing {
    /// The name of the list, without a key that it may contain.
    pub list: String,
    /// `None` if it did not answer, or refused to.
    pub listed: Option<bool>,
    pub detail: String,
}

/// What the blocklists say about the sending addresses.
#[async_trait]
pub trait IpHealthRepository: Send + Sync {
    /// Addresses of enabled VMTAs that were not checked since `before`.
    async fn due(&self, before: DateTime<Utc>, limit: i64) -> DomainResult<Vec<String>>;
    /// A list that cannot be asked keeps what it said before.
    async fn save(&self, ip: &str, listings: &[IpListing]) -> DomainResult<()>;
    /// Forget addresses that no VMTA has any more.
    async fn clean_up(&self) -> DomainResult<()>;
}
