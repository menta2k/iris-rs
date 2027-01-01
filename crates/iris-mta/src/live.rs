//! `LiveKumoMta` — the live `kumod` adapter. Writes the generated policy to a
//! file `kumod` loads, then reloads or restarts it per the caller's decision
//! (derived from the init-block checksum diff — see `iris-policy`).
//!
//! Reload vs restart is actuated through operator-configured hooks:
//! - a **reload** writes the policy file (which `kumod`'s config monitor can
//!   pick up on its own) and, if configured, pokes a reload hook;
//! - a **restart** additionally runs the restart hook, because init-block
//!   changes (listeners, spools, the HTTP listener) need a full `kumod` restart.
//!
//! A hook is either an HTTP URL (POSTed) or a shell command (`sh -c`). Hooks are
//! operator configuration (not user input); the command form runs under a shell
//! by design so operators can use pipes/redirects, exactly like the Go original.

use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use iris_core::node_services::{MtaState, PolicyUse};
use iris_core::{DomainError, DomainResult, RenderedPolicy};
use reqwest::{Method, StatusCode};
use serde::Serialize;
use tokio::io::AsyncReadExt;

use crate::admin::{
    encode, ActiveSuspension, IdBody, InspectReply, QueueSample, RebindRequest, SuspendEntry,
    TimedRequest,
};
use crate::{inspect, ApplyOutcome, MtaAdapter, MtaCommand, QueueInfo};

/// Timeout for a hook invocation (HTTP POST or shell command).
const HOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// KumoMTA may take 5 minutes to stop (`TimeoutStopSec` of its service).
const RESTART_TIMEOUT: Duration = Duration::from_secs(330);

/// Default base URL of kumod's HTTP admin listener. The generated policy starts
/// it on `127.0.0.1:8000` (`kumo.start_http_listener` — see the policy
/// template), so this is where `/metrics` and the admin API live by default.
const DEFAULT_ADMIN_URL: &str = "http://localhost:8000";

const LIVENESS: &str = "/api/check-liveness/v1";
const ADMIN_TIMEOUT: Duration = Duration::from_secs(5);
const RELOAD: &str = "/api/admin/bump-config-epoch";
const SUSPEND: &str = "/api/admin/suspend/v1";
const BOUNCE: &str = "/api/admin/bounce/v1";
const REBIND: &str = "/api/admin/rebind/v1";
const INSPECT: &str = "/api/admin/inspect-sched-q/v1";

/// A single reload/restart hook: prefer the URL when set, else the shell command.
#[derive(Debug, Clone, Default)]
pub struct Hook {
    pub url: String,
    pub command: String,
}

impl Hook {
    #[must_use]
    pub fn is_configured(&self) -> bool {
        !self.url.trim().is_empty() || !self.command.trim().is_empty()
    }
}

/// Live `kumod` adapter driving a real MTA via a policy file + reload/restart hooks.
#[derive(Debug)]
pub struct LiveKumoMta {
    config_path: PathBuf,
    admin_url: String,
    reload: Hook,
    restart: Hook,
    /// Where `iris kumomta install` lets Iris restart KumoMTA.
    restart_socket: PathBuf,
    /// Files with variables that KumoMTA reads when it starts.
    secret_files: Vec<String>,
    http: reqwest::Client,
}

impl LiveKumoMta {
    /// Build the adapter. `config_path` is where the policy is written (a path
    /// `kumod` loads); the hooks are the operator's reload/restart triggers.
    /// The admin URL defaults to [`DEFAULT_ADMIN_URL`]; override it with
    /// [`LiveKumoMta::with_admin_url`].
    #[must_use]
    pub fn new(config_path: impl Into<PathBuf>, reload: Hook, restart: Hook) -> Self {
        Self {
            config_path: config_path.into(),
            admin_url: DEFAULT_ADMIN_URL.to_string(),
            reload,
            restart,
            restart_socket: PathBuf::new(),
            secret_files: vec![],
            http: reqwest::Client::builder()
                .timeout(HOOK_TIMEOUT)
                .build()
                .unwrap_or_default(),
        }
    }

    /// If something listens there, a connection restarts KumoMTA, and the answer is `ok`.
    #[must_use]
    pub fn with_restart_socket(mut self, path: impl Into<PathBuf>) -> Self {
        self.restart_socket = path.into();
        self
    }

    /// KumoMTA is restarted if one of them changed since it started.
    #[must_use]
    pub fn with_secret_files(mut self, files: Vec<String>) -> Self {
        self.secret_files = files;
        self
    }

