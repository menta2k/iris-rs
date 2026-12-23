//! SSH/KVM provider (spec 005 FR-024, FR-025). Runs the identical scenario set against
//! operator-provided hosts. Host list and key come from env:
//!   E2E_SSH_HOSTS  comma-separated hosts (one per node)
//!   E2E_SSH_KEY    path to the private key
//!   E2E_IRIS_API   comma-separated iris API base URLs (one per node)
//!   E2E_IRIS_USER / E2E_IRIS_PASS  admin login (optional; dev-bypass hosts need none)
//!   E2E_SSH_CAPS   comma-separated extra capability tokens the operator vouches for
//!
//! The HTTP-reachable surface (the iris REST API on each node, plus config apply/reload) is
//! implemented directly over HTTP — this is all the US1–US4 API-driven scenarios need and it is
//! genuinely infra-agnostic (no `docker`, no container paths). Host-local actions that require a
//! shell on the box (injecting SMTP traffic, forcing bounces, reading maildir files / kumod logs,
//! restarting the process) return a clear "pending" error so a live run surfaces the
//! unimplemented step loudly rather than passing silently; wiring them up is an SSH-exec exercise
//! for whoever supplies the hosts (T031/T033).

use std::sync::Mutex;

use reqwest::Client;
use tokio::runtime::Runtime;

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
    rt: Runtime,
    http: Client,
    admin_user: String,
    admin_pass: String,
    token: Mutex<Option<Option<String>>>,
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

        let rt = Runtime::new().map_err(|e| ProviderError::Environment(e.to_string()))?;
        let http = Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| ProviderError::Environment(e.to_string()))?;

        Ok(Self {
            hosts,
            endpoints: Endpoints {
                iris_api,
                smtp_inject: std::env::var("E2E_SMTP_INJECT").unwrap_or_default(),
                http_inject: std::env::var("E2E_HTTP_INJECT").ok(),
            },
            caps,
            rt,
            http,
            admin_user: std::env::var("E2E_IRIS_USER").unwrap_or_default(),
            admin_pass: std::env::var("E2E_IRIS_PASS").unwrap_or_default(),
            token: Mutex::new(None),
        })
    }

    fn api_base(&self, node: usize) -> Result<&str, ProviderError> {
        self.endpoints
            .iris_api
            .get(node)
            .map(|s| s.as_str())
            .ok_or_else(|| ProviderError::Environment(format!("no API endpoint for node {node}")))
    }

    /// Resolve an auth token lazily. Hosts with no admin creds configured run unauthenticated
    /// (dev-bypass); a login failure caches `None` so requests just go out without a bearer.
    fn token(&self, node: usize) -> Option<String> {
        {
            let guard = self.token.lock().unwrap();
            if let Some(cached) = guard.as_ref() {
                return cached.clone();
            }
        }
        let resolved = self.try_login(node).ok().flatten();
        *self.token.lock().unwrap() = Some(resolved.clone());
        resolved
    }

    fn try_login(&self, node: usize) -> Result<Option<String>, ProviderError> {
        if self.admin_user.is_empty() {
            return Ok(None);
        }
        let base = self.api_base(node)?.to_string();
        let user = self.admin_user.clone();
        let pass = self.admin_pass.clone();
        let http = self.http.clone();
        self.rt.block_on(async move {
            let resp = http
                .post(format!("{base}/auth/login"))
                .json(&serde_json::json!({ "email": user, "password": pass }))
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            if !resp.status().is_success() {
                return Ok(None);
            }
            let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::json!({}));
            Ok(v.get("token").and_then(|t| t.as_str()).map(String::from))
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
        "ssh provider: {what} needs a shell on the host (SSH exec) — not yet wired up"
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
    fn apply_and_reload(&self, node: usize) -> Result<(), ProviderError> {
        // The iris-side action is HTTP-reachable: publish the pending config. On a host, kumod
        // picks the new policy up via its own watch/SIGHUP; verifying that reload landed needs
        // log access (see `observe`), which is the pending host-local surface.
        self.iris_post(node, "/kumo-config/apply", serde_json::json!({}))
            .map(|_| ())
    }
    fn restart(&self, _node: usize) -> Result<(), ProviderError> {
        pending("restart")
    }
    fn reload(&self, node: usize) -> Result<(), ProviderError> {
        self.iris_post(node, "/kumo-config/apply", serde_json::json!({}))
            .map(|_| ())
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
    fn iris_get(&self, node: usize, path: &str) -> Result<serde_json::Value, ProviderError> {
        let base = self.api_base(node)?.to_string();
        let token = self.token(node);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let mut req = http.get(format!("{base}{path}"));
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            req.send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?
                .json()
                .await
                .map_err(|e| ProviderError::Observation(e.to_string()))
        })
    }
    fn iris_post(
        &self,
        node: usize,
        path: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        let base = self.api_base(node)?.to_string();
        let token = self.token(node);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let mut req = http.post(format!("{base}{path}")).json(&body);
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(ProviderError::Environment(format!(
                    "POST {path} -> {}",
                    resp.status()
                )));
            }
            resp.json().await.or_else(|_| Ok(serde_json::json!({})))
        })
    }
    fn iris_delete(&self, node: usize, path: &str) -> Result<(), ProviderError> {
        let base = self.api_base(node)?.to_string();
        let token = self.token(node);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let mut req = http.delete(format!("{base}{path}"));
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(ProviderError::Environment(format!(
                    "DELETE {path} -> {}",
                    resp.status()
                )));
            }
            Ok(())
        })
    }

    fn iris_patch(
        &self,
        node: usize,
        path: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, ProviderError> {
        let base = self.api_base(node)?.to_string();
        let token = self.token(node);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let mut req = http.patch(format!("{base}{path}")).json(&body);
            if let Some(t) = token {
                req = req.bearer_auth(t);
            }
            let resp = req
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(ProviderError::Environment(format!(
                    "PATCH {path} -> {}",
                    resp.status()
                )));
            }
            resp.json().await.or_else(|_| Ok(serde_json::json!({})))
        })
    }
}

#[allow(dead_code)]
impl SshProvider {
    pub fn host_count(&self) -> usize {
        self.hosts.len()
    }
}
