//! Statistics of mail by provider and source (spec 013).

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use crate::error::{DomainError, DomainResult};
use crate::provider::Provider;

/// How long statistics are kept.
pub const STATISTICS_DAYS: i64 = 400;
/// Fewer messages than this say little about a rate.
pub const FEW_MESSAGES: i64 = 100;
/// Domains of an hour that are kept apart; the rest is counted without a name.
pub const DOMAINS_PER_HOUR: usize = 100;

/// What is counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StatKind {
    Delivered,
    Bounced,
    Expired,
    /// A failed attempt; the message stays queued.
    Deferred,
    Received,
    Complained,
    /// Other results, such as mail that was refused on arrival.
    Other,
}

impl StatKind {
    /// Of a log record. `None` for what is not counted.
    #[must_use]
    pub fn of(record_type: &str) -> Option<Self> {
        Some(match record_type {
            "Delivery" => Self::Delivered,
            "Bounce" => Self::Bounced,
            "Expiration" => Self::Expired,
            "TransientFailure" => Self::Deferred,
            "Reception" => Self::Received,
            "Delayed" | "AdminRebind" | "DeferredInjectionRebind" | "XferOut" | "XferIn" => {
                return None
            }
            _ => Self::Other,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Bounced => "bounced",
            Self::Expired => "expired",
            Self::Deferred => "deferred",
            Self::Received => "received",
            Self::Complained => "complained",
            Self::Other => "other",
        }
    }
}

/// Events of one hour that agree in everything counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventGroup {
    /// `None` if it was recorded by an earlier version.
    pub provider: Option<String>,
    pub egress_source: String,
    pub domain: String,
    pub kind: StatKind,
    pub count: i64,
}

/// A row of the hourly statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HourlyCount {
    pub provider: String,
    pub egress_source: String,
    pub domain: String,
    pub kind: StatKind,
    pub count: i64,
}

/// The statistics of one hour.
#[must_use]
pub fn count_hour(events: Vec<EventGroup>) -> Vec<HourlyCount> {
    let mut by_domain: HashMap<String, i64> = HashMap::new();
    for e in &events {
        *by_domain.entry(e.domain.to_lowercase()).or_default() += e.count;
    }
    let mut largest: Vec<(&String, &i64)> = by_domain.iter().collect();
    largest.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let named: std::collections::HashSet<&String> = largest
        .into_iter()
        .take(DOMAINS_PER_HOUR)
        .map(|(domain, _)| domain)
        .collect();

    let mut counts: HashMap<(String, String, String, StatKind), i64> = HashMap::new();
    for e in events {
        let domain = e.domain.to_lowercase();
        let provider = e
            .provider
            .unwrap_or_else(|| Provider::of_domain(&domain).key().into());
        let domain = if named.contains(&domain) {
            domain
        } else {
            String::new()
        };
        *counts
            .entry((provider, e.egress_source, domain, e.kind))
            .or_default() += e.count;
    }
    counts
        .into_iter()
        .map(
            |((provider, egress_source, domain, kind), count)| HourlyCount {
                provider,
                egress_source,
                domain,
                kind,
                count,
            },
        )
        .collect()
}

/// A time to look back at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Day,
    Week,
    Month,
    Quarter,
}

impl Period {
    /// # Errors
    /// [`DomainError::validation`] for anything that is not offered.
    pub fn parse(text: &str) -> DomainResult<Self> {
        match text {
            "24h" => Ok(Self::Day),
            "7d" => Ok(Self::Week),
            "30d" => Ok(Self::Month),
            "90d" => Ok(Self::Quarter),
            _ => Err(DomainError::validation(
                "period must be 24h, 7d, 30d or 90d",
            )),
        }
    }

    #[must_use]
    pub fn days(self) -> i64 {
        match self {
            Self::Day => 1,
            Self::Week => 7,
            Self::Month => 30,
            Self::Quarter => 90,
        }
    }

    #[must_use]
    pub fn start(self, now: DateTime<Utc>) -> DateTime<Utc> {
        now - Duration::days(self.days())
    }

    /// Whether its course is shown by hour instead of by day.
    #[must_use]
    pub fn by_hour(self) -> bool {
        self == Self::Day
    }
}