    /// Point the adapter at kumod's HTTP admin listener (where `/metrics` and
    /// the admin API live). A blank URL keeps the default, so an unset config
    /// value is harmless.
    #[must_use]
    pub fn with_admin_url(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        if !url.trim().is_empty() {
            self.admin_url = url.trim().to_string();
        }
        self
    }

    /// Atomically write the policy: write a sibling temp file then rename over
    /// the target, so `kumod` never observes a half-written file.
    async fn write_policy(&self, content: &str) -> DomainResult<()> {
        if let Some(parent) = self.config_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| DomainError::dependency(format!("create policy dir: {e}")))?;
            }
        }
        let tmp = tmp_sibling(&self.config_path);
        tokio::fs::write(&tmp, content)
            .await
            .map_err(|e| DomainError::dependency(format!("write policy: {e}")))?;
        tokio::fs::rename(&tmp, &self.config_path)
            .await
            .map_err(|e| DomainError::dependency(format!("install policy: {e}")))?;
        Ok(())
    }

    /// Run a hook (HTTP POST or shell command). Returns a short status summary.
    async fn run_hook(&self, hook: &Hook, what: &str) -> DomainResult<String> {
        if !hook.url.trim().is_empty() {
            let resp = self
                .http
                .post(hook.url.trim())
                .send()
                .await
                .map_err(|e| DomainError::dependency(format!("{what} hook POST: {e}")))?;
            let code = resp.status();
            if code.is_success() {
                Ok(format!("{what} hook HTTP {}", code.as_u16()))
            } else {
                Err(DomainError::dependency(format!(
                    "{what} hook HTTP {}",
                    code.as_u16()
                )))
            }
        } else if !hook.command.trim().is_empty() {
            let out = tokio::process::Command::new("sh")
                .arg("-c")
                .arg(hook.command.trim())
                .output()
                .await
                .map_err(|e| DomainError::dependency(format!("{what} hook spawn: {e}")))?;
            if out.status.success() {
                Ok(format!("{what} hook ok"))
            } else {
                Err(DomainError::dependency(format!(
                    "{what} hook exited {}: {}",
                    out.status.code().unwrap_or(-1),
                    String::from_utf8_lossy(&out.stderr).trim()
                )))
            }
        } else {
            Ok(format!("{what}: no hook configured"))
        }
    }

    fn can_restart(&self) -> bool {
        self.restart.is_configured() || self.restart_socket.exists()
    }

    /// The URL of the operator comes first, then what `iris kumomta install` has set up. A
    /// command is last: Iris usually lacks the right to call `systemctl`.
    async fn run_restart(&self) -> DomainResult<String> {
        if self.restart.url.trim().is_empty() && self.restart_socket.exists() {
            return restart_through(&self.restart_socket).await;
        }
        self.run_hook(&self.restart, "restart").await
    }

    /// Run a hook because an operator asked for it, so that a missing one is an
    /// error (spec 010 FR-003).
    async fn control(&self, hook: &Hook, what: &str) -> DomainResult<String> {
        if !hook.is_configured() {
            return Err(DomainError::conflict(format!(
                "no {what} hook is configured: set kumomta.{what}_url or kumomta.{what}_command"
            )));
        }
        self.run_hook(hook, what).await
    }

    /// Build a full admin-API URL from the configured base and a path.
    fn admin_endpoint(&self, path: &str) -> String {
        format!("{}{}", self.admin_url.trim_end_matches('/'), path)
    }

    /// Call the administration interface. `None` for 404.
    async fn admin(
        &self,
        method: Method,
        path: &str,
        body: Option<&impl Serialize>,
    ) -> DomainResult<Option<reqwest::Response>> {
        let what = path.split('?').next().unwrap_or(path);
        let request = self
            .http
            .request(method, self.admin_endpoint(path))
            .timeout(ADMIN_TIMEOUT);
        let request = match body {
            Some(body) => request.json(body),
            None => request,
        };
        let response = request
            .send()
            .await
            .map_err(|e| DomainError::dependency(format!("KumoMTA {what}: {}", e.without_url())))?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            let text: String = text.trim().chars().take(200).collect();
            return Err(DomainError::dependency(format!(
                "KumoMTA {what}: HTTP {} {text}",
                status.as_u16()
            )));
        }
        Ok(Some(response))
    }

    async fn metrics(&self) -> DomainResult<String> {
        let url = format!("{}/metrics", self.admin_url.trim_end_matches('/'));
        let resp = self
            .http
            .get(&url)
            .timeout(ADMIN_TIMEOUT)
            .send()
            .await
            .map_err(|e| DomainError::dependency(format!("kumod metrics GET: {e}")))?;
        let code = resp.status();
        if !code.is_success() {
            return Err(DomainError::dependency(format!(
                "kumod metrics HTTP {}",
                code.as_u16()
            )));
        }
        resp.text()
            .await
            .map_err(|e| DomainError::dependency(format!("kumod metrics body: {e}")))
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> DomainResult<()> {
        self.admin(Method::POST, path, Some(body))
            .await?
            .map(|_| ())
            .ok_or_else(|| DomainError::dependency(format!("KumoMTA {path}: HTTP 404")))
    }

    async fn cancel(&self, id: &str) -> DomainResult<()> {
        // 404: it is over already.
        self.admin(Method::DELETE, SUSPEND, Some(&IdBody { id }))
            .await
            .map(|_| ())
    }

    async fn resume_queue(&self, queue: &str) -> DomainResult<String> {
        let active = self.suspensions().await?;
        let (exact, others): (Vec<_>, Vec<_>) = active.iter().partition(|s| s.is_for(queue));
        for suspension in &exact {
            self.cancel(&suspension.id).await?;
        }
        if let Some(wider) = others.iter().find(|s| s.covers(queue)) {
            return Err(DomainError::conflict(format!(
                "a suspension made outside Iris, for more than this queue, still holds it; to \
                 end it, run on this node: kcli suspend-cancel --id {}",
                wider.id
            )));
        }
        Ok(if exact.is_empty() {
            "is not suspended".into()
        } else {
            "resumed".into()
        })
    }
}

