//! Policy preview + apply pipeline (spec FR-019…FR-022). Apply is lint-gated
//! (an invalid policy is NEVER written), chooses reload vs restart by comparing
//! the init-block checksum against the last applied one, writes via the
//! `MtaAdapter`, records `config_state`, and audits the outcome.

use std::sync::Arc;

use iris_core::repo::NewAuditEntry;
use iris_core::{
    AuditRepository, ConfigStateRepository, DkimRepository, DomainError, DomainResult,
    InboundRepository, OutboundRepository, RenderedPolicy, ResolvedGlobalSettings,
    TlsPolicyRepository,
};
use iris_mta::{ApplyOutcome, MtaAdapter};

use crate::render::render;
use crate::snapshot::assemble;

/// Status of the applied policy relative to the current desired state.
#[derive(Debug, Clone)]
pub struct PolicyStatus {
    pub applied_checksum: String,
    pub current_checksum: String,
    pub drift: bool,
    pub restart_required: bool,
    pub valid: bool,
}

/// Composed policy service.
#[derive(Clone)]
pub struct PolicyService {
    outbound: Arc<dyn OutboundRepository>,
    state: Arc<dyn ConfigStateRepository>,
    audit: Arc<dyn AuditRepository>,
    mta: Arc<dyn MtaAdapter>,
    dkim: Option<Arc<dyn DkimRepository>>,
    tls: Option<Arc<dyn TlsPolicyRepository>>,
    inbound: Option<Arc<dyn InboundRepository>>,
    log_hook_url: String,
    rspamd_url: String,
}

impl std::fmt::Debug for PolicyService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolicyService").finish_non_exhaustive()
    }
}

impl PolicyService {
    #[must_use]
    pub fn new(
        outbound: Arc<dyn OutboundRepository>,
        state: Arc<dyn ConfigStateRepository>,
        audit: Arc<dyn AuditRepository>,
        mta: Arc<dyn MtaAdapter>,
    ) -> Self {
        Self {
            outbound,
            state,
            audit,
            mta,
            dkim: None,
            tls: None,
            inbound: None,
            log_hook_url: String::new(),
            rspamd_url: String::new(),
        }
    }

    /// Configure the kumod log-hook endpoint so the generated policy ships log
    /// records to iris's ingest pipeline. Builder-style, immutable.
    #[must_use]
    pub fn with_log_hook_url(mut self, url: impl Into<String>) -> Self {
        self.log_hook_url = url.into();
        self
    }

    /// Configure the rspamd scanner base URL the generated policy calls for
    /// inbound spam scanning. Builder-style, immutable.
    #[must_use]
    pub fn with_rspamd_url(mut self, url: impl Into<String>) -> Self {
        self.rspamd_url = url.into();
        self
    }

    /// Attach deliverability repositories so DKIM signing + TLS policy render
    /// into the policy (US4). Builder-style, immutable.
    #[must_use]
    pub fn with_deliverability(
        mut self,
        dkim: Arc<dyn DkimRepository>,
        tls: Arc<dyn TlsPolicyRepository>,
    ) -> Self {
        self.dkim = Some(dkim);
        self.tls = Some(tls);
        self
    }

    /// Attach the inbound-route repository so inbound dispatch + rspamd scanning
    /// render into the policy (US5). Builder-style, immutable.
    #[must_use]
    pub fn with_inbound(mut self, inbound: Arc<dyn InboundRepository>) -> Self {
        self.inbound = Some(inbound);
        self
    }

    fn global(&self) -> ResolvedGlobalSettings {
        // US7 resolves bounce_domain from the DB; defaults for now. The log-hook
        // URL is injected from runtime config at construction.
        ResolvedGlobalSettings {
            log_hook_url: self.log_hook_url.clone(),
            rspamd_url: self.rspamd_url.clone(),
            ..ResolvedGlobalSettings::default()
        }
    }

    /// Render the current desired state (preview). Does not touch the MTA.
    pub async fn preview(&self) -> DomainResult<RenderedPolicy> {
        let snapshot = assemble(
            self.outbound.as_ref(),
            self.dkim.as_deref(),
            self.tls.as_deref(),
            self.inbound.as_deref(),
            self.global(),
        )
        .await?;
        render(&snapshot)
    }

    /// Apply the current desired state. Rejects an invalid policy with a
    /// `Conflict` (409) and never writes it.
    pub async fn apply(&self, actor_email: &str) -> DomainResult<ApplyOutcome> {
        let rendered = self.preview().await?;
        if !rendered.is_valid() {
            self.audit_apply(actor_email, false, &rendered, "lint failed")
                .await;
            return Err(DomainError::conflict(format!(
                "policy failed lint; not applied ({} issue(s))",
                rendered.lint_issues.len()
            )));
        }

        let applied = self.state.get().await?;
        let restart =
            applied.init_checksum.is_empty() || applied.init_checksum != rendered.init_checksum;

        let outcome = self.mta.apply_config(&rendered, restart).await?;

        self.state
            .set(
                &rendered.content,
                &rendered.checksum,
                &rendered.init_checksum,
                actor_email,
            )
            .await?;
        self.audit_apply(actor_email, true, &rendered, &outcome.summary)
            .await;
        Ok(outcome)
    }

    /// The last applied policy content + checksums.
    pub async fn applied(&self) -> DomainResult<iris_core::AppliedConfig> {
        self.state.get().await
    }

    /// Drift + restart-required status comparing applied vs current desired.
    pub async fn status(&self) -> DomainResult<PolicyStatus> {
        let applied = self.state.get().await?;
        let rendered = self.preview().await?;
        let drift = applied.checksum != rendered.checksum;
        let restart_required = applied.init_checksum != rendered.init_checksum;
        let valid = rendered.is_valid();
        Ok(PolicyStatus {
            drift,
            restart_required,
            applied_checksum: applied.checksum,
            current_checksum: rendered.checksum,
            valid,
        })
    }

    async fn audit_apply(&self, actor: &str, success: bool, r: &RenderedPolicy, summary: &str) {
        let entry = NewAuditEntry {
            actor_user_id: None,
            actor_email: Some(actor.to_string()),
            action: "kumo_config.apply".into(),
            target_type: Some("config".into()),
            target_id: None,
            success,
            detail: serde_json::json!({
                "checksum": r.checksum,
                "init_checksum": r.init_checksum,
                "summary": summary,
            }),
            request_id: None,
        };
        if let Err(e) = self.audit.record(entry).await {
            tracing::error!("audit write failed: {e}");
        }
    }
}
