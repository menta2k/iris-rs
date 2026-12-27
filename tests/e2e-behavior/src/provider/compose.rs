//! Docker-compose provider (spec 005 FR-024, FR-028). Drives the existing
//! `tests/e2e-mail/docker-compose.mail.yml` (standalone) and
//! `tests/e2e-cluster/docker-compose.cluster.yml` (cluster) stacks and their helper services
//! (controllable sink `/behavior`|`/messages`|`/reset`, dns, rspamd, valkey, pg).
//!
//! Aligned with the real harness (tests/e2e-mail): iris API at `/api/v1`, apply at
//! `POST /kumo-config/apply`, reload confirmed by the kumod log line `config change detected`,
//! injection over SMTP to kumod `:2525`, bounces programmed via the sink's recipient-keyed
//! `POST /behavior` (`{recipient,stage,code,message}`), suppression read from Valkey
//! `suppress:<addr>`. Env overrides (no hard-coded host ports leak into scenarios):
//!   E2E_COMPOSE_FILE / E2E_COMPOSE_PROJECT / E2E_IRIS_API / E2E_SMTP_INJECT / E2E_SINK_URL /
//!   E2E_ADMIN_USER / E2E_ADMIN_PASS / E2E_KUMOD_SERVICE

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use reqwest::Client;
use tokio::runtime::Runtime;

use super::{
    Capability, CapabilitySet, Endpoints, EnvironmentProvider, FailureInjection, Observation,
    ObserveQuery, ProviderError, Stage,
};
use crate::registry::Pass;

