//! Checks the sending domains (spec 018 US4), one node does it.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use futures::stream::{self, StreamExt};
use iris_core::dkim_rotation::{dkim_record_name, dkim_record_value};
use iris_core::domain_health::{next_health, DnsRecord, DomainCheck, DomainHealth, HealthStatus};
use iris_core::entity::DkimDomain;
use iris_core::{
    DkimRepository, DomainError, DomainHealthRepository, DomainResult, OutboundRepository,
};
use iris_selftest::{dkim, dns, CheckResult, CheckStatus, DnsProbe};

use crate::Job;

const EVERY: Duration = Duration::from_secs(60);
/// Checks are due before the promised 6 hours are over.
const CHECK_AFTER_MINUTES: i64 = 330;
const DOMAINS_PER_RUN: i64 = 20;
const AT_ONCE: usize = 5;
const KEEP_CHANGES_DAYS: i64 = 400;
/// For all lookups of one kind. SPF records can need more than ten.
const TIMEOUT: Duration = Duration::from_secs(15);

/// Asks the DNS about sending domains and keeps the answers.
pub struct DomainChecker {
    dkim: Arc<dyn DkimRepository>,
    outbound: Arc<dyn OutboundRepository>,
    repo: Arc<dyn DomainHealthRepository>,
    dns: Arc<dyn DnsProbe>,
}

impl std::fmt::Debug for DomainChecker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DomainChecker").finish_non_exhaustive()
    }
}

impl DomainChecker {
    #[must_use]
    pub fn new(
        dkim: Arc<dyn DkimRepository>,
        outbound: Arc<dyn OutboundRepository>,
        repo: Arc<dyn DomainHealthRepository>,
        dns: Arc<dyn DnsProbe>,
    ) -> Self {
        Self {
            dkim,
            outbound,
            repo,
            dns,
        }
    }

    /// Check one sending domain now.
    ///
    /// # Errors
    /// Not found if it is no (enabled) DKIM domain; otherwise storage errors.
    pub async fn check(&self, domain: &str) -> DomainResult<DomainHealth> {
        let signer = self
            .dkim
            .list()
            .await?
            .into_iter()
            .find(|d| d.enabled && d.domain.eq_ignore_ascii_case(domain))
            .ok_or_else(|| DomainError::not_found("this is no sending domain with DKIM"))?;
        let egress_ips: Vec<String> = self
            .outbound
            .list_vmtas()
            .await?
            .into_iter()
            .filter(|v| v.enabled)
            .map(|v| v.ip_address)
            .collect();
        let domain = signer.domain.to_lowercase();
        let found = self.ask(&domain, &signer, &egress_ips).await;
        let old = self.repo.get(&domain).await?;
        let (health, change) = next_health(old.as_ref(), &domain, found, Utc::now());
        self.repo.save(&health, change.as_ref()).await?;
        if let Some(c) = change {
            tracing::info!(%domain, status = c.to_status.as_str(), "domain check changed: {}", c.detail);
        }
        Ok(health)
    }

    async fn ask(&self, domain: &str, signer: &DkimDomain, ips: &[String]) -> Vec<DomainCheck> {
        let dns = self.dns.as_ref();
        let one = async { vec![dns::check_domain_mx(dns, domain).await] };
        let (dkim, spf, dmarc, mx) = tokio::join!(
            in_time(dns::check_dkim(
                dns,
                domain,
                &signer.selector,
                &signer.public_key
            )),
            in_time(dns::check_spf(dns, domain, ips)),
            in_time(dns::check_dmarc(dns, domain)),
            in_time(one),
        );
        let dkim = DomainCheck {
            expected: Some(DnsRecord {
                name: dkim_record_name(&signer.selector, domain),
                value: dkim_record_value(&signer.public_key),
            }),
            ..summary("dkim", dkim)
        };
        let dmarc = DomainCheck {
            expected: Some(DnsRecord {
                name: format!("_dmarc.{domain}"),
                value: format!("v=DMARC1; p=none; rua=mailto:dmarc@{domain}"),
            }),
            ..summary("dmarc", dmarc)
        };
        [dkim, summary("spf", spf), dmarc, summary("mx", mx)]
            .into_iter()
            .map(|c| match (c.check.as_str(), c.status) {
                ("dkim", HealthStatus::Warning | HealthStatus::Failing)
                | ("dmarc", HealthStatus::Warning) => c,
                _ => DomainCheck {
                    expected: None,
                    ..c
                },
            })
            .collect()
    }

