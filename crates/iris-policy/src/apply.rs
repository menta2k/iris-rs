//! Policy preview + apply pipeline (spec FR-019…FR-022). Apply is lint-gated
//! (an invalid policy is NEVER written), chooses reload vs restart by comparing
//! the init-block checksum against the last applied one, writes via the
//! `MtaAdapter`, records `config_state`, and audits the outcome.

use std::collections::BTreeMap;
use std::sync::Arc;

use iris_core::entity::GlobalSettings;
use iris_core::repo::NewAuditEntry;
use iris_core::{
    revision_changed, stored_snapshot, AppliedVersion, AuditRepository, ClusterNode, ConfigCatalog,
    ConfigCatalogRepository, ConfigHistoryRepository, ConfigSnapshot, DomainError, DomainResult,
    RenderedPolicy, ResolvedGlobalSettings, Revision, SavedVersion, VerpSettings, VersionId,
    MAX_NOTE_CHARS,
};
use iris_mta::{ApplyOutcome, MtaAdapter};

use crate::checksum::publish_checksum;
use crate::diff::{diff, summary, Difference};
use crate::history::stored_policy;
use crate::node_identity::{node_effects, NodeEffect};
use crate::render::render;
use crate::return_address::resolve;
use crate::snapshot::assemble;

/// Result of publishing the shared desired state (spec 003).
#[derive(Debug, Clone)]
pub struct PublishOutcome {
    pub epoch: i64,
    pub checksum: String,
    pub policy_format: u32,
    pub saved: SavedVersion,
}

/// Who applies what.
#[derive(Debug, Clone, Default)]
pub struct ApplyRequest {
    pub actor: String,
    /// The revision that was reviewed. Anything else is refused. `None` applies whatever
    /// is saved now, for scripts that do not review.
    pub expected_revision: Option<String>,
    pub note: Option<String>,
    /// `None`: all nodes at once. Only in a cluster.
    pub rollout: Option<iris_core::deployment::Rollout>,
}

impl ApplyRequest {
    #[must_use]
    pub fn by(actor: &str) -> Self {
        Self {
            actor: actor.to_string(),
            ..Self::default()
        }
    }

    fn note(&self) -> DomainResult<Option<String>> {
        let note = self.note.as_deref().map(str::trim).unwrap_or_default();
        if note.chars().count() > MAX_NOTE_CHARS {
            return Err(DomainError::validation(format!(
                "a note can have at most {MAX_NOTE_CHARS} characters"
            )));
        }
        Ok((!note.is_empty()).then(|| note.to_string()))
    }
}

/// The saved configuration, read at one moment, and the policy of exactly that.
#[derive(Debug, Clone)]
pub struct Pending {
    pub catalog: ConfigCatalog,
    pub snapshot: ConfigSnapshot,
    pub policy: RenderedPolicy,
    pub revision: Revision,
}

