//! Validation records, and waiting until the world can see them.

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use async_trait::async_trait;
use hickory_resolver::config::{
    NameServerConfig, NameServerConfigGroup, Protocol, ResolverConfig, ResolverOpts,
};
use hickory_resolver::error::ResolveErrorKind;
use hickory_resolver::TokioAsyncResolver;
use iris_core::{DomainError, DomainResult};

/// A TXT record that Iris created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxtRecord {
    pub zone_id: String,
    /// The domain of the zone.
    pub zone: String,
    pub record_id: String,
}

/// Where the DNS records of a domain are managed.
#[async_trait]
pub trait DnsProvider: Send + Sync {
    async fn set_txt(&self, name: &str, value: &str) -> DomainResult<TxtRecord>;
    /// Removing a record that is already gone is not an error.
    async fn remove_txt(&self, record: &TxtRecord) -> DomainResult<()>;
}

/// Waits until the name servers of a zone answer with a record.
#[derive(Debug, Clone)]
pub struct Propagation {
    /// Ask these instead of the authoritative servers.
    pub servers: Vec<SocketAddr>,
    pub timeout: Duration,
    pub interval: Duration,
}

impl Default for Propagation {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            timeout: Duration::from_secs(300),
            interval: Duration::from_secs(5),
        }
    }
}

impl Propagation {
    /// # Errors
    /// If some server still does not have the record when the time is up.
    pub async fn wait(&self, zone: &str, name: &str, value: &str) -> DomainResult<()> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        loop {
            let missing = match self.missing(zone, name, value).await {
                Ok(None) => return Ok(()),
                Ok(Some(server)) => format!("{server} does not have the record"),
                Err(e) => e.message,
            };
            if tokio::time::Instant::now() + self.interval > deadline {
                return Err(DomainError::upstream(format!(
                    "the DNS record {name} was not visible after {} seconds: {missing}",
                    self.timeout.as_secs()
                )));
            }
            tokio::time::sleep(self.interval).await;
        }
    }

    /// A server without the record. Servers that do not answer are passed over,
    /// as long as another one does.
    async fn missing(
        &self,
        zone: &str,
        name: &str,
        value: &str,
    ) -> DomainResult<Option<SocketAddr>> {
        let servers = if self.servers.is_empty() {
            authoritative(zone).await?
        } else {
            self.servers.clone()
        };
        let mut answered = false;
        for server in servers {
            match has_txt(server, name, value).await {
                Some(true) => answered = true,
                Some(false) => return Ok(Some(server)),
                None => {}
            }
        }
        if answered {
            Ok(None)
        } else {
            Err(DomainError::upstream(format!(
                "no name server of {zone} answered"
            )))
        }
    }
}

async fn authoritative(zone: &str) -> DomainResult<Vec<SocketAddr>> {
    let failed = |e| DomainError::upstream(format!("cannot find the name servers of {zone}: {e}"));
    let resolver = TokioAsyncResolver::tokio_from_system_conf().map_err(failed)?;
    let mut servers = BTreeSet::new();
    for ns in resolver.ns_lookup(absolute(zone)).await.map_err(failed)? {
        // IPv4 only: a host without IPv6 could not ask the others.
        if let Ok(addresses) = resolver.ipv4_lookup(ns.0.clone()).await {
            servers.extend(
                addresses
                    .iter()
                    .map(|a| SocketAddr::new(IpAddr::V4(a.0), 53)),
            );
        }
    }
    Ok(servers.into_iter().collect())
}

fn absolute(name: &str) -> String {
    format!("{}.", name.trim_end_matches('.'))
}

/// `None` if the server gives no usable answer.
async fn has_txt(server: SocketAddr, name: &str, value: &str) -> Option<bool> {
    let mut servers = NameServerConfigGroup::new();
    for protocol in [Protocol::Udp, Protocol::Tcp] {
        servers.push(NameServerConfig::new(server, protocol));
    }
    let mut options = ResolverOpts::default();
    options.cache_size = 0;
    options.attempts = 1;
    options.timeout = Duration::from_secs(4);
    options.use_hosts_file = false;
    options.recursion_desired = false;
    let config = ResolverConfig::from_parts(None, vec![], servers);
    let resolver = TokioAsyncResolver::tokio(config, options);
    match resolver.txt_lookup(absolute(name)).await {
        Ok(found) => Some(found.iter().any(|txt| {
            let text: Vec<u8> = txt.txt_data().iter().flat_map(|p| p.to_vec()).collect();
            text == value.as_bytes()
        })),
        Err(e) => matches!(e.kind(), ResolveErrorKind::NoRecordsFound { .. }).then_some(false),
    }
}