/// What the statistics are grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dimension {
    Provider,
    Source,
}

#[derive(Debug, Clone, Default)]
pub struct StatsFilter {
    pub provider: Option<String>,
    pub source: Option<String>,
}

/// Numbers of one provider or source, or of all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub delivered: i64,
    pub bounced: i64,
    pub expired: i64,
    pub deferred: i64,
    pub complained: i64,
    /// Delivered and bounced in hours in which failed attempts were recorded.
    #[serde(skip)]
    pub attempts_since: i64,
}

impl Counts {
    /// Whether failed attempts were recorded for only a part of the time.
    #[must_use]
    pub fn deferrals_partial(&self) -> bool {
        // Quiet hours can end without a recorded event although recording is on.
        self.attempts_since * 100 < (self.delivered + self.bounced) * 95
    }
}

impl std::ops::Add for Counts {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            delivered: self.delivered + o.delivered,
            bounced: self.bounced + o.bounced,
            expired: self.expired + o.expired,
            deferred: self.deferred + o.deferred,
            complained: self.complained + o.complained,
            attempts_since: self.attempts_since + o.attempts_since,
        }
    }
}

/// Each from 0 to 1, or `None` if it cannot be known.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rates {
    pub delivery_rate: Option<f64>,
    pub bounce_rate: Option<f64>,
    pub deferral_rate: Option<f64>,
    pub complaint_rate: Option<f64>,
    /// Based on so few messages that they say little.
    pub few: bool,
}

