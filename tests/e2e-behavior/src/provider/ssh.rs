//! SSH/KVM provider (spec 005 FR-024, FR-025). Runs the identical scenario set against
//! operator-provided hosts. Host list and key come from env:
//!   E2E_SSH_HOSTS  comma-separated hosts (one per node)
//!   E2E_SSH_KEY    path to the private key
//!   E2E_IRIS_API   comma-separated iris API base URLs (one per node)
//!
//! This is a skeleton: it advertises capabilities from host configuration and implements the
//! HTTP-reachable surface; container-local observations return a clear "pending" error so a
//! live run surfaces unimplemented steps rather than silently passing (T031/T033).

use super::{
    Capability, CapabilitySet, Endpoints, EnvironmentProvider, FailureInjection, Observation,
    ObserveQuery, ProviderError,
};
use crate::registry::Pass;

#[derive(Debug)]
pub struct SshProvider {
    hosts: Vec<String>,
    endpoints: Endpoints,
    caps: CapabilitySet,
}

impl SshProvider {
    pub fn new(pass: Pass) -> Result<Self, ProviderError> {
        let hosts: Vec<String> = std::env::var("E2E_SSH_HOSTS")
            .map_err(|_| ProviderError::Environment("E2E_SSH_HOSTS not set".into()))?
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if hosts.is_empty() {
            return Err(ProviderError::Environment("E2E_SSH_HOSTS is empty".into()));
        }
        let iris_api: Vec<String> = std::env::var("E2E_IRIS_API")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let mut caps = CapabilitySet::new()
            .with(Capability::RealKumod)
            .with(Capability::MetricsRead)
            .with(Capability::LogRead);
        if pass == Pass::Cluster || hosts.len() > 1 {
            caps = caps.with(Capability::MultiNode);
        }
        // Operators advertise extra capabilities explicitly via env (comma-separated tokens).
        if let Ok(extra) = std::env::var("E2E_SSH_CAPS") {
            for tok in extra.split(',').map(|s| s.trim()) {
                if let Some(c) = parse_cap(tok) {
                    caps = caps.with(c);
                }
            }
        }

        Ok(Self {
            hosts,
            endpoints: Endpoints {
                iris_api,
                smtp_inject: std::env::var("E2E_SMTP_INJECT").unwrap_or_default(),
                http_inject: std::env::var("E2E_HTTP_INJECT").ok(),
            },
            caps,
        })
    }
}

fn parse_cap(tok: &str) -> Option<Capability> {
    Some(match tok {
        "socks-proxy" => Capability::SocksProxy,
        "rspamd" => Capability::Rspamd,
        "maildir-read" => Capability::MaildirRead,
        "webhook-receiver" => Capability::WebhookReceiver,
        "valkey-read" => Capability::ValkeyRead,
        "postgres-read" => Capability::PostgresRead,
        "dns-control" => Capability::DnsControl,
        "fault-inject-host-down" => Capability::FaultInjectHostDown,
        "tls-inspect" => Capability::TlsInspect,
        _ => return None,
    })
}

fn pending<T>(what: &str) -> Result<T, ProviderError> {
    Err(ProviderError::Environment(format!(
        "ssh provider: {what} not yet implemented"
    )))
}

impl EnvironmentProvider for SshProvider {
    fn capabilities(&self) -> CapabilitySet {
        self.caps.clone()
    }
    fn up(&self) -> Result<Endpoints, ProviderError> {
        // Hosts are expected to be provisioned by the operator; just confirm reachability later.
        Ok(self.endpoints.clone())
    }
    fn down(&self) -> Result<(), ProviderError> {
        Ok(())
    }
    fn apply_and_reload(&self, _node: usize) -> Result<(), ProviderError> {
        pending("apply_and_reload")
    }
    fn restart(&self, _node: usize) -> Result<(), ProviderError> {
        pending("restart")
    }
    fn reload(&self, _node: usize) -> Result<(), ProviderError> {
        pending("reload")
    }
    fn inject(
        &self,
        _from: &str,
        _to: &str,
        _headers: &[(&str, &str)],
        _body: &str,
    ) -> Result<String, ProviderError> {
        pending("inject")
    }
    fn force_failure(&self, _f: &FailureInjection) -> Result<(), ProviderError> {
        pending("force_failure")
    }
    fn clear_failure(&self, _f: &FailureInjection) -> Result<(), ProviderError> {
        pending("clear_failure")
    }
    fn observe(&self, _query: &ObserveQuery) -> Result<Observation, ProviderError> {
        pending("observe")
    }
    fn endpoints(&self) -> Result<Endpoints, ProviderError> {
        Ok(self.endpoints.clone())
    }
    fn iris_get(&self, _node: usize, _path: &str) -> Result<serde_json::Value, ProviderError> {
        pending("iris_get")
    }
    fn iris_post(
        &self,
        _node: usize,
        _path: &str,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        pending("iris_post")
    }
    fn iris_delete(&self, _node: usize, _path: &str) -> Result<(), ProviderError> {
        pending("iris_delete")
    }

    fn iris_patch(
        &self,
        _node: usize,
        _path: &str,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        pending("iris_patch")
    }
}

#[allow(dead_code)]
impl SshProvider {
    pub fn host_count(&self) -> usize {
        self.hosts.len()
    }
}
