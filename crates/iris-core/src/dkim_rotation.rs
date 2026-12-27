//! Replacing a DKIM key without a gap (spec 018): the new key is published first, then used,
//! and the old one stays until no mail on its way needs it.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::DomainResult;

/// Mail signed with the old key may wait that long, and receivers look up its record.
pub const KEEP_OLD_KEY_DAYS: i64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RotationState {
    /// The new key waits to be published.
    Pending,
    /// The new key is in use; the old one is kept.
    Switched,
    /// The old key is deleted, and its record can be removed.
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DkimRotation {
    pub domain_id: Uuid,
    pub domain: String,
    /// Of the new key.
    pub selector: String,
    /// While pending the new one, then the old one.
    pub public_key: String,
    pub state: RotationState,
    pub old_selector: Option<String>,
    pub created_at: DateTime<Utc>,
    pub switched_at: Option<DateTime<Utc>>,
}

impl DkimRotation {
    /// When the old key is not needed any more.
    #[must_use]
    pub fn removable_at(&self) -> Option<DateTime<Utc>> {
        Some(self.switched_at? + Duration::days(KEEP_OLD_KEY_DAYS))
    }
}

/// The name of the TXT record of a key.
#[must_use]
pub fn dkim_record_name(selector: &str, domain: &str) -> String {
    format!("{selector}._domainkey.{domain}")
}

#[must_use]
pub fn dkim_record_value(public_key: &str) -> String {
    format!("v=DKIM1; k=rsa; p={public_key}")
}

/// Selectors become part of a DNS name and of a file name.
#[must_use]
pub fn is_valid_selector(selector: &str) -> bool {
    // Without dots: `a.b` for `c.test` would have the file of `a` for `b.c.test`.
    (1..=63).contains(&selector.len())
        && !selector.starts_with('-')
        && !selector.ends_with('-')
        && selector
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

#[async_trait]
pub trait DkimRotationRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<DkimRotation>>;
    /// Conflict while another rotation of the domain is going on.
    async fn start(
        &self,
        domain_id: Uuid,
        selector: &str,
        private_key_enc: &str,
        public_key: &str,
    ) -> DomainResult<()>;
    /// Use the new key from the next apply on. Conflict unless exactly this key is pending.
    async fn switch(&self, domain_id: Uuid, selector: &str, public_key: &str) -> DomainResult<()>;
    /// Delete the old private key.
    async fn retire(&self, domain_id: Uuid) -> DomainResult<()>;
    /// Nodes seen within a day whose configuration signs with this key.
    async fn nodes_using(&self, domain: &str, selector: &str) -> DomainResult<Vec<String>>;
    /// Domain and selector of deleted keys, except those that were made again.
    async fn deleted_keys(&self) -> DomainResult<Vec<(String, String)>>;
    /// Forget a rotation that is pending or retired.
    async fn remove(&self, domain_id: Uuid) -> DomainResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors_are_safe_as_dns_and_file_names() {
        for good in ["default", "s20261227", "a_b-c"] {
            assert!(is_valid_selector(good), "{good}");
        }
        let long = "x".repeat(64);
        for bad in [
            "", ".", "a.b", "../x", "a/b", "a b", "-a", "a\u{0}", "ü", &long,
        ] {
            assert!(!is_valid_selector(bad), "{bad}");
        }
    }
}