#[async_trait]
impl MtaAdapter for LiveKumoMta {
    async fn apply_config(
        &self,
        rendered: &RenderedPolicy,
        restart: bool,
    ) -> DomainResult<ApplyOutcome> {
        self.write_policy(&rendered.content).await?;
        let has_restart_hook = self.can_restart();
        let manual_restart_required = restart && !has_restart_hook;
        let effective_restart = restart && has_restart_hook;

        let summary = if effective_restart {
            let out = self.run_restart().await?;
            format!("wrote {} and restarted ({out})", self.config_path.display())
        } else {
            // A reload: the file write is the reload (kumod's config monitor), plus
            // an optional reload hook. If a restart was needed but unhooked, we
            // still reload and flag that a manual restart is required (FR-021).
            let out = self.run_hook(&self.reload, "reload").await?;
            if manual_restart_required {
                format!(
                    "wrote {} and reloaded ({out}); restart required but no restart hook — manual restart needed",
                    self.config_path.display()
                )
            } else {
                format!("wrote {} and reloaded ({out})", self.config_path.display())
            }
        };

        tracing::info!(
            checksum = %rendered.checksum,
            restart = effective_restart,
            manual_restart_required,
            "live kumod apply"
        );
        Ok(ApplyOutcome {
            applied_path: self.config_path.display().to_string(),
            restarted: effective_restart,
            manual_restart_required,
            summary,
        })
    }

    /// List kumod's scheduled queues (one per route/tenant) by scraping its
    /// Prometheus `/metrics` endpoint. Each `scheduled_count{queue="…"}` sample
    /// becomes a [`QueueInfo`], so routes that assign distinct tenants/egress
    /// pools show up as distinct queues with their own backlog. Errors surface
    /// as a dependency failure rather than a silently empty list (so an
    /// unreachable kumod is visible, not mistaken for "no queued mail").
    async fn list_queues(&self) -> DomainResult<Vec<QueueInfo>> {
        Ok(crate::metrics::parse_scheduled_queues(
            &self.metrics().await?,
        ))
    }

    async fn message_count(&self) -> DomainResult<u64> {
        crate::metrics::parse_message_count(&self.metrics().await?)
            .ok_or_else(|| DomainError::dependency("kumod metrics: no message_count"))
    }

    /// KumoMTA also answers this with an error if its policy cannot be loaded.
    async fn check(&self) -> DomainResult<()> {
        self.admin(Method::GET, LIVENESS, None::<&()>)
            .await?
            .map(|_| ())
            .ok_or_else(|| DomainError::dependency(format!("KumoMTA {LIVENESS}: HTTP 404")))
    }

    fn needs_restart(&self) -> bool {
        if !self.config_path.exists() {
            return true;
        }
        let process = inspect::running(Path::new("/proc"), &inspect::owners());
        let started = process.and_then(|p| p.started);
        started.is_some_and(|s| inspect::outdated(s, &self.secret_files))
    }

