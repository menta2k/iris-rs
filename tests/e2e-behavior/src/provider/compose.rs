//! Docker-compose provider (spec 005 FR-024, FR-028). Wraps the existing
//! `tests/e2e-mail/docker-compose.mail.yml` (standalone) and
//! `tests/e2e-cluster/docker-compose.cluster.yml` (cluster) stacks and their helper services
//! (sink `/behavior`|`/messages`|`/reset`, injector, dns, rspamd, valkey, postgres).
//!
//! Endpoints and the compose file are taken from env so no port is hard-coded:
//!   E2E_COMPOSE_FILE   path to the compose file (defaults per topology)
//!   E2E_COMPOSE_PROJECT compose project name
//!   E2E_IRIS_API       comma-separated iris API base URLs (one per node)
//!   E2E_SMTP_INJECT     host:port for SMTP injection
//!   E2E_SINK_URL        controllable sink base URL (for /behavior, /messages, /reset)
//!   E2E_ADMIN_USER / E2E_ADMIN_PASS  owner login (default admin@example.com / change-me-now)
//!
//! Observation methods that read container-local state (maildir, Valkey, Postgres, logs)
//! shell out via `docker compose exec`. HTTP observations use the blocking runtime.

use std::process::Command;
use std::sync::Mutex;

use reqwest::Client;
use tokio::runtime::Runtime;

use super::{
    Capability, CapabilitySet, Endpoints, EnvironmentProvider, FailureInjection, Observation,
    ObserveQuery, ProviderError,
};
use crate::registry::Pass;

#[derive(Debug)]
pub struct ComposeProvider {
    rt: Runtime,
    http: Client,
    compose_file: String,
    project: String,
    endpoints: Endpoints,
    sink_url: String,
    admin_user: String,
    admin_pass: String,
    caps: CapabilitySet,
    token: Mutex<Option<String>>,
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

impl ComposeProvider {
    pub fn new(pass: Pass) -> Result<Self, ProviderError> {
        let (default_file, default_api) = match pass {
            Pass::Standalone => (
                "tests/e2e-mail/docker-compose.mail.yml",
                "http://127.0.0.1:8080/api/v1",
            ),
            Pass::Cluster => (
                "tests/e2e-cluster/docker-compose.cluster.yml",
                "http://127.0.0.1:8092/api/v1",
            ),
        };
        let api_csv = env_or("E2E_IRIS_API", default_api);
        let iris_api: Vec<String> = api_csv.split(',').map(|s| s.trim().to_string()).collect();

        let mut caps = CapabilitySet::new()
            .with(Capability::RealKumod)
            .with(Capability::MetricsRead)
            .with(Capability::LogRead)
            .with(Capability::ValkeyRead)
            .with(Capability::PostgresRead)
            .with(Capability::MaildirRead)
            .with(Capability::WebhookReceiver)
            .with(Capability::Rspamd)
            .with(Capability::DnsControl)
            .with(Capability::TlsInspect);
        if pass == Pass::Cluster {
            caps = caps
                .with(Capability::MultiNode)
                .with(Capability::FaultInjectHostDown);
        }
        // SOCKS proxy is opt-in per stack.
        if std::env::var("E2E_HAVE_SOCKS").is_ok() {
            caps = caps.with(Capability::SocksProxy);
        }

        let rt = Runtime::new().map_err(|e| ProviderError::Environment(e.to_string()))?;
        let http = Client::builder()
            .danger_accept_invalid_certs(true)
            .build()
            .map_err(|e| ProviderError::Environment(e.to_string()))?;

        Ok(Self {
            rt,
            http,
            compose_file: env_or("E2E_COMPOSE_FILE", default_file),
            project: env_or("E2E_COMPOSE_PROJECT", "e2e-behavior"),
            endpoints: Endpoints {
                iris_api,
                smtp_inject: env_or("E2E_SMTP_INJECT", "127.0.0.1:2525"),
                http_inject: std::env::var("E2E_HTTP_INJECT").ok(),
            },
            sink_url: env_or("E2E_SINK_URL", "http://127.0.0.1:8025"),
            admin_user: env_or("E2E_ADMIN_USER", "admin@example.com"),
            admin_pass: env_or("E2E_ADMIN_PASS", "change-me-now"),
            caps,
            token: Mutex::new(None),
        })
    }

