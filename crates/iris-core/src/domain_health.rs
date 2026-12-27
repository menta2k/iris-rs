//! What the DNS says about the sending domains, checked regularly (spec 018).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::DomainResult;

/// Ordered from good to bad; `Unknown` is before anything known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    /// The DNS did not answer.
    Unknown,
    Ok,
    Warning,
    Failing,
}

impl HealthStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Failing => "failing",
        }
    }
}

/// A record to publish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRecord {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainCheck {
    /// `dkim`, `spf`, `dmarc` or `mx`.
    pub check: String,
    pub status: HealthStatus,
    /// What was found.
    pub detail: String,
    /// What to do; empty if all is well.
    pub advice: String,
    pub expected: Option<DnsRecord>,
    /// The status before the DNS stopped answering.
    pub last_known: Option<HealthStatus>,
}

impl DomainCheck {
    fn effective(&self) -> HealthStatus {
        match self.status {
            HealthStatus::Unknown => self.last_known.unwrap_or(HealthStatus::Unknown),
            known => known,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainHealth {
    pub domain: String,
    pub status: HealthStatus,
    pub results: Vec<DomainCheck>,
    pub checked_at: DateTime<Utc>,
    /// When any result last changed.
    pub changed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DomainChange {
    pub at: DateTime<Utc>,
    pub from_status: HealthStatus,
    pub to_status: HealthStatus,
    pub detail: String,
}

/// The new state of a domain and what changed. As long as the DNS does not answer, what was
/// known before still counts; silence is no change.
#[must_use]
pub fn next_health(
    old: Option<&DomainHealth>,
    domain: &str,
    found: Vec<DomainCheck>,
    now: DateTime<Utc>,
) -> (DomainHealth, Option<DomainChange>) {
    let before = |check: &str| old.and_then(|o| o.results.iter().find(|r| r.check == check));
    let results: Vec<_> = found
        .into_iter()
        .map(|check| {
            let known = before(&check.check)
                .map(DomainCheck::effective)
                .filter(|s| check.status == HealthStatus::Unknown && *s != HealthStatus::Unknown);
            DomainCheck {
                last_known: known,
                ..check
            }
        })
        .collect();
    let worst = results.iter().map(DomainCheck::effective).max();
    let missing = results
        .iter()
        .any(|r| r.effective() == HealthStatus::Unknown);
    let status = match worst {
        // "Ok" would claim more than is known.
        Some(HealthStatus::Ok) if missing => HealthStatus::Unknown,
        other => other.unwrap_or(HealthStatus::Unknown),
    };
    let changes: Vec<_> = results
        .iter()
        .filter_map(|new| {
            let from = before(&new.check)?.effective();
            let to = new.effective();
            let changed = from != to && from != HealthStatus::Unknown;
            changed.then(|| {
                let name = new.check.to_uppercase();
                format!(
                    "{name}: {} → {} ({})",
                    from.as_str(),
                    to.as_str(),
                    new.detail
                )
            })
        })
        .collect();
    let change = old.filter(|_| !changes.is_empty()).map(|old| DomainChange {
        at: now,
        from_status: old.status,
        to_status: status,
        detail: changes.join("; "),
    });
    let changed_at = match old {
        Some(old) if change.is_none() => old.changed_at,
        _ => now,
    };
    let health = DomainHealth {
        domain: domain.to_string(),
        status,
        results,
        checked_at: now,
        changed_at,
    };
    (health, change)
}

#[async_trait]
pub trait DomainHealthRepository: Send + Sync {
    async fn list(&self) -> DomainResult<Vec<DomainHealth>>;
    async fn get(&self, domain: &str) -> DomainResult<Option<DomainHealth>>;
    async fn save(&self, health: &DomainHealth, change: Option<&DomainChange>) -> DomainResult<()>;
    /// Newest first.
    async fn changes(&self, domain: &str, limit: i64) -> DomainResult<Vec<DomainChange>>;
    /// Sending domains (in lowercase) not checked since `before`, the longest first.
    async fn due(&self, before: DateTime<Utc>, limit: i64) -> DomainResult<Vec<String>>;
    /// Forget domains that do not send any more, and changes before `before`.
    async fn prune(&self, before: DateTime<Utc>) -> DomainResult<()>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use HealthStatus::{Failing, Ok, Unknown, Warning};

    fn check(name: &str, status: HealthStatus) -> DomainCheck {
        DomainCheck {
            check: name.into(),
            status,
            detail: format!("found {name}"),
            advice: String::new(),
            expected: None,
            last_known: None,
        }
    }

    fn at(hour: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(hour * 3_600, 0).unwrap()
    }

    #[test]
    fn changes_are_recorded_and_silence_is_none() {
        let step = |old: Option<&DomainHealth>, hour, dkim, spf| {
            next_health(
                old,
                "x.test",
                vec![check("dkim", dkim), check("spf", spf)],
                at(hour),
            )
        };
        let (first, change) = step(None, 1, Ok, Unknown);
        assert_eq!((first.status, change), (Unknown, None), "one is not known");
        let (known, change) = step(Some(&first), 2, Ok, Ok);
        assert_eq!((known.status, change, known.changed_at), (Ok, None, at(1)));

        let (silent, change) = step(Some(&known), 3, Unknown, Unknown);
        assert_eq!((silent.status, change), (Ok, None));
        assert_eq!(silent.results[0].last_known, Some(Ok));
        let (silent, _) = step(Some(&silent), 4, Unknown, Unknown);
        assert_eq!(
            silent.results[0].last_known,
            Some(Ok),
            "for as long as it takes"
        );

        let (broken, change) = step(Some(&silent), 5, Failing, Ok);
        let change = change.unwrap();
        assert_eq!((change.from_status, change.to_status), (Ok, Failing));
        assert_eq!(change.detail, "DKIM: ok → failing (found dkim)");
        assert_eq!((broken.status, broken.changed_at), (Failing, at(5)));

        // Another problem is news as well, even if the domain was failing before.
        let (worse, change) = step(Some(&broken), 6, Failing, Warning);
        assert_eq!(change.unwrap().detail, "SPF: ok → warning (found spf)");
        assert_eq!(worse.status, Failing);
    }
}