impl Counts {
    /// `complaints_known`: whether this provider or source ever reported one.
    #[must_use]
    pub fn rates(&self, deferrals_known: bool, complaints_known: bool) -> Rates {
        #[allow(clippy::cast_precision_loss)]
        let rate = |part: i64, of: i64| (of > 0).then_some(part as f64 / of as f64);
        let finished = self.delivered + self.bounced + self.expired;
        Rates {
            delivery_rate: rate(self.delivered, finished),
            bounce_rate: rate(self.bounced, finished),
            deferral_rate: rate(self.deferred, self.deferred + self.attempts_since)
                .filter(|_| deferrals_known),
            complaint_rate: rate(self.complained, self.delivered).filter(|_| complaints_known),
            few: finished < FEW_MESSAGES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupCounts {
    pub key: String,
    pub counts: Counts,
    pub complaints_known: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatsTable {
    /// Most messages first.
    pub groups: Vec<GroupCounts>,
    /// Since when failed attempts are recorded, within the period. `None`: not at all.
    pub deferrals_since: Option<DateTime<Utc>>,
    /// Everything received before is counted.
    pub updated_at: Option<DateTime<Utc>>,
    /// Older mail is still being counted; everything since then is.
    pub counted_from: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TimelinePoint {
    pub at: DateTime<Utc>,
    #[serde(flatten)]
    pub counts: Counts,
}

/// A frequent answer of other servers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub response: String,
    /// `bounced`, `expired` or `deferred`.
    pub kind: &'static str,
    pub count: i64,
}

/// Longest answer that is shown.
const MAX_REASON_CHARS: usize = 300;

/// An answer without what differs from message to message, so that equal reasons can
/// be counted.
#[must_use]
pub fn normalize_response(response: &str) -> String {
    let words = response.split_whitespace().map(|word| {
        let inner = word.trim_matches(|c: char| !c.is_alphanumeric());
        let varying = if inner.contains('@') {
            "<address>"
        } else if inner.parse::<std::net::IpAddr>().is_ok() {
            "<ip>"
        } else if is_identifier(inner) {
            "…"
        } else {
            return word.to_string();
        };
        word.replacen(inner, varying, 1)
            .replace("<<", "<")
            .replace(">>", ">")
    });
    let text = words.collect::<Vec<_>>().join(" ");
    text.chars().take(MAX_REASON_CHARS).collect()
}

/// Queue ids, times and similar. Not status codes or links.
fn is_identifier(word: &str) -> bool {
    let digits = word.chars().filter(char::is_ascii_digit).count();
    let letters = word.chars().any(|c| c.is_ascii_alphabetic());
    if word.contains("://") || word.contains('/') {
        return false;
    }
    if letters {
        word.len() >= 8 && digits >= 3
    } else {
        digits >= 5 && word.chars().all(|c| c.is_ascii_digit())
    }
}

/// Reads and maintains the statistics.
#[async_trait]
pub trait AnalyticsRepository: Send + Sync {
    /// Counts what arrived since the last time, then older mail for about `budget`.
    /// Whether older mail is left.
    async fn refresh(&self, budget: std::time::Duration) -> DomainResult<bool>;
    async fn table(
        &self,
        by: Dimension,
        since: DateTime<Utc>,
        filter: &StatsFilter,
    ) -> DomainResult<StatsTable>;
    /// Numbers per routing rule; the key is empty for mail that no rule matched.
    async fn rules(&self, since: DateTime<Utc>) -> DomainResult<StatsTable>;
    /// Oldest first; hours or days without mail are left out.
    async fn timeline(
        &self,
        since: DateTime<Utc>,
        by_hour: bool,
        filter: &StatsFilter,
    ) -> DomainResult<Vec<TimelinePoint>>;
    /// The most frequent answers among the latest failures.
    async fn reasons(
        &self,
        since: DateTime<Utc>,
        filter: &StatsFilter,
    ) -> DomainResult<Vec<Reason>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(provider: Option<&str>, domain: &str, kind: StatKind, count: i64) -> EventGroup {
        EventGroup {
            provider: provider.map(Into::into),
            egress_source: "v".into(),
            domain: domain.into(),
            kind,
            count,
        }
    }

    #[test]
    fn rates_follow_their_definition() {
        let c = Counts {
            delivered: 90,
            bounced: 8,
            expired: 2,
            deferred: 98,
            complained: 9,
            attempts_since: 98,
        };
        let r = c.rates(true, true);
        assert_eq!(r.delivery_rate, Some(0.9));
        assert_eq!(r.bounce_rate, Some(0.08));
        assert_eq!(r.deferral_rate, Some(0.5));
        assert_eq!(r.complaint_rate, Some(0.1));
        assert!(!r.few);
    }

    #[test]
    fn what_cannot_be_known_is_not_zero() {
        let c = Counts {
            delivered: 99,
            ..Default::default()
        };
        let r = c.rates(false, false);
        assert_eq!((r.deferral_rate, r.complaint_rate), (None, None));
        assert!(r.few);
        let none = Counts::default().rates(true, true);
        assert_eq!((none.delivery_rate, none.bounce_rate), (None, None));
    }

    #[test]
    fn an_hour_keeps_its_largest_domains_and_all_mail() {
        let mut events: Vec<_> = (0..150)
            .map(|i| {
                group(
                    Some("other"),
                    &format!("d{i:03}.test"),
                    StatKind::Delivered,
                    1,
                )
            })
            .collect();
        events.push(group(None, "GMAIL.com", StatKind::Bounced, 5));
        events.push(group(None, "gmail.com", StatKind::Bounced, 2));
        let rows = count_hour(events);
        assert_eq!(rows.iter().map(|r| r.count).sum::<i64>(), 157);
        let unnamed = rows.iter().find(|r| r.domain.is_empty()).unwrap();
        assert_eq!(unnamed.count, 51);
        let gmail = rows.iter().find(|r| r.domain == "gmail.com").unwrap();
        assert_eq!((gmail.provider.as_str(), gmail.count), ("google", 7));
    }

    #[test]
    fn equal_reasons_look_equal() {
        for (a, b, want) in [
            (
                "550 5.1.1 <anna@x.com>: user unknown",
                "550 5.1.1 <bob@x.com>: user unknown",
                "550 5.1.1 <address>: user unknown",
            ),
            (
                "421 4.7.0 [192.0.2.1] try again d2e1a72fcca58-7aa7 - gsmtp",
                "421 4.7.0 [2001:db8::1] try again 38308e7fff4ca-1c2 - gsmtp",
                "421 4.7.0 [<ip>] try again … - gsmtp",
            ),
        ] {
            assert_eq!(normalize_response(a), want);
            assert_eq!(normalize_response(b), want);
        }
        let link = "550 5.7.26 see https://support.example/mail/answer/81126 for more";
        assert_eq!(normalize_response(link), link);
    }
}