/// What applying would do.
#[derive(Debug, Clone)]
pub struct Preview {
    pub policy: RenderedPolicy,
    pub revision: Revision,
    pub active_version: Option<VersionId>,
    /// Compared with the active version. Empty if there is none.
    pub changes: Vec<Difference>,
    pub restart_required: bool,
    /// For each registered node of a cluster.
    pub nodes: Vec<NodeEffect>,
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
    pub(crate) catalog: Arc<dyn ConfigCatalogRepository>,
    pub(crate) state: Arc<dyn ConfigHistoryRepository>,
    audit: Arc<dyn AuditRepository>,
    mta: Arc<dyn MtaAdapter>,
    log_hook_url: String,
    rspamd_url: String,
    suppression_redis_url: String,
    suppression_redis_cluster: bool,
    verp: VerpSettings,
    clustered: bool,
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
        catalog: Arc<dyn ConfigCatalogRepository>,
        state: Arc<dyn ConfigHistoryRepository>,
        audit: Arc<dyn AuditRepository>,
        mta: Arc<dyn MtaAdapter>,
    ) -> Self {
        Self {
            catalog,
            state,
            audit,
            mta,
            log_hook_url: String::new(),
            rspamd_url: String::new(),
            suppression_redis_url: String::new(),
            suppression_redis_cluster: false,
            verp: VerpSettings::default(),
            clustered: false,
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

    /// Whether there are other nodes to share sending limits with. Builder-style.
    #[must_use]
    pub fn with_cluster(mut self, clustered: bool) -> Self {
        self.clustered = clustered;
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

    /// The signed return addresses that applying the saved configuration would use.
    pub async fn return_addresses(&self) -> DomainResult<VerpSettings> {
        let catalog = self.catalog.read().await?;
        Ok(resolve(&self.verp, &catalog))
    }

    /// Why a saved bounce domain is left out of the policy: something else came to use it
    /// after it was saved.
    ///
    /// # Errors
    /// If the configuration cannot be read.
    pub async fn return_address_problem(&self) -> DomainResult<Option<String>> {
        let catalog = self.catalog.read().await?;
        let on = catalog.signed_return_addresses;
        Ok(on
            .then(|| crate::return_address::problem(&catalog, &catalog.bounce_domain))
            .flatten())
    }

    /// Why the saved default route is left out of the policy.
    ///
    /// # Errors
    /// If the configuration cannot be read.
    pub async fn default_route_problem(&self) -> DomainResult<Option<String>> {
        Ok(crate::default_route::problem(&self.catalog.read().await?))
    }

    /// Whether there is a cluster, and whether the file of this node already asks for
    /// limits that all nodes share.
    #[must_use]
    pub fn shared_limits_source(&self) -> (bool, bool) {
        (self.clustered, self.cluster_throttles)
    }

    /// Whether all nodes count together, once the saved configuration is applied.
    ///
    /// # Errors
    /// If the configuration cannot be read.
    pub async fn limits_shared(&self) -> DomainResult<bool> {
        Ok(self.shares_limits(&self.catalog.read().await?))
    }

    /// Without Redis every node counts for itself, so nobody may think otherwise.
    fn shares_limits(&self, catalog: &ConfigCatalog) -> bool {
        self.clustered
            && !self.suppression_redis_url.is_empty()
            && (self.cluster_throttles || catalog.cluster_throttles)
    }

    /// Whether mail to the bounce domains of `settings` can only be bounces.
    ///
    /// # Errors
    /// A validation error that names what else uses one of them.
    pub async fn check_bounce_domains(&self, settings: &GlobalSettings) -> DomainResult<()> {
        crate::return_address::check(&self.catalog.read().await?, &settings.bounce_domain)
    }

    fn global(&self, catalog: &ConfigCatalog) -> ResolvedGlobalSettings {
        ResolvedGlobalSettings {
            log_hook_url: self.log_hook_url.clone(),
            rspamd_url: self.rspamd_url.clone(),
            suppression_redis_url: self.suppression_redis_url.clone(),
            suppression_redis_cluster: self.suppression_redis_cluster,
            verp: resolve(&self.verp, catalog),
            record_message_events: catalog.record_message_events,
            add_message_id: catalog.add_message_id,
            record_message_facts: catalog.record_message_facts,
            causes: catalog.causes,
            max_retry_secs: catalog.max_retry_secs,
            onboarding_tests: catalog.onboarding_tests.clone(),
            default_route: crate::default_route::resolve(catalog),
            cluster_throttles: self.shares_limits(catalog),
            pinned_pools: self.pinned_pools.clone(),
            path_tuning: self.path_tuning.clone(),
            shaping: self.shaping.clone(),
            scan_enrichment: self.scan_enrichment.clone(),
            log_transport: self.log_transport.clone(),
            ..ResolvedGlobalSettings::default()
        }
    }

    /// The snapshot, policy and revision of `catalog`.
    pub(crate) fn pending_of(&self, catalog: ConfigCatalog) -> DomainResult<Pending> {
        let snapshot = assemble(&catalog, self.global(&catalog));
        let policy = render(&snapshot)?;
        let revision = Revision(publish_checksum(&snapshot, &policy.checksum));
        Ok(Pending {
            catalog,
            snapshot,
            policy,
            revision,
        })
    }

    /// Resolve saved settings for read-only inspection without rendering a policy.
    pub async fn configured_snapshot(&self) -> DomainResult<ConfigSnapshot> {
        let catalog = self.catalog.read().await?;
        Ok(assemble(&catalog, self.global(&catalog)))
    }

    /// The saved configuration. Everything is read at one moment (spec 011).
    pub async fn pending(&self) -> DomainResult<Pending> {
        self.pending_of(self.catalog.read().await?)
    }

    /// Whether traffic shaping automation decides about limits.
    #[must_use]
    pub fn shaping_enabled(&self) -> bool {
        self.shaping.enabled
    }

    /// The snapshot of the active version, without credentials.
    pub async fn active_snapshot(&self) -> DomainResult<Option<serde_json::Value>> {
        Ok(self.state.active_version().await?.map(|v| v.snapshot))
    }

    /// Whether the active configuration notes how each message was handled (spec 041).
    pub async fn records_message_facts(&self) -> DomainResult<bool> {
        let active = self.state.active_version().await?;
        Ok(active.is_some_and(|a| a.snapshot["global"]["record_message_facts"] == true))
    }

    /// Whether the active configuration records receptions and failed attempts.
    pub async fn records_message_events(&self) -> DomainResult<bool> {
        let active = self.state.active_version().await?;
        Ok(active.is_some_and(|a| a.snapshot["global"]["record_message_events"] == true))
    }

    /// What applying the saved configuration would do. Does not touch the MTA. `nodes`
    /// are those of the cluster, if there is one; `own` has the snapshots of those that do
    /// not use the active configuration.
    pub async fn preview(
        &self,
        nodes: &[ClusterNode],
        own: &BTreeMap<String, String>,
    ) -> DomainResult<Preview> {
        let pending = self.pending().await?;
        let applied = self.state.get().await?;
        let active = self.state.active_version().await?;
        let changes = match &active {
            Some(a) if a.revision != pending.revision => {
                diff(&a.snapshot, &stored_snapshot(&pending.snapshot)?)
            }
            _ => vec![],
        };
        let mut effects = node_effects(&applied.snapshot, &pending.snapshot, nodes)?;
        for (node, snapshot) in own {
            let of_own = match node_effects(snapshot, &pending.snapshot, nodes) {
                Ok(effects) => effects,
                Err(e) => {
                    tracing::warn!(node, error = %e, "what the node uses cannot be compared");
                    continue;
                }
            };
            effects = effects
                .into_iter()
                .zip(of_own)
                .map(|(active, own)| if own.node_id == *node { own } else { active })
                .collect();
        }
        Ok(Preview {
            restart_required: applied.init_checksum != pending.policy.init_checksum,
            revision: pending.revision,
            policy: pending.policy,
            active_version: active.map(|a| a.info.version),
            changes,
            nodes: effects,
        })
    }

    /// The configuration to apply, if it is the reviewed one and valid.
    async fn reviewed(&self, request: &ApplyRequest) -> DomainResult<Pending> {
        let pending = self.pending().await?;
        let changed = request
            .expected_revision
            .as_ref()
            .is_some_and(|expected| *expected != pending.revision.0);
        if changed {
            return Err(revision_changed(&pending.revision.0));
        }
        if !pending.policy.is_valid() {
            return Err(DomainError::conflict(format!(
                "policy failed lint; not applied ({} issue(s))",
                pending.policy.lint_issues.len()
            )));
        }
        Ok(pending)
    }

    async fn save(
        &self,
        request: &ApplyRequest,
        pending: &Pending,
        (checksum, published): (&str, Option<(String, i64)>),
    ) -> DomainResult<SavedVersion> {
        let stored = stored_snapshot(&pending.snapshot)?;
        let stored_content = stored_policy(&stored)?;
        let changes = match self.state.active_version().await? {
            Some(active) => diff(&active.snapshot, &stored),
            None => vec![],
        };
        self.state
            .save(&AppliedVersion {
                content: pending.policy.content.clone(),
                checksum: checksum.to_string(),
                init_checksum: pending.policy.init_checksum.clone(),
                published,
                policy_format: i32::try_from(pending.snapshot.needed_format()).unwrap_or(i32::MAX),
                author: request.actor.clone(),
                note: request.note()?,
                revision: pending.revision.clone(),
                stored_snapshot: stored,
                stored_content,
                summary: summary(&changes),
                rollout: request.rollout.clone(),
            })
            .await
    }

    /// Publish the cluster-shared desired state at `epoch` to `config_state`
    /// (spec 003, research D1/D4). Renders + lint-gates first (an invalid policy
    /// is never published), then writes the serialized snapshot as the single
    /// source of truth every node reconciles from. Does **not** touch kumod — in
    /// cluster mode the leader converges via the reconcile loop like any node.
    /// The Postgres write is the precondition: if it fails (e.g. Postgres down)
    /// this errors with nothing changed (FR-006/007).
    pub async fn publish(
        &self,
        request: &ApplyRequest,
        epoch: i64,
    ) -> DomainResult<PublishOutcome> {
        let result = self.try_publish(request, epoch).await;
        if let Err(e) = &result {
            self.audit_refusal(&request.actor, "kumo_config.apply", None, e)
                .await;
        }
        result
    }

    async fn try_publish(
        &self,
        request: &ApplyRequest,
        epoch: i64,
    ) -> DomainResult<PublishOutcome> {
        request.note()?;
        let _lock = self.state.lock().await?;
        let mut pending = self.reviewed(request).await?;
        pending.snapshot.epoch = u64::try_from(epoch).unwrap_or_default();
        let policy_format = pending.snapshot.needed_format();
        pending.snapshot.policy_format = policy_format;
        let checksum = pending.revision.0.clone();
        let snapshot = serde_json::to_string(&pending.snapshot)
            .map_err(|e| DomainError::internal(format!("serialize snapshot: {e}")))?;
        let saved = self
            .save(request, &pending, (&checksum, Some((snapshot, epoch))))
            .await?;
        let done = format!("published epoch {epoch}");
        self.audit_apply(request, &pending, &done, saved).await;
        Ok(PublishOutcome {
            epoch,
            checksum,
            policy_format,
            saved,
        })
    }

    /// Apply the current desired state. Rejects an invalid policy with a
    /// `Conflict` (409) and never writes it.
    pub async fn apply(
        &self,
        request: &ApplyRequest,
    ) -> DomainResult<(ApplyOutcome, SavedVersion)> {
        let result = self.try_apply(request).await;
        if let Err(e) = &result {
            self.audit_refusal(&request.actor, "kumo_config.apply", None, e)
                .await;
        }
        result
    }

    async fn try_apply(
        &self,
        request: &ApplyRequest,
    ) -> DomainResult<(ApplyOutcome, SavedVersion)> {
        request.note()?;
        let _lock = self.state.lock().await?;
        // The materializers, the policy and the version all use this one snapshot.
        let pending = self.reviewed(request).await?;

        // Standalone mode: write the secret files the policy references (DKIM keys,
        // webhook signing secrets) BEFORE installing, so kumod can load the signer
        // the moment the new policy is reloaded. A materializer error aborts the
        // apply — the local kumod keeps its previous, working policy. In cluster
        // mode this list is empty (the reconcile worker materializes per node).
        for materializer in &self.materializers {
            materializer.materialize(&pending.snapshot).await?;
        }

        let applied = self.state.get().await?;
        let restart = applied.init_checksum.is_empty()
            || applied.init_checksum != pending.policy.init_checksum
            || self.mta.needs_restart();
        let outcome = self.mta.apply_config(&pending.policy, restart).await?;

        let saved = match self
            .save(request, &pending, (&pending.policy.checksum, None))
            .await
        {
            Ok(saved) => saved,
            Err(mut e) => {
                e.message = format!(
                    "KumoMTA uses the new configuration, but it could not be recorded; \
                     apply it again: {}",
                    e.message
                );
                return Err(e);
            }
        };
        self.audit_apply(request, &pending, &outcome.summary, saved)
            .await;
        Ok((outcome, saved))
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
        let pending = self.pending().await?;
        let rendered = pending.policy;
        let current = if cluster {
            pending.revision.0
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

    async fn audit_apply(
        &self,
        request: &ApplyRequest,
        pending: &Pending,
        summary: &str,
        saved: SavedVersion,
    ) {
        let mut detail = serde_json::json!({
            "checksum": pending.policy.checksum,
            "init_checksum": pending.policy.init_checksum,
            "revision": pending.revision,
            "reviewed_revision": request.expected_revision,
            "version": saved.version,
            "summary": summary,
        });
        if let Some(rollout) = &request.rollout {
            detail["deployment_id"] = saved.deployment.into();
            detail["one_by_one"] = serde_json::json!({
                "order": rollout.order, "soak_secs": rollout.soak_secs,
            });
        }
        if request.expected_revision.is_none() {
            detail["warning"] = "applied without saying which revision was reviewed".into();
        }
        self.audit(&request.actor, "kumo_config.apply", None, true, detail)
            .await;
    }

    /// Records that something was not done, and why.
    pub async fn audit_refusal(
        &self,
        actor: &str,
        action: &str,
        target: Option<String>,
        reason: &DomainError,
    ) {
        let detail = serde_json::json!({
            "problem": reason.code,
            "message": reason.message,
            "details": reason.details,
        });
        self.audit(actor, action, target, false, detail).await;
    }

    pub(crate) async fn audit(
        &self,
        actor: &str,
        action: &str,
        target: Option<String>,
        success: bool,
        detail: serde_json::Value,
    ) {
        let entry = NewAuditEntry {
            actor_user_id: None,
            actor_email: Some(actor.to_string()),
            action: action.into(),
            target_type: Some("config".into()),
            target_id: target,
            success,
            detail,
            request_id: None,
        };
        if let Err(e) = self.audit.record(entry).await {
            tracing::error!("audit write failed: {e}");
        }
    }
}
