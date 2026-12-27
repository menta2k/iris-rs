//! Policy preview + apply pipeline (spec FR-019…FR-022). Apply is lint-gated
//! (an invalid policy is NEVER written), chooses reload vs restart by comparing
//! the init-block checksum against the last applied one, writes via the
//! `MtaAdapter`, records `config_state`, and audits the outcome.

use std::sync::Arc;

use iris_core::repo::NewAuditEntry;
use iris_core::{
    is_valid_domain, AuditRepository, ConfigStateRepository, DkimRepository, DomainError,
    DomainResult, GlobalSettingsRepository, InboundRepository, InjectionRepository,
    OutboundRepository, RenderedPolicy, ResolvedGlobalSettings, TlsPolicyRepository, VerpSettings,
};
use iris_mta::{ApplyOutcome, MtaAdapter};

use crate::checksum::publish_checksum;
use crate::render::render;
use crate::snapshot::assemble;

/// Result of publishing the shared desired state (spec 003).
#[derive(Debug, Clone)]
pub struct PublishOutcome {
    pub epoch: i64,
    pub checksum: String,
    pub policy_format: u32,
}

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
    injection: Option<Arc<dyn InjectionRepository>>,
    settings: Option<Arc<dyn GlobalSettingsRepository>>,
    log_hook_url: String,
    rspamd_url: String,
    suppression_redis_url: String,
    suppression_redis_cluster: bool,
    verp: VerpSettings,
    cluster_throttles: bool,
    pinned_pools: Vec<String>,
    path_tuning: iris_core::EgressPathTuning,
    shaping: iris_core::ShapingSettings,
    scan_enrichment: iris_core::ScanEnrichment,
    log_transport: iris_core::LogTransport,
    /// Secret materializers run inline before the single-node install (standalone
    /// mode). In cluster mode the apply path publishes instead and the reconcile
    /// worker materializes per node, so these stay empty there.
    materializers: Vec<Arc<dyn iris_core::SecretMaterializer>>,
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
            injection: None,
            settings: None,
            log_hook_url: String::new(),
            rspamd_url: String::new(),
            suppression_redis_url: String::new(),
            suppression_redis_cluster: false,
            verp: VerpSettings::default(),
            cluster_throttles: false,
            pinned_pools: Vec::new(),
            path_tuning: iris_core::EgressPathTuning::default(),
            shaping: iris_core::ShapingSettings::default(),
            scan_enrichment: iris_core::ScanEnrichment::default(),
            log_transport: iris_core::LogTransport::default(),
            materializers: Vec::new(),
        }
    }

    /// Attach a secret materializer run inline before the single-node install
    /// (spec 005 standalone-materialization fix). Secrets the desired-state snapshot
    /// references (DKIM keys, webhook signing secrets) are written to node-local
    /// `0600` files before the policy that names them is installed, so a standalone
    /// deployment honors DKIM/webhook config the same way a cluster node does. In
    /// cluster mode the reconcile worker owns materialization, so this is left unset.
    /// Builder-style; may be called more than once (runs in attach order).
    #[must_use]
    pub fn with_materializer(
        mut self,
        materializer: Arc<dyn iris_core::SecretMaterializer>,
    ) -> Self {
        self.materializers.push(materializer);
        self
    }

    /// Select the mail-event log transport (spec 004 US3). Default
    /// [`LogTransport::Http`] keeps the existing HTTP log hook. Builder-style.
    #[must_use]
    pub fn with_log_transport(mut self, transport: iris_core::LogTransport) -> Self {
        self.log_transport = transport;
        self
    }

    /// Configure mass-mailing throughput tuning (spec 004 US2): cluster-wide
    /// Redis throttles (SC-003), egress pools pinned per message (SC-004), and
    /// egress-path timeouts / connection limits (SC-005). All-default leaves the
    /// policy byte-identical. Builder-style, immutable.
    #[must_use]
    pub fn with_egress_tuning(
        mut self,
        cluster_throttles: bool,
        pinned_pools: Vec<String>,
        path_tuning: iris_core::EgressPathTuning,
        shaping: iris_core::ShapingSettings,
    ) -> Self {
        self.cluster_throttles = cluster_throttles;
        self.pinned_pools = pinned_pools;
        self.path_tuning = path_tuning;
        self.shaping = shaping;
        self
    }

    /// Configure outbound VERP return-path rewrite + bounce capture (spec 004
    /// US1). A disabled [`VerpSettings`] (the default) leaves the VERP block out
    /// of the policy entirely. Builder-style, immutable.
    #[must_use]
    pub fn with_verp(mut self, verp: VerpSettings) -> Self {
        self.verp = verp;
        self
    }

    /// Configure the Valkey/Redis the generated policy reads the suppression
    /// list from, so suppressed recipients are rejected at SMTP time. Must be
    /// the same store iris's `SuppressionCache` writes to. An empty URL leaves
    /// the suppression gate out of the policy. Builder-style, immutable.
    #[must_use]
    pub fn with_suppression_redis(mut self, url: impl Into<String>, cluster: bool) -> Self {
        self.suppression_redis_url = url.into();
        self.suppression_redis_cluster = cluster;
        self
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

    /// Spec 004 US5: rspamd scan enrichment (verdict headers + result stream).
    #[must_use]
    pub fn with_scan_enrichment(mut self, enrichment: iris_core::ScanEnrichment) -> Self {
        self.scan_enrichment = enrichment;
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

    /// Provide the injection-credential repository so a require-auth listener can
    /// enumerate the usernames kumod should accept over SMTP AUTH (FR-006).
    #[must_use]
    pub fn with_injection(mut self, injection: Arc<dyn InjectionRepository>) -> Self {
        self.injection = Some(injection);
        self
    }

    /// Provide the saved global settings, whose bounce domain replaces the
    /// configured default one (spec 009 FR-011).
    #[must_use]
    pub fn with_global_settings(mut self, settings: Arc<dyn GlobalSettingsRepository>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// The VERP settings with the saved bounce domain. An empty one keeps the
    /// configured value, and without VERP nothing is rendered either way.
    async fn verp(&self) -> DomainResult<VerpSettings> {
        let mut verp = self.verp.clone();
        if let (true, Some(settings)) = (verp.enabled, &self.settings) {
            let saved = settings.get().await?.bounce_domain.trim().to_lowercase();
            // Earlier versions stored this setting unchecked, and never used it.
            if is_valid_domain(&saved) {
                let configured = std::mem::replace(&mut verp.default_bounce_domain, saved);
                if !configured.is_empty() && configured != verp.default_bounce_domain {
                    verp.accepted_domains.push(configured);
                }
            } else if !saved.is_empty() {
                tracing::warn!("the saved bounce domain is not a domain name and is ignored");
            }
        }
        Ok(verp)
    }

    async fn global(&self) -> DomainResult<ResolvedGlobalSettings> {
        Ok(ResolvedGlobalSettings {
            log_hook_url: self.log_hook_url.clone(),
            rspamd_url: self.rspamd_url.clone(),
            suppression_redis_url: self.suppression_redis_url.clone(),
            suppression_redis_cluster: self.suppression_redis_cluster,
            verp: self.verp().await?,
            cluster_throttles: self.cluster_throttles,
            pinned_pools: self.pinned_pools.clone(),
            path_tuning: self.path_tuning.clone(),
            shaping: self.shaping.clone(),
            scan_enrichment: self.scan_enrichment.clone(),
            log_transport: self.log_transport.clone(),
            ..ResolvedGlobalSettings::default()
        })
    }

    /// Assemble the current cluster-shared desired-state snapshot (no node
    /// identity). Spec 003: this is what gets published to `config_state` and
    /// what every node renders from.
    pub async fn assemble_snapshot(&self) -> DomainResult<iris_core::ConfigSnapshot> {
        assemble(
            self.outbound.as_ref(),
            self.dkim.as_deref(),
            self.tls.as_deref(),
            self.inbound.as_deref(),
            self.injection.as_deref(),
            self.global().await?,
        )
        .await
    }

    /// Render the current desired state (preview). Does not touch the MTA.
    pub async fn preview(&self) -> DomainResult<RenderedPolicy> {
        let snapshot = self.assemble_snapshot().await?;
        render(&snapshot)
    }

    /// Publish the cluster-shared desired state at `epoch` to `config_state`
    /// (spec 003, research D1/D4). Renders + lint-gates first (an invalid policy
    /// is never published), then writes the serialized snapshot as the single
    /// source of truth every node reconciles from. Does **not** touch kumod — in
    /// cluster mode the leader converges via the reconcile loop like any node.
    /// The Postgres write is the precondition: if it fails (e.g. Postgres down)
    /// this errors with nothing changed (FR-006/007).
    pub async fn publish(&self, actor_email: &str, epoch: i64) -> DomainResult<PublishOutcome> {
        let mut snapshot = self.assemble_snapshot().await?;
        snapshot.epoch = epoch.max(0) as u64;
        snapshot.policy_format = iris_core::CURRENT_POLICY_FORMAT;
        let rendered = render(&snapshot)?;
        if !rendered.is_valid() {
            self.audit_apply(actor_email, false, &rendered, "lint failed")
                .await;
            return Err(DomainError::conflict(format!(
                "policy failed lint; not published ({} issue(s))",
                rendered.lint_issues.len()
            )));
        }
        let checksum = publish_checksum(&snapshot, &rendered.checksum);
        let snapshot_json = serde_json::to_string(&snapshot)
            .map_err(|e| DomainError::internal(format!("serialize snapshot: {e}")))?;
        self.state
            .publish(&iris_core::PublishedConfig {
                snapshot_json: &snapshot_json,
                content: &rendered.content,
                checksum: &checksum,
                init_checksum: &rendered.init_checksum,
                policy_format: iris_core::CURRENT_POLICY_FORMAT as i32,
                epoch,
                applied_by: actor_email,
            })
            .await?;
        self.audit_apply(
            actor_email,
            true,
            &rendered,
            &format!("published epoch {epoch}"),
        )
        .await;
        Ok(PublishOutcome {
            epoch,
            checksum,
            policy_format: iris_core::CURRENT_POLICY_FORMAT,
        })
    }

    /// Apply the current desired state. Rejects an invalid policy with a
    /// `Conflict` (409) and never writes it.
    pub async fn apply(&self, actor_email: &str) -> DomainResult<ApplyOutcome> {
        // Assemble once so the materializers see exactly the snapshot that was
        // rendered (same key_paths, same signer set) rather than re-reading state.
        let snapshot = self.assemble_snapshot().await?;
        let rendered = render(&snapshot)?;
        if !rendered.is_valid() {
            self.audit_apply(actor_email, false, &rendered, "lint failed")
                .await;
            return Err(DomainError::conflict(format!(
                "policy failed lint; not applied ({} issue(s))",
                rendered.lint_issues.len()
            )));
        }

        // Standalone mode: write the secret files the policy references (DKIM keys,
        // webhook signing secrets) BEFORE installing, so kumod can load the signer
        // the moment the new policy is reloaded. A materializer error aborts the
        // apply — the local kumod keeps its previous, working policy. In cluster
        // mode this list is empty (the reconcile worker materializes per node).
        for materializer in &self.materializers {
            materializer.materialize(&snapshot).await?;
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
    /// `cluster` selects the checksum [`Self::publish`] records (which also covers
    /// per-node scope) instead of the one [`Self::apply`] records.
    pub async fn status(&self, cluster: bool) -> DomainResult<PolicyStatus> {
        let applied = self.state.get().await?;
        let snapshot = self.assemble_snapshot().await?;
        let rendered = render(&snapshot)?;
        let current = if cluster {
            publish_checksum(&snapshot, &rendered.checksum)
        } else {
            rendered.checksum.clone()
        };
        let drift = applied.checksum != current;
        let restart_required = applied.init_checksum != rendered.init_checksum;
        let valid = rendered.is_valid();
        Ok(PolicyStatus {
            drift,
            restart_required,
            applied_checksum: applied.checksum,
            current_checksum: current,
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
