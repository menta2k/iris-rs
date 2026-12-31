//! DNS for the checks, from the servers chosen in the global settings.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use iris_core::dns_servers::parse_dns_servers;
use iris_selftest::live::LiveDns;
use iris_selftest::probe::{DnsProbe, ProbeError, ProbeResult};

use crate::settings::SettingsProvider;

/// Asks the DNS servers of the global settings, or the resolver of this node when none
/// are chosen. A change of the setting is followed within seconds.
pub struct CheckDns {
    settings: Arc<SettingsProvider>,
    /// The resolver in use, and the setting it was made for.
    current: Mutex<Option<(Vec<String>, Arc<LiveDns>)>>,
}

impl std::fmt::Debug for CheckDns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckDns").finish_non_exhaustive()
    }
}

impl CheckDns {
    #[must_use]
    pub fn new(settings: Arc<SettingsProvider>) -> Self {
        Self {
            settings,
            current: Mutex::new(None),
        }
    }

    async fn resolver(&self) -> ProbeResult<Arc<LiveDns>> {
        let settings = self
            .settings
            .current()
            .await
            .map_err(|e| ProbeError::new(format!("settings: {e}")))?;
        let chosen = &settings.check_dns_servers;
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((made_for, resolver)) = current.as_ref() {
            if made_for == chosen {
                return Ok(resolver.clone());
            }
        }
        let servers = parse_dns_servers(chosen).map_err(|e| ProbeError::new(e.to_string()))?;
        let resolver = Arc::new(LiveDns::with_servers(&servers));
        *current = Some((chosen.clone(), resolver.clone()));
        Ok(resolver)
    }
}

#[async_trait]
impl DnsProbe for CheckDns {
    async fn lookup_ip(&self, host: &str) -> ProbeResult<Vec<IpAddr>> {
        self.resolver().await?.lookup_ip(host).await
    }
    async fn reverse(&self, ip: IpAddr) -> ProbeResult<Vec<String>> {
        self.resolver().await?.reverse(ip).await
    }
    async fn mx(&self, domain: &str) -> ProbeResult<Vec<String>> {
        self.resolver().await?.mx(domain).await
    }
    async fn txt(&self, name: &str) -> ProbeResult<Vec<String>> {
        self.resolver().await?.txt(name).await
    }
}