    async fn state(&self) -> MtaState {
        let config_path = self.config_path.display().to_string();
        let process = inspect::running(Path::new("/proc"), &inspect::owners());
        let loads = process.as_ref().map(|p| inspect::policy_of(&p.args));
        MtaState {
            stub: false,
            installed: process.is_some() || Path::new(inspect::KUMOD).exists(),
            running: process.is_some(),
            problem: self.check().await.err().map(|e| e.message),
            policy: loads
                .as_deref()
                .map_or(PolicyUse::Unknown, |l| inspect::uses(l, &config_path)),
            loads,
            config_present: self.config_path.exists(),
            write_problem: inspect::write_problem(&config_path),
            restart: inspect::restart_way(
                &self.restart.url,
                &self.restart.command,
                self.restart_socket.exists(),
                rustix::process::geteuid().is_root(),
            ),
            config_path,
        }
    }

    async fn inspect_queue(&self, queue: &str, limit: u32) -> DomainResult<Option<QueueSample>> {
        let path = format!("{INSPECT}?queue_name={}&limit={limit}", encode(queue));
        let Some(reply) = self.admin(Method::GET, &path, None::<&()>).await? else {
            return Ok(None);
        };
        let reply: InspectReply = reply
            .json()
            .await
            .map_err(|e| DomainError::dependency(format!("KumoMTA {INSPECT}: {e}")))?;
        Ok(Some(reply.into()))
    }

    async fn suspensions(&self) -> DomainResult<Vec<ActiveSuspension>> {
        let Some(reply) = self.admin(Method::GET, SUSPEND, None::<&()>).await? else {
            return Ok(vec![]);
        };
        let entries: Vec<SuspendEntry> = reply
            .json()
            .await
            .map_err(|e| DomainError::dependency(format!("KumoMTA {SUSPEND}: {e}")))?;
        Ok(entries.into_iter().map(Into::into).collect())
    }

    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        match command {
            MtaCommand::ReloadService if !self.reload.is_configured() => self
                .admin(Method::POST, RELOAD, None::<&()>)
                .await?
                .map(|_| "KumoMTA reads its configuration again".into())
                .ok_or_else(|| DomainError::dependency(format!("KumoMTA {RELOAD}: HTTP 404"))),
            MtaCommand::ReloadService => self.run_hook(&self.reload, "reload").await,
            MtaCommand::RestartService if self.can_restart() => self.run_restart().await,
            MtaCommand::RestartService => self.control(&self.restart, "restart").await,
            MtaCommand::SuspendQueue { queue, id, secs } => {
                let body = TimedRequest::suspend(&queue, id, secs)?;
                self.post(SUSPEND, &body).await.map(|()| "suspended".into())
            }
            MtaCommand::CancelSuspension(id) => self.cancel(&id).await.map(|()| "cancelled".into()),
            MtaCommand::ResumeQueue(queue) => self.resume_queue(&queue).await,
            MtaCommand::BounceQueue(queue) => {
                let body = TimedRequest::bounce(&queue)?;
                self.post(BOUNCE, &body)
                    .await
                    .map(|()| "waiting messages are being bounced".into())
            }
            MtaCommand::RetryQueue(queue) => {
                let body = RebindRequest::retry(&queue)?;
                self.post(REBIND, &body)
                    .await
                    .map(|()| "waiting messages are being retried".into())
            }
            MtaCommand::MoveQueue(order) => {
                let body = RebindRequest::move_to(&order)?;
                self.post(REBIND, &body)
                    .await
                    .map(|()| "waiting messages are being moved".into())
            }
        }
    }
}

async fn restart_through(socket: &Path) -> DomainResult<String> {
    let failed = |e: String| DomainError::dependency(format!("restart of KumoMTA: {e}"));
    let ask = async {
        let mut answer = String::new();
        let mut stream = tokio::net::UnixStream::connect(socket).await?;
        stream.read_to_string(&mut answer).await?;
        Ok::<_, std::io::Error>(answer)
    };
    let answer = tokio::time::timeout(RESTART_TIMEOUT, ask)
        .await
        .map_err(|_| failed("no answer".into()))?
        .map_err(|e| failed(format!("{}: {e}", socket.display())))?;
    match answer.trim() {
        "ok" => Ok("restart ok".into()),
        "" => Err(failed("another restart is running; try again".into())),
        problem => Err(failed(problem.into())),
    }
}

/// `<path>.iris-tmp` sibling for atomic installs (same directory ⇒ rename is atomic).
fn tmp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".iris-tmp");
    path.with_file_name(name)
}
