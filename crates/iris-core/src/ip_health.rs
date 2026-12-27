//! What is known about the sending addresses: blocklists, reverse DNS, and how receivers
//! take their mail (specs 015 and 016).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::warmup::{RateLimits, Signals};
use crate::DomainResult;

/// Over this part of a limit, an address needs attention.
const WATCH_FROM: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IpState {
    Good,
    Watch,
    Bad,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DnsStatus {
    Ok,
    Wrong,
    Unknown,
}

/// The name of an address, and whether the name leads back to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReverseDns {
    pub status: DnsStatus,
    pub name: Option<String>,
    pub detail: String,
}

/// A blocklist that has an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredListing {
    pub zone: String,
    pub since: DateTime<Utc>,
    pub detail: String,
}

/// The result of the last check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IpHealth {
    pub ip: String,
    pub listed_on: Vec<StoredListing>,
    /// Lists that did not answer.
    pub unknown_lists: Vec<String>,
    pub reverse_dns: Option<ReverseDns>,
    pub checked_at: DateTime<Utc>,
}

/// The state of an address, and why.
#[must_use]
pub fn assess(
    signals: &Signals,
    limits: &RateLimits,
    dns: Option<&ReverseDns>,
) -> (IpState, Vec<String>) {
    if let Some(problem) = signals.problem(limits, None) {
        return (IpState::Bad, vec![problem]);
    }
    let rates = signals.measured(limits);
    let close = rates
        .iter()
        .filter(|m| m.rate > m.limit * WATCH_FROM)
        .map(crate::warmup::Measured::text);
    let wrong = dns
        .filter(|d| d.status == DnsStatus::Wrong)
        .map(|d| d.detail.clone());
    let reasons: Vec<String> = close.chain(wrong).collect();
    if !reasons.is_empty() {
        return (IpState::Watch, reasons);
    }
    if rates.is_empty() {
        let few = "Fewer than 100 messages in 24 hours say little.".into();
        return (IpState::Unknown, vec![few]);
    }
    (IpState::Good, vec![])
}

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
    async fn save(
        &self,
        ip: &str,
        listings: &[IpListing],
        reverse_dns: &ReverseDns,
    ) -> DomainResult<()>;
    async fn list(&self) -> DomainResult<Vec<IpHealth>>;
    /// Forget addresses that no VMTA has any more.
    async fn clean_up(&self) -> DomainResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analytics::Counts;

    fn sent(delivered: i64, bounced: i64) -> Signals {
        Signals {
            counts: Counts {
                delivered,
                bounced,
                ..Counts::default()
            },
            ..Signals::default()
        }
    }

    fn state(signals: &Signals, dns: DnsStatus) -> IpState {
        let dns = ReverseDns {
            status: dns,
            name: None,
            detail: "It has no name.".into(),
        };
        let (state, reasons) = assess(signals, &RateLimits::default(), Some(&dns));
        assert_eq!(reasons.is_empty(), state == IpState::Good, "says why");
        state
    }

    #[test]
    fn the_state_follows_from_what_is_known() {
        let listed = Signals {
            listed: vec![("zen.example".into(), Utc::now())],
            ..sent(1_000, 0)
        };
        for (signals, dns, expected) in [
            (&sent(1_000, 0), DnsStatus::Ok, IpState::Good),
            (&sent(1_000, 0), DnsStatus::Unknown, IpState::Good),
            (&sent(1_000, 0), DnsStatus::Wrong, IpState::Watch),
            (&sent(970, 30), DnsStatus::Ok, IpState::Watch),
            (&sent(900, 100), DnsStatus::Ok, IpState::Bad),
            (&sent(99, 0), DnsStatus::Ok, IpState::Unknown),
            (&sent(10, 80), DnsStatus::Ok, IpState::Unknown),
            (&sent(0, 0), DnsStatus::Wrong, IpState::Watch),
            (&listed, DnsStatus::Ok, IpState::Bad),
        ] {
            assert_eq!(state(signals, dns), expected, "{signals:?} {dns:?}");
        }
    }
}