#[derive(Debug)]
pub struct ComposeProvider {
    rt: Runtime,
    http: Client,
    compose_file: String,
    project: String,
    kumod_service: String,
    endpoints: Endpoints,
    /// Per-node SMTP submission endpoints (`host:port`), one per iris/kumod node. Single-node
    /// stacks hold one entry (== `endpoints.smtp_inject`); the cluster holds three.
    smtp_nodes: Vec<String>,
    sink_url: String,
    rspamd_ctrl: String,
    admin_user: String,
    admin_pass: String,
    maildir_path: String,
    caps: CapabilitySet,
    token: Mutex<Option<Option<String>>>,
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

/// Wrap a value in single quotes for safe embedding in a `sh -c` string.
fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl ComposeProvider {
    pub fn new(pass: Pass) -> Result<Self, ProviderError> {
        // Repo root, resolved at compile time so the compose file path does not depend on the
        // test binary's working directory.
        let repo_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
        let (default_file, default_api, default_kumod, default_project) = match pass {
            Pass::Standalone => (
                format!("{repo_root}/tests/e2e-mail/docker-compose.mail.yml"),
                "http://127.0.0.1:8080/api/v1",
                "kumod-1",
                "iris-e2e-mail",
            ),
            Pass::Cluster => (
                format!("{repo_root}/tests/e2e-cluster/docker-compose.cluster.yml"),
                // Three iris nodes, each published to the host (iris-1/2/3 → 8092/8093/8094).
                "http://127.0.0.1:8092/api/v1,http://127.0.0.1:8093/api/v1,http://127.0.0.1:8094/api/v1",
                "kumod-1",
                "iris-e2e-cluster",
            ),
        };
        let api_csv = env_or("E2E_IRIS_API", default_api);
        let iris_api: Vec<String> = api_csv.split(',').map(|s| s.trim().to_string()).collect();

        // Per-node SMTP submission endpoints + the sink's control URL differ by stack: the
        // mail stack publishes one kumod on :2525 with the sink control on :8025; the cluster
        // publishes kumod-1/2/3 on :2591/2592/2593 with the sink control on :8096.
        let (default_smtp_nodes, default_sink) = match pass {
            Pass::Standalone => ("127.0.0.1:2525", "http://127.0.0.1:8025"),
            Pass::Cluster => (
                "127.0.0.1:2591,127.0.0.1:2592,127.0.0.1:2593",
                "http://127.0.0.1:8096",
            ),
        };
        let smtp_nodes: Vec<String> = env_or("E2E_SMTP_NODES", default_smtp_nodes)
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        // Capabilities reflect what each stack actually exposes.
        let mut caps = CapabilitySet::new()
            .with(Capability::RealKumod)
            .with(Capability::LogRead)
            .with(Capability::ValkeyRead)
            .with(Capability::PostgresRead);
        if pass == Pass::Standalone {
            // The mail stack: a real deliverable kumod, rspamd, SOCKS proxies, a maildir
            // delivery host, and the sink's webhook receiver + wire records.
            caps = caps
                .with(Capability::Rspamd)
                .with(Capability::DnsControl)
                .with(Capability::SocksProxy)
                .with(Capability::TlsInspect) // wire facts via the sink's recorded messages
                .with(Capability::MaildirRead) // maildir files read back via `docker exec` stat
                .with(Capability::WebhookReceiver); // sink's /webhook endpoint captures POSTs
        }
        if pass == Pass::Cluster {
            // The 3-node cluster runs a REAL kumod per node (one submission listener each,
            // all delivering to the shared sink), with cluster-shared Valkey-backed throttles.
            // It advertises the multi-node + fault caps plus the two wire caps the US7 cluster
            // scenarios need: MetricsRead (the sink's concurrency oracle for the aggregate
            // connection cap, T037) and TlsInspect (the sink's per-message EHLO/source records,
            // the egress-source oracle for source pinning, T038).
            caps = caps
                .with(Capability::MultiNode)
                .with(Capability::FaultInjectHostDown)
                .with(Capability::MetricsRead)
                .with(Capability::TlsInspect);
        }
        // VERP is opt-in: only advertise it when the stack was brought up with it enabled
        // (IRIS_VERP_* env on the iris container), signalled to the harness via E2E_VERP.
        if std::env::var("E2E_VERP").is_ok() {
            caps = caps.with(Capability::VerpEnabled);
        }
        // DKIM signing is opt-in: only advertise it when the kumod image is known to expose a
        // working signer (this project's default e2e kumod does NOT — its policy errors on
        // `kumo.dkim.rsa_sha256`), signalled to the harness via E2E_DKIM.
        if std::env::var("E2E_DKIM").is_ok() {
            caps = caps.with(Capability::DkimSigner);
        }
        // Scan enrichment (header stamping / result stream) is opt-in: the default stack runs
        // rspamd in report mode with no result stream, so enrichment produces no observable.
        if std::env::var("E2E_SCAN").is_ok() {
            caps = caps.with(Capability::ScanEnrichment);
        }
        // Fail-open-under-scanner-outage is only observable in-window on a stack whose scanner-down
        // fails fast (the default `compose stop` hangs; iris's scanner client has no timeout).
        if std::env::var("E2E_FAILOPEN").is_ok() {
            caps = caps.with(Capability::FailOpenScan);
        }
        // SMTP listener AUTH: reconfigures + restarts the shared submission listener,
        // so it is opt-in via E2E_SMTP_AUTH (the stack wiring — kumod-as-root + the
        // sourced 0600 auth env file — is always present).
        if std::env::var("E2E_SMTP_AUTH").is_ok() {
            caps = caps.with(Capability::SmtpAuth);
        }
        // Set if iris runs with docker-compose.inject.yml.
        if std::env::var("E2E_INJECT").is_ok() {
            caps = caps.with(Capability::Injection);
        }

        let rt = Runtime::new().map_err(|e| ProviderError::Environment(e.to_string()))?;
        let http = Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| ProviderError::Environment(e.to_string()))?;

        Ok(Self {
            rt,
            http,
            compose_file: env_or("E2E_COMPOSE_FILE", &default_file),
            project: env_or("E2E_COMPOSE_PROJECT", default_project),
            kumod_service: env_or("E2E_KUMOD_SERVICE", default_kumod),
            endpoints: Endpoints {
                iris_api,
                smtp_inject: env_or("E2E_SMTP_INJECT", &smtp_nodes[0]),
                http_inject: std::env::var("E2E_HTTP_INJECT").ok(),
            },
            smtp_nodes,
            sink_url: env_or("E2E_SINK_URL", default_sink),
            rspamd_ctrl: env_or("E2E_RSPAMD_CTRL", "http://127.0.0.1:11333"),
            admin_user: env_or("E2E_ADMIN_USER", "admin@example.com"),
            admin_pass: env_or("E2E_ADMIN_PASS", "change-me-now"),
            maildir_path: env_or("E2E_MAILDIR_PATH", "/var/maildir"),
            caps,
            token: Mutex::new(None),
        })
    }