    /// Whether this key is published. If not: what is there instead.
    ///
    /// # Errors
    /// Dependency if the DNS does not answer.
    pub async fn published(
        &self,
        selector: &str,
        domain: &str,
        public_key: &str,
    ) -> DomainResult<Result<(), Vec<String>>> {
        let name = dkim_record_name(selector, domain);
        let txts = tokio::time::timeout(TIMEOUT, self.dns.txt(&name))
            .await
            .map_err(|_| DomainError::dependency("the DNS did not answer in time"))?
            .map_err(|e| DomainError::dependency(format!("the DNS did not answer: {e}")))?;
        let mut keys = txts.iter().filter(|t| dkim::is_dkim_record(t));
        let matches =
            |t: &String| dkim::published_key(t).is_some_and(|p| dkim::keys_match(&p, public_key));
        // With a second key there, receivers may take the wrong one.
        Ok(match (keys.next(), keys.next()) {
            (Some(only), None) if matches(only) => Ok(()),
            _ => Err(txts),
        })
    }
}

/// `None` if the DNS took too long.
async fn in_time(check: impl Future<Output = Vec<CheckResult>>) -> Option<Vec<CheckResult>> {
    tokio::time::timeout(TIMEOUT, check).await.ok()
}

/// One result: the worst. If a part is not known, neither is the whole, unless it is bad.
fn summary(name: &str, results: Option<Vec<CheckResult>>) -> DomainCheck {
    let rank = |r: &CheckResult| match r.status {
        CheckStatus::Pass => 0,
        CheckStatus::Unknown => 1,
        CheckStatus::Warn => 2,
        CheckStatus::Fail => 3,
    };
    let results = results.unwrap_or_default();
    // Of equals the first one, which has the record.
    let worst = results.iter().rev().max_by_key(|r| rank(r));
    let (status, detail, advice) = match worst {
        Some(r) => (
            match r.status {
                CheckStatus::Pass => HealthStatus::Ok,
                CheckStatus::Unknown => HealthStatus::Unknown,
                CheckStatus::Warn => HealthStatus::Warning,
                CheckStatus::Fail => HealthStatus::Failing,
            },
            r.observed.clone().unwrap_or_default(),
            r.hint.clone().unwrap_or_default(),
        ),
        None => (
            HealthStatus::Unknown,
            "the DNS did not answer in time".into(),
            String::new(),
        ),
    };
    DomainCheck {
        check: name.into(),
        status,
        detail,
        advice,
        expected: None,
        last_known: None,
    }
}

/// Checks each sending domain at least every 6 hours.
#[derive(Debug)]
pub struct DomainHealthJob {
    checker: Arc<DomainChecker>,
}

impl DomainHealthJob {
    #[must_use]
    pub fn new(checker: Arc<DomainChecker>) -> Self {
        Self { checker }
    }
}

#[async_trait]
impl Job for DomainHealthJob {
    fn name(&self) -> String {
        "domain-health".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let (checker, now) = (&self.checker, Utc::now());
        let before = now - chrono::Duration::minutes(CHECK_AFTER_MINUTES);
        let due = checker.repo.due(before, DOMAINS_PER_RUN).await?;
        let failed: Vec<_> = stream::iter(due)
            .map(|domain| async move { checker.check(&domain).await.err() })
            .buffer_unordered(AT_ONCE)
            .filter_map(|e| async { e })
            .collect()
            .await;
        checker
            .repo
            .prune(now - chrono::Duration::days(KEEP_CHANGES_DAYS))
            .await?;
        failed.into_iter().next().map_or(Ok(()), Err)
    }
}
