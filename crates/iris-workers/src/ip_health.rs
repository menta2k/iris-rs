//! Asks the blocklists and DNS about every sending address (specs 015 and 016).

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_core::ip_health::{DnsStatus, ReverseDns};
use iris_core::{DomainResult, IpHealthRepository, IpListing};
use iris_selftest::blocklist::{list_name, Blocklists, Listing};
use iris_selftest::dns::reverse_dns;
use iris_selftest::spf::is_public;
use iris_selftest::DnsProbe;

use crate::Job;

const EVERY: Duration = Duration::from_secs(60);
const CHECK_AFTER_HOURS: i64 = 4;
/// A list that did not answer is asked again sooner. Lists limit how often they answer.
const IPS_PER_RUN: i64 = 5;

pub struct IpHealthJob {
    repo: Arc<dyn IpHealthRepository>,
    lists: Arc<Blocklists>,
    dns: Arc<dyn DnsProbe>,
}

impl std::fmt::Debug for IpHealthJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpHealthJob").finish_non_exhaustive()
    }
}

impl IpHealthJob {
    #[must_use]
    pub fn new(
        repo: Arc<dyn IpHealthRepository>,
        lists: Arc<Blocklists>,
        dns: Arc<dyn DnsProbe>,
    ) -> Self {
        Self { repo, lists, dns }
    }

    /// Whether there is a list to ask about this address.
    #[must_use]
    pub fn asks_lists(&self, ip: &str) -> bool {
        !self.lists.is_empty() && ip.parse().is_ok_and(is_public)
    }

    async fn ask(&self, ip: IpAddr) -> Vec<IpListing> {
        let answers = self.lists.check(ip).await;
        answers
            .into_iter()
            .map(|a| IpListing {
                list: list_name(&a.zone),
                listed: match a.result {
                    Listing::Listed => Some(true),
                    Listing::NotListed => Some(false),
                    Listing::Unknown => None,
                },
                detail: a.detail,
            })
            .collect()
    }

    /// Checks one address and stores the result.
    ///
    /// # Errors
    /// If it cannot be stored.
    pub async fn check(&self, ip: &str) -> DomainResult<()> {
        // No list knows private addresses, and nobody else sees their name.
        let Some(address) = ip.parse::<IpAddr>().ok().filter(|ip| is_public(*ip)) else {
            let private = ReverseDns {
                status: DnsStatus::Unknown,
                name: None,
                detail: "It is not a public address.".into(),
            };
            return self.repo.save(ip, &[], &private).await;
        };
        let (listings, name) =
            tokio::join!(self.ask(address), reverse_dns(self.dns.as_ref(), address));
        self.repo.save(ip, &listings, &name).await
    }
}

#[async_trait]
impl Job for IpHealthJob {
    fn name(&self) -> String {
        "ip-health".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    async fn tick(&self) -> DomainResult<()> {
        let before = Utc::now() - chrono::Duration::hours(CHECK_AFTER_HOURS);
        for ip in self.repo.due(before, IPS_PER_RUN).await? {
            self.check(&ip).await?;
        }
        self.repo.clean_up().await
    }
}