    fn compose(&self, args: &[&str]) -> Result<String, ProviderError> {
        let out = Command::new("docker")
            .arg("compose")
            .args(["-f", &self.compose_file, "-p", &self.project])
            .args(args)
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

    /// Resolve an auth token lazily. Dev-bypass stacks have no login; a failure just yields
    /// `None` and requests go out unauthenticated.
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

    /// Count kumod log lines signalling a hot reload.
    fn reload_count(&self) -> usize {
        self.compose(&["logs", "--no-color", &self.kumod_service])
            .map(|l| l.matches("config change detected").count())
            .unwrap_or(0)
    }

    fn sink_get_messages(&self) -> Result<serde_json::Value, ProviderError> {
        let url = format!("{}/messages", self.sink_url);
        let http = self.http.clone();
        self.rt.block_on(async move {
            http.get(url)
                .send()
                .await
                .map_err(|e| ProviderError::Observation(e.to_string()))?
                .json()
                .await
                .map_err(|e| ProviderError::Observation(e.to_string()))
        })
    }

    /// The most recent sink record whose recipient list contains `recipient`.
    fn sink_record_for(&self, recipient: &str) -> Result<serde_json::Value, ProviderError> {
        let msgs = self.sink_get_messages()?;
        msgs.as_array()
            .and_then(|arr| {
                arr.iter()
                    .rev()
                    .find(|m| {
                        m.get("rcpts")
                            .and_then(|r| r.as_array())
                            .map(|rcpts| rcpts.iter().any(|x| x.as_str() == Some(recipient)))
                            .unwrap_or(false)
                    })
                    .cloned()
            })
            .ok_or_else(|| {
                ProviderError::Observation(format!("no sink record for recipient {recipient}"))
            })
    }

    /// Fetch the sink's recorded webhook POSTs (`GET /webhooks`).
    fn sink_get_webhooks(&self) -> Result<serde_json::Value, ProviderError> {
        let url = format!("{}/webhooks", self.sink_url);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let resp = http
                .get(url)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            resp.json::<serde_json::Value>()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))
        })
    }

    /// Program the sink to fail the next `count` webhook POSTs (`POST /webhook-behavior`).
    fn webhook_fail_first(&self, count: u32) -> Result<(), ProviderError> {
        let url = format!("{}/webhook-behavior", self.sink_url);
        let http = self.http.clone();
        let payload = serde_json::json!({ "fail_first": count });
        self.rt.block_on(async move {
            http.post(url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            Ok::<(), ProviderError>(())
        })
    }

    /// Program the sink to dwell `ms` before accepting each message (0 clears). Drives the
    /// aggregate connection-cap oracle (T037): the dwell keeps egress connections overlapping.
    fn sink_hold(&self, ms: u64) -> Result<(), ProviderError> {
        let url = format!("{}/hold", self.sink_url);
        let http = self.http.clone();
        let payload = serde_json::json!({ "ms": ms });
        self.rt.block_on(async move {
            http.post(url)
                .json(&payload)
                .send()
                .await
                .map_err(|e| ProviderError::Environment(e.to_string()))?;
            Ok::<(), ProviderError>(())
        })
    }

    /// Read the sink's concurrency high-water mark + total deliveries (`GET /stats`).
    fn sink_stats(&self) -> Result<(u32, u32), ProviderError> {
        let url = format!("{}/stats", self.sink_url);
        let http = self.http.clone();
        self.rt.block_on(async move {
            let v: serde_json::Value = http
                .get(url)
                .send()
                .await
                .map_err(|e| ProviderError::Observation(e.to_string()))?
                .json()
                .await
                .map_err(|e| ProviderError::Observation(e.to_string()))?;
            let max = v
                .get("max_concurrent")
                .and_then(|x| x.as_u64())
                .unwrap_or(0) as u32;
            let total = v.get("total").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            Ok((max, total))
        })
    }

    /// Minimal SMTP submission over a plain TCP connection (real traffic to kumod :2525).
    fn smtp_submit(
        &self,
        addr: &str,
        from: &str,
        to: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<(), ProviderError> {
        let expect = |reader: &mut BufReader<TcpStream>,
                      buf: &mut String|
         -> Result<String, ProviderError> {
            buf.clear();
            reader
                .read_line(buf)
                .map_err(|e| ProviderError::Environment(format!("smtp read: {e}")))?;
            Ok(buf.trim_end().to_string())
        };
        let send = |w: &mut TcpStream, s: &str| -> Result<(), ProviderError> {
            w.write_all(s.as_bytes())
                .and_then(|_| w.write_all(b"\r\n"))
                .map_err(|e| ProviderError::Environment(format!("smtp write: {e}")))
        };

        // A multi-line SMTP reply keeps `<code>-...` on every line but the last, which uses
        // `<code> ...`. Draining continuations keeps the dialogue in lock-step — otherwise the
        // client runs N lines behind and sends the DATA body before the real 354, so the server
        // parses the body as commands and silently drops the message.
        let expect_full = |reader: &mut BufReader<TcpStream>,
                           buf: &mut String|
         -> Result<String, ProviderError> {
            loop {
                let l = expect(reader, buf)?;
                // Continuation line: 3 digits then '-'. Final line: 3 digits then ' ' (or short).
                let is_continuation = l.len() >= 4 && l.as_bytes()[3] == b'-';
                if !is_continuation {
                    return Ok(l);
                }
            }
        };

        // Fail loudly on a non-2xx/3xx reply instead of silently returning Ok (a swallowed
        // relay/greylist rejection is why "nothing reached the sink" with no other clue).
        let want = |l: &str, ok: &[u8], step: &str| -> Result<(), ProviderError> {
            if !l.is_empty() && ok.contains(&l.as_bytes()[0]) {
                Ok(())
            } else {
                Err(ProviderError::Environment(format!(
                    "smtp {step} rejected: {l}"
                )))
            }
        };

        // Connect and read the 220 banner, retrying for a bounded window. In a live cluster an
        // apply by another scenario reloads kumod, briefly refusing connections or withholding the
        // banner; retrying keeps injection isolated from those windows (FR-003) instead of failing
        // a test for a neighbor's reload.
        let mut line = String::new();
        let connect_deadline = std::time::Instant::now() + Duration::from_secs(25);
        let (mut reader, mut writer) = loop {
            let attempt = (|| -> Result<(BufReader<TcpStream>, TcpStream), ProviderError> {
                let stream = TcpStream::connect(addr)
                    .map_err(|e| ProviderError::Environment(format!("smtp connect: {e}")))?;
                stream.set_read_timeout(Some(Duration::from_secs(15))).ok();
                let writer = stream
                    .try_clone()
                    .map_err(|e| ProviderError::Environment(e.to_string()))?;
                let mut reader = BufReader::new(stream);
                let banner = expect_full(&mut reader, &mut line)?;
                want(&banner, b"2", "banner")?;
                Ok((reader, writer))
            })();
            match attempt {
                Ok(pair) => break pair,
                Err(e) => {
                    if std::time::Instant::now() >= connect_deadline {
                        return Err(ProviderError::Environment(format!(
                            "smtp listener at {addr} not ready within window (last: {e})"
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        };
        send(&mut writer, "EHLO e2e-behavior.test")?;
        let l = expect_full(&mut reader, &mut line)?; // multi-line 250 capabilities
        want(&l, b"2", "EHLO")?;
        send(&mut writer, &format!("MAIL FROM:<{from}>"))?;
        let l = expect_full(&mut reader, &mut line)?;
        want(&l, b"2", "MAIL FROM")?;
        send(&mut writer, &format!("RCPT TO:<{to}>"))?;
        let l = expect_full(&mut reader, &mut line)?;
        want(&l, b"2", "RCPT TO")?;
        send(&mut writer, "DATA")?;
        let l = expect_full(&mut reader, &mut line)?; // 354 — must arrive before we send the body
        want(&l, b"3", "DATA")?;
        let mut hdrs = format!("From: <{from}>\r\nTo: <{to}>\r\nSubject: e2e\r\n");
        for (k, v) in headers {
            hdrs.push_str(&format!("{k}: {v}\r\n"));
        }
        // kumod rejects bare-LF data (552 must use CRLF), so normalize every newline to CRLF,
        // then dot-stuff, then terminate. Headers are already CRLF.
        let body_crlf = body.replace("\r\n", "\n").replace('\n', "\r\n");
        let data = format!("{hdrs}\r\n{}\r\n.", body_crlf.replace("\r\n.", "\r\n.."));
        send(&mut writer, &data)?;
        let l = expect_full(&mut reader, &mut line)?; // 250 queued
        want(&l, b"2", "end-of-DATA")?;
        send(&mut writer, "QUIT")?;
        let _ = expect_full(&mut reader, &mut line);
        Ok(())
    }
}

impl EnvironmentProvider for ComposeProvider {
    fn capabilities(&self) -> CapabilitySet {
        self.caps.clone()
    }

    fn up(&self) -> Result<Endpoints, ProviderError> {
        // Attach to an already-running stack (E2E_ATTACH=1) instead of (re)creating it, so a
        // long-lived developer stack is never disturbed.
        if std::env::var("E2E_ATTACH").is_err() {
            self.compose(&["up", "-d", "--wait"])?;
        }
        // Fresh sink state for isolation (FR-003).
        let url = format!("{}/reset", self.sink_url);
        let http = self.http.clone();
        let _ = self.rt.block_on(async move { http.post(url).send().await });
        Ok(self.endpoints.clone())
    }

    fn down(&self) -> Result<(), ProviderError> {
        // Only tear down when explicitly asked (E2E_TEARDOWN=1). By default the stack is left
        // running so an attached developer stack survives the test run.
        if std::env::var("E2E_TEARDOWN").is_ok() {
            self.compose(&["down", "-v"])?;
        }
        Ok(())
    }

    fn apply_and_reload(&self, node: usize) -> Result<(), ProviderError> {
        let before = self.reload_count();
        let resp = self.iris_post(node, "/kumo-config/apply", serde_json::json!({}))?;
        // iris reports apply status and whether the reload hook succeeded. A no-op apply
        // (config unchanged) is a valid success and logs no new reload line.
        let status = resp.get("status").and_then(|s| s.as_str()).unwrap_or("");
        let summary = resp.get("summary").and_then(|s| s.as_str()).unwrap_or("");
        if status != "applied" || summary.to_lowercase().contains("error") {
            return Err(ProviderError::Environment(format!(
                "apply did not succeed: status={status:?} summary={summary:?}"
            )));
        }
        // Best-effort: if the content changed, give kumod a moment to log the hot reload.
        for _ in 0..15 {
            if self.reload_count() > before {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    fn restart(&self, _node: usize) -> Result<(), ProviderError> {
        self.compose(&["restart", &self.kumod_service])?;
        Ok(())
    }

    fn reload(&self, _node: usize) -> Result<(), ProviderError> {
        // SIGHUP triggers an in-place policy reload without bouncing the process.
        let before = self.reload_count();
        self.compose(&["kill", "-s", "HUP", &self.kumod_service])?;
        for _ in 0..15 {
            if self.reload_count() > before {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(())
    }

    fn inject(
        &self,
        from: &str,
        to: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<String, ProviderError> {
        self.smtp_submit(&self.endpoints.smtp_inject, from, to, headers, body)?;
        // Correlation handle is the recipient (the sink records messages keyed by rcpts).
        Ok(to.to_string())
    }

    fn inject_at(
        &self,
        node: usize,
        from: &str,
        to: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Result<String, ProviderError> {
        let addr = self.smtp_nodes.get(node).ok_or_else(|| {
            ProviderError::Environment(format!("no SMTP endpoint for node {node}"))
        })?;
        self.smtp_submit(addr, from, to, headers, body)?;
        Ok(to.to_string())
    }

    fn force_failure(&self, f: &FailureInjection) -> Result<(), ProviderError> {
        f.validate().map_err(ProviderError::Environment)?;
        if let Some(cap) = f.required_capability() {
            if !self.caps.contains(cap) {
                return Err(ProviderError::CapabilityAbsent(cap));
            }
        }
        match f {
            FailureInjection::SinkResponse {
                recipient,
                stage,
                code,
                message,
            } => {
                let stage_tok = match stage {
                    Stage::Rcpt => "rcpt",
                    Stage::Data => "data",
                };
                let url = format!("{}/behavior", self.sink_url);
                let http = self.http.clone();
                let payload = serde_json::json!({
                    "recipient": recipient,
                    "stage": stage_tok,
                    "code": code,
                    "message": message,
                });
                self.rt.block_on(async move {
                    http.post(url)
                        .json(&payload)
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
                self.compose(&["stop", "pg"])?;
            }
            FailureInjection::ScannerVerdict {
                action,
                score,
                symbol,
            } => {
                let url = format!("{}/verdict", self.rspamd_ctrl);
                let http = self.http.clone();
                let payload = serde_json::json!({
                    "action": action, "score": score, "symbol": symbol,
                });
                self.rt.block_on(async move {
                    http.post(url)
                        .json(&payload)
                        .send()
                        .await
                        .map_err(|e| ProviderError::Environment(e.to_string()))?;
                    Ok::<(), ProviderError>(())
                })?;
            }
            FailureInjection::WebhookFailFirst { count } => {
                self.webhook_fail_first(*count)?;
            }
            FailureInjection::SinkHold { ms } => {
                self.sink_hold(*ms)?;
            }
        }
        Ok(())
    }

    fn clear_failure(&self, f: &FailureInjection) -> Result<(), ProviderError> {
        match f {
            FailureInjection::WebhookFailFirst { .. } => {
                self.webhook_fail_first(0)?;
            }
            FailureInjection::SinkHold { .. } => {
                self.sink_hold(0)?;
            }
            FailureInjection::SinkResponse { .. } => {
                let url = format!("{}/reset", self.sink_url);
                let http = self.http.clone();
                self.rt.block_on(async move {
                    let _ = http.post(url).send().await;
                    Ok::<(), ProviderError>(())
                })?;
            }
            FailureInjection::ScannerDown => {
                self.compose(&["start", "rspamd"])?;
                std::thread::sleep(Duration::from_secs(2));
            }
            FailureInjection::PostgresDown => {
                self.compose(&["start", "pg"])?;
                std::thread::sleep(Duration::from_secs(2));
            }
            FailureInjection::ScannerVerdict { .. } => {
                let url = format!("{}/reset", self.rspamd_ctrl);
                let http = self.http.clone();
                self.rt.block_on(async move {
                    let _ = http.post(url).send().await;
                    Ok::<(), ProviderError>(())
                })?;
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
            ObserveQuery::LoadedPolicyChecksum { node } => {
                // What kumod actually loaded, per iris's applied-config record (nested in `data`).
                let v = self.iris_get(*node, "/kumo-config/applied")?;
                let checksum = v
                    .get("data")
                    .and_then(|d| d.get("checksum"))
                    .or_else(|| v.get("checksum"))
                    .and_then(|c| c.as_str())
                    .unwrap_or_default()
                    .to_string();
                Ok(Observation::LoadedPolicyChecksum(checksum))
            }
            ObserveQuery::ValkeyKey { key } => {
                let out = self.compose(&["exec", "-T", "valkey", "valkey-cli", "EXISTS", key])?;
                Ok(Observation::ValkeyKey {
                    key: key.clone(),
                    present: out.trim() == "1",
                })
            }
            ObserveQuery::Log { pattern } => {
                let logs = self.compose(&["logs", "--no-color", &self.kumod_service])?;
                Ok(Observation::LogMatch {
                    pattern: pattern.clone(),
                    found: crate::observe::log_contains(&logs, pattern),
                })
            }
            ObserveQuery::Wire { message_id } => {
                let m = self.sink_record_for(message_id)?;
                Ok(Observation::WireRecord {
                    ehlo: m.get("ehlo").and_then(|v| v.as_str()).map(String::from),
                    source_ip: m.get("peer_ip").and_then(|v| v.as_str()).map(String::from),
                    mail_from: m
                        .get("mail_from")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    tls: m.get("tls").and_then(|v| v.as_str()).map(String::from),
                })
            }
            ObserveQuery::Message { message_id } => {
                let m = self.sink_record_for(message_id)?;
                Ok(Observation::Message {
                    data: m
                        .get("data")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string(),
                })
            }
            ObserveQuery::Maildir { message_id } => {
                // Prefer a delivered file whose content carries the message id; else the
                // newest regular file under the maildir base (the scenario uses a fresh
                // route + one message). `stat -c %a` gives the octal mode.
                let base = &self.maildir_path;
                let find = format!(
                    "f=$(grep -rl {id} {base} 2>/dev/null | head -1); \
                     [ -z \"$f\" ] && f=$(find {base} -type f -printf '%T@ %p\\n' 2>/dev/null | sort -nr | head -1 | cut -d' ' -f2-); \
                     [ -z \"$f\" ] && exit 3; \
                     echo \"$f\"; stat -c %a \"$f\"; stat -c %a \"$(dirname \"$f\")\"",
                    id = shell_single_quote(message_id),
                    base = base,
                );
                let out = self.compose(&["exec", "-T", &self.kumod_service, "sh", "-c", &find])?;
                let mut lines = out.lines();
                let path = lines.next().unwrap_or_default().trim().to_string();
                let file_mode = lines
                    .next()
                    .and_then(crate::observe::parse_octal_mode)
                    .unwrap_or(0o777);
                let dir_mode = lines
                    .next()
                    .and_then(crate::observe::parse_octal_mode)
                    .unwrap_or(0o777);
                if path.is_empty() {
                    return Err(ProviderError::Observation(format!(
                        "no maildir file found under {base}"
                    )));
                }
                Ok(Observation::MaildirFile {
                    path,
                    mode: file_mode,
                    dir_mode,
                })
            }
            ObserveQuery::Webhook { message_id, secret } => {
                // Find recorded POSTs whose body carries the token; verify the signature of
                // the last successful (2xx) one against the secret. `attempts` counts every
                // recorded POST for the token (failed + succeeded) — proves retry-on-non-2xx.
                let hooks = self.sink_get_webhooks()?;
                let matching: Vec<&serde_json::Value> = hooks
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|w| {
                                w.get("body")
                                    .and_then(|b| b.as_str())
                                    .map(|b| b.contains(message_id.as_str()))
                                    .unwrap_or(false)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let attempts = matching.len();
                // The last 2xx attempt carries the authoritative headers/body/signature.
                let final_post = matching
                    .iter()
                    .rev()
                    .find(|w| w.get("status").and_then(|s| s.as_u64()) == Some(200))
                    .or_else(|| matching.last())
                    .copied();
                let (signature_valid, body_len, content_type) = match final_post {
                    Some(w) => {
                        let body = w.get("body").and_then(|b| b.as_str()).unwrap_or_default();
                        let headers = w.get("headers");
                        let sig = headers
                            .and_then(|h| h.get("x-iris-signature"))
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        let content_type = headers
                            .and_then(|h| h.get("content-type"))
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_string();
                        let valid = match secret {
                            Some(s) => crate::observe::verify_hmac_sha256(
                                s.as_bytes(),
                                body.as_bytes(),
                                sig,
                            ),
                            None => !sig.is_empty(),
                        };
                        (valid, body.len(), content_type)
                    }
                    None => (false, 0, String::new()),
                };
                Ok(Observation::Webhook {
                    signature_valid,
                    body_len,
                    content_type,
                    attempts,
                })
            }
            ObserveQuery::SinkConcurrency => {
                let (max_concurrent, total) = self.sink_stats()?;
                Ok(Observation::SinkConcurrency {
                    max_concurrent,
                    total,
                })
            }
            other => Err(ProviderError::Observation(format!(
                "observation {other:?} not supported by this stack"
            ))),
        }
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

    fn capture_diagnostics(&self, scenario_id: &str) -> Option<String> {
        let mut bundle = crate::diag::DiagnosticBundle::new(scenario_id);
        // Loaded policy: the exact Lua kumod is running.
        if let Ok(policy) = self.compose(&[
            "exec",
            "-T",
            &self.kumod_service,
            "cat",
            "/policy/iris_generated.lua",
        ]) {
            bundle.with_loaded_policy(policy);
        }
        // Recent kumod log lines.
        if let Ok(log) = self.compose(&["logs", "--no-color", "--tail", "80", &self.kumod_service])
        {
            bundle.with_kumod_log(log);
        }
        // Metrics / config state: iris's applied-config record (checksum + epoch) — the
        // kumod image ships no HTTP client and its :8000 metrics port is container-local, so
        // this applied-config summary stands in as the "which config is live" diagnostic.
        if let Ok(applied) = self.iris_get(0, "/kumo-config/applied") {
            bundle.with_metrics(serde_json::to_string_pretty(&applied).unwrap_or_default());
        }
        Some(bundle.render())
    }

    fn node_exec(&self, node: usize, argv: &[&str]) -> Result<String, ProviderError> {
        // Node index -> iris container (iris-1, iris-2, ...). The mail stack's iris is iris-1.
        let service = format!("iris-{}", node + 1);
        let mut args: Vec<&str> = vec!["exec", "-T", &service];
        args.extend_from_slice(argv);
        self.compose(&args)
    }
}

#[cfg(test)]
mod diag_capture {
    use super::*;
    use crate::provider::EnvironmentProvider;

    /// Capture one real DiagnosticBundle from the live compose stack and write it to
    /// `E2E_DIAG_OUT` (spec 005 T044). Ignored by default — run explicitly against a running
    /// stack: `E2E_DIAG_OUT=<path> cargo test -p e2e-behavior --lib -- --ignored diag_capture`.
    #[test]
    #[ignore = "requires the live compose stack; run explicitly for the T044 sample bundle"]
    fn capture_sample_diagnostic_bundle() {
        let provider =
            ComposeProvider::new(crate::registry::Pass::Standalone).expect("ComposeProvider::new");
        let bundle = provider
            .capture_diagnostics("sample-intentional-failure")
            .expect("compose provider renders a diagnostic bundle");
        assert!(bundle.contains("diagnostic bundle"));
        if let Ok(out) = std::env::var("E2E_DIAG_OUT") {
            std::fs::write(&out, &bundle).expect("write diagnostic bundle");
            eprintln!("wrote diagnostic bundle to {out}");
        } else {
            eprintln!("{bundle}");
        }
    }
}
