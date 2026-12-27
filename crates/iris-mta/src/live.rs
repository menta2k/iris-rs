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
use iris_core::{DomainError, DomainResult, RenderedPolicy};

use crate::{ApplyOutcome, MtaAdapter, MtaCommand, QueueInfo};

/// Timeout for a hook invocation (HTTP POST or shell command).
const HOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// Default base URL of kumod's HTTP admin listener. The generated policy starts
/// it on `127.0.0.1:8000` (`kumo.start_http_listener` — see the policy
/// template), so this is where `/metrics` and the admin API live by default.
const DEFAULT_ADMIN_URL: &str = "http://localhost:8000";

/// Reason recorded on an operator-initiated suspend (kumod requires one).
const SUSPEND_REASON: &str = "suspended via iris";
/// Reason recorded on an operator-initiated bounce (kumod requires one).
const BOUNCE_REASON: &str = "bounced via iris";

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
            http: reqwest::Client::builder()
                .timeout(HOOK_TIMEOUT)
                .build()
                .unwrap_or_default(),
        }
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

    /// Suspend a scheduled queue via `POST /api/admin/suspend/v1`. Refuses a
    /// queue name that carries no matcher (which kumod would apply to every
    /// queue). Returns kumod's suspension id so the operator can see it.
    async fn suspend_queue(&self, name: &str) -> DomainResult<String> {
        let m = crate::admin::parse_queue_match(name);
        if m.is_broad() {
            return Err(DomainError::validation(format!(
                "refusing to suspend from queue selector {name:?}: it matches no specific queue and would suspend all mail"
            )));
        }
        let url = self.admin_endpoint("/api/admin/suspend/v1");
        let body = crate::admin::SuspendRequest::for_queue(&m, SUSPEND_REASON);
        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| DomainError::dependency(format!("suspend POST: {e}")))?;
        let code = resp.status();
        if !code.is_success() {
            return Err(DomainError::dependency(format!(
                "suspend HTTP {}",
                code.as_u16()
            )));
        }
        let id: crate::admin::IdBody = resp
            .json()
            .await
            .map_err(|e| DomainError::dependency(format!("suspend response: {e}")))?;
        tracing::info!(queue = name, id = %id.id, "suspended scheduled queue");
        Ok(format!("suspended {name} (kumod suspension id {})", id.id))
    }

    /// Resume a scheduled queue by cancelling every suspension that targets it:
    /// list suspensions (`GET`), select the matching ones, and `DELETE` each by
    /// id. A 404 on delete (already expired) counts as resumed.
    async fn resume_queue(&self, name: &str) -> DomainResult<String> {
        let m = crate::admin::parse_queue_match(name);
        let url = self.admin_endpoint("/api/admin/suspend/v1");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| DomainError::dependency(format!("suspend list GET: {e}")))?;
        let code = resp.status();
        if !code.is_success() {
            return Err(DomainError::dependency(format!(
                "suspend list HTTP {}",
                code.as_u16()
            )));
        }
        let value: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DomainError::dependency(format!("suspend list response: {e}")))?;
        let ids: Vec<String> = crate::admin::extract_suspend_entries(value)
            .into_iter()
            .filter(|e| e.matches(&m))
            .map(|e| e.id)
            .collect();
        if ids.is_empty() {
            return Ok(format!("no active suspension found for {name}"));
        }
        let mut cancelled = 0usize;
        for id in &ids {
            let del = self
                .http
                .delete(&url)
                .json(&crate::admin::IdBody { id: id.clone() })
                .send()
                .await
                .map_err(|e| DomainError::dependency(format!("resume DELETE: {e}")))?;
            let st = del.status();
            if st.is_success() || st.as_u16() == 404 {
                cancelled += 1; // 404 = suspension already gone, so effectively resumed
            } else {
                return Err(DomainError::dependency(format!(
                    "resume HTTP {}",
                    st.as_u16()
                )));
            }
        }
        tracing::info!(queue = name, cancelled, "resumed scheduled queue");
        Ok(format!(
            "resumed {name} (cancelled {cancelled} suspension(s))"
        ))
    }

    /// Bounce a scheduled queue via `POST /api/admin/bounce/v1`. Refuses an
    /// empty selector (which would bounce all mail). kumod bounces
    /// asynchronously, so the returned id — not a count — is the receipt.
    async fn bounce_queue(&self, name: &str) -> DomainResult<String> {
        let m = crate::admin::parse_queue_match(name);
        if m.is_broad() {
            return Err(DomainError::validation(format!(
                "refusing to bounce from queue selector {name:?}: it matches no specific queue and would bounce all mail"
            )));
        }
        let url = self.admin_endpoint("/api/admin/bounce/v1");
        let body = crate::admin::BounceRequest::for_queue(&m, BOUNCE_REASON);
        let resp = self
            .http
            .post(&url)
            .json(&body)
            .send()
            .await
            .map_err(|e| DomainError::dependency(format!("bounce POST: {e}")))?;
        let code = resp.status();
        if !code.is_success() {
            return Err(DomainError::dependency(format!(
                "bounce HTTP {}",
                code.as_u16()
            )));
        }
        let id: crate::admin::IdBody = resp
            .json()
            .await
            .map_err(|e| DomainError::dependency(format!("bounce response: {e}")))?;
        tracing::info!(queue = name, id = %id.id, "bounced scheduled queue");
        Ok(format!(
            "bounce requested for {name} (kumod bounce id {}); bounces run asynchronously",
            id.id
        ))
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
        let has_restart_hook = self.restart.is_configured();
        let manual_restart_required = restart && !has_restart_hook;
        let effective_restart = restart && has_restart_hook;

        let summary = if effective_restart {
            let out = self.run_hook(&self.restart, "restart").await?;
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
        let url = format!("{}/metrics", self.admin_url.trim_end_matches('/'));
        let resp = self
            .http
            .get(&url)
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
        let body = resp
            .text()
            .await
            .map_err(|e| DomainError::dependency(format!("kumod metrics body: {e}")))?;
        Ok(crate::metrics::parse_scheduled_queues(&body))
    }

    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        match command {
            MtaCommand::ReloadService => self.control(&self.reload, "reload").await,
            MtaCommand::RestartService => self.control(&self.restart, "restart").await,
            MtaCommand::SuspendQueue(name) => self.suspend_queue(&name).await,
            MtaCommand::ResumeQueue(name) => self.resume_queue(&name).await,
            MtaCommand::BounceQueue(name) => self.bounce_queue(&name).await,
        }
    }
}

/// `<path>.iris-tmp` sibling for atomic installs (same directory ⇒ rename is atomic).
fn tmp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".iris-tmp");
    path.with_file_name(name)
}