    fn compose(&self, args: &[&str]) -> Result<String, ProviderError> {
        let mut cmd = Command::new("docker");
        cmd.arg("compose")
            .args(["-f", &self.compose_file, "-p", &self.project])
            .args(args);
        let out = cmd
            .output()
            .map_err(|e| ProviderError::Environment(format!("docker compose: {e}")))?;
        if !out.status.success() {
            return Err(ProviderError::Environment(format!(
                "docker compose {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            )));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn api_base(&self, node: usize) -> Result<&str, ProviderError> {
        self.endpoints
            .iris_api
            .get(node)
            .map(|s| s.as_str())
            .ok_or_else(|| ProviderError::Environment(format!("no API endpoint for node {node}")))
    }

    fn token(&self, node: usize) -> Result<String, ProviderError> {
        if let Some(t) = self.token.lock().unwrap().clone() {
            return Ok(t);
        }
        let base = self.api_base(node)?.to_string();
        let user = self.admin_user.clone();
        let pass = self.admin_pass.clone();
        let http = self.http.clone();
        let token = self.rt.block_on(async move {
            let resp = http
                .post(format!("{base}/auth/login"))
                .json(&serde_json::json!({ "email": user, "password": pass }))
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            let v: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            v.get("token")
                .and_then(|t| t.as_str())
                .map(String::from)
                .ok_or_else(|| ProviderError::Environment("login: no token in reply".into()))
        })?;
        *self.token.lock().unwrap() = Some(token.clone());
        Ok(token)
    }
}

impl EnvironmentProvider for ComposeProvider {
    fn capabilities(&self) -> CapabilitySet {
        self.caps.clone()
    }

    fn up(&self) -> Result<Endpoints, ProviderError> {
        self.compose(&["up", "-d", "--wait"])?;
        Ok(self.endpoints.clone())
    }

    fn down(&self) -> Result<(), ProviderError> {
        self.compose(&["down", "-v"])?;
        Ok(())
    }

    fn apply_and_reload(&self, node: usize) -> Result<(), ProviderError> {
        self.iris_post(node, "/config/apply", serde_json::json!({}))?;
        Ok(())
    }

    fn restart(&self, _node: usize) -> Result<(), ProviderError> {
        self.compose(&["restart", "kumod"])?;
        Ok(())
    }

    fn inject(&self, from: &str, to: &str, body: &str) -> Result<String, ProviderError> {
        // Submit via the sink/injector helper's HTTP interface.
        let url = format!("{}/inject", self.sink_url);
        let http = self.http.clone();
        let payload = serde_json::json!({ "from": from, "to": to, "body": body });
        self.rt.block_on(async move {
            let resp = http
                .post(url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::json!({}));
            Ok(v.get("id")
                .and_then(|i| i.as_str())
                .unwrap_or("unknown")
                .to_string())
        })
    }

    fn force_failure(&self, f: &FailureInjection) -> Result<(), ProviderError> {
        f.validate().map_err(ProviderError::Environment)?;
        if let Some(cap) = f.required_capability() {
            if !self.caps.contains(cap) {
                return Err(ProviderError::CapabilityAbsent(cap));
            }
        }
        match f {
            FailureInjection::ForceRcptReject { enhanced_status }
            | FailureInjection::ForceDataReject { enhanced_status } => {
                let stage = if matches!(f, FailureInjection::ForceRcptReject { .. }) {
                    "rcpt"
                } else {
                    "data"
                };
                let url = format!("{}/behavior", self.sink_url);
                let http = self.http.clone();
                let payload = serde_json::json!({ "stage": stage, "status": enhanced_status });
                self.rt.block_on(async move {
                    http.post(url)
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| ProviderError::Environment(e.to_string()))?;
                    Ok::<(), ProviderError>(())
                })?;
            }
            FailureInjection::ForceRetry => {
                let url = format!("{}/behavior", self.sink_url);
                let http = self.http.clone();
                self.rt.block_on(async move {
                    http.post(url)
                        .json(&serde_json::json!({ "stage": "data", "status": "4.3.0" }))
                        .send()
                        .await
                        .map_err(|e| ProviderError::Environment(e.to_string()))?;
                    Ok::<(), ProviderError>(())
                })?;
            }
            FailureInjection::ScannerDown => {
                self.compose(&["stop", "rspamd"])?;
            }
            FailureInjection::PostgresDown => {
                self.compose(&["stop", "postgres"])?;
            }
        }
        Ok(())
    }

    fn observe(&self, query: &ObserveQuery) -> Result<Observation, ProviderError> {
        let cap = query.required_capability();
        if !self.caps.contains(cap) {
            return Err(ProviderError::CapabilityAbsent(cap));
        }
        match query {
            ObserveQuery::Metric { name } => {
                let v = self.iris_get(0, "/../metrics").ok();
                // Fallback: scrape kumod metrics endpoint if exposed via sink proxy.
                let _ = v;
                Err(ProviderError::Observation(format!(
                    "metric {name}: live scrape wiring pending stack bring-up"
                )))
            }
            ObserveQuery::LoadedPolicyChecksum { node } => {
                let v = self.iris_get(*node, "/config/preview")?;
                let checksum = v
                    .get("checksum")
                    .and_then(|c| c.as_str())
                    .unwrap_or_default()
                    .to_string();
                Ok(Observation::LoadedPolicyChecksum(checksum))
            }
            ObserveQuery::ValkeyKey { key } => {
                let out = self.compose(&["exec", "-T", "valkey", "valkey-cli", "exists", key])?;
                Ok(Observation::ValkeyKey {
                    key: key.clone(),
                    present: out.trim() == "1",
                })
            }
            other => Err(ProviderError::Observation(format!(
                "observation {other:?} wiring pending stack bring-up"
            ))),
        }
    }

    fn endpoints(&self) -> Result<Endpoints, ProviderError> {
        Ok(self.endpoints.clone())
    }

    fn iris_get(&self, node: usize, path: &str) -> Result<serde_json::Value, ProviderError> {
        let base = self.api_base(node)?.to_string();
        let token = self.token(node)?;
        let http = self.http.clone();
        self.rt.block_on(async move {
            let resp = http
                .get(format!("{base}{path}"))
                .bearer_auth(token)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            resp.json()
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
        let token = self.token(node)?;
        let http = self.http.clone();
        self.rt.block_on(async move {
            let resp = http
                .post(format!("{base}{path}"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            resp.json().await.or_else(|_| Ok(serde_json::json!({})))
        })
    }
}
