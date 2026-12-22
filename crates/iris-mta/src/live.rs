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

use crate::{ApplyOutcome, MtaAdapter, MtaCommand};

/// Timeout for a hook invocation (HTTP POST or shell command).
const HOOK_TIMEOUT: Duration = Duration::from_secs(30);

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
    reload: Hook,
    restart: Hook,
    http: reqwest::Client,
}

impl LiveKumoMta {
    /// Build the adapter. `config_path` is where the policy is written (a path
    /// `kumod` loads); the hooks are the operator's reload/restart triggers.
    #[must_use]
    pub fn new(config_path: impl Into<PathBuf>, reload: Hook, restart: Hook) -> Self {
        Self {
            config_path: config_path.into(),
            reload,
            restart,
            http: reqwest::Client::builder()
                .timeout(HOOK_TIMEOUT)
                .build()
                .unwrap_or_default(),
        }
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

    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        match command {
            MtaCommand::RestartService => self.run_hook(&self.restart, "restart").await,
            // Live queue control (suspend/resume/bounce) is not driven by this
            // adapter yet; the mail-routing path only needs apply + restart.
            other => Err(DomainError::dependency(format!(
                "live kumod adapter does not implement {other:?} yet"
            ))),
        }
    }
}

/// `<path>.iris-tmp` sibling for atomic installs (same directory ⇒ rename is atomic).
fn tmp_sibling(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".iris-tmp");
    path.with_file_name(name)
}
