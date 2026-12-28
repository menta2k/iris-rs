//! Config-propagation reconcile worker (spec 003 US1/US5, research D1/D2).
//!
//! Every node (leader included) runs this: when `config_state` advances to a new
//! epoch, the node renders ITS OWN policy from the shared snapshot combined with
//! its registered node identity, installs it (reload vs restart), and records the
//! adopted epoch. Driven by a periodic tick (the correctness backstop, FR-004);
//! a Valkey kick can trigger an out-of-band pass for prompt convergence.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_cluster::{
    classify, reconcile_decision, restart_gate, InstallClass, ReconcileDecision, RolloutGate,
};
use iris_core::{
    deployment::{Turn, TurnState},
    AppliedConfig, ConfigSnapshot, ConfigStateRepository, DeploymentRepository, DkimRepository,
    DomainError, DomainResult, NodeRegistryRepository, RenderedPolicy, SecretMaterializer,
};
use iris_mta::MtaAdapter;
use iris_policy::{decode_snapshot, node_identity, peer_proxies, render_for_node};
use iris_secrets::{write_env_file, write_key_file, Cipher};

// The `SecretMaterializer` trait now lives in `iris-core` so both the cluster
// reconcile worker (here) and the single-node apply path (iris-policy) share it
// (spec 003 US3, FR-020/021; spec 005 standalone-materialization fix). Re-exported
// above via the `iris_core::SecretMaterializer` import.

/// The DKIM materializer: for each signer the snapshot references, decrypt this
/// node's stored key material and write it to the signer's `key_path` (`0600`).
/// Plaintext key bytes touch only that file (FR-019).
// Holds a `Cipher` (key material) which deliberately does not implement Debug.
#[allow(missing_debug_implementations)]
pub struct DkimMaterializer {
    dkim: Arc<dyn DkimRepository>,
    cipher: Cipher,
}

impl DkimMaterializer {
    #[must_use]
    pub fn new(dkim: Arc<dyn DkimRepository>, cipher: Cipher) -> Self {
        Self { dkim, cipher }
    }
}

#[async_trait]
impl SecretMaterializer for DkimMaterializer {
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> DomainResult<()> {
        if snapshot.dkim_signers.is_empty() {
            return Ok(());
        }
        // (domain, selector, encrypted_key) for every enabled signer.
        let material = self.dkim.signing_material().await?;
        for signer in &snapshot.dkim_signers {
            let encrypted = material
                .iter()
                .find(|(d, s, _)| d == &signer.domain && s == &signer.selector)
                .map(|(_, _, k)| k)
                .ok_or_else(|| {
                    DomainError::conflict(format!(
                        "no key material for DKIM signer {}/{}; cannot activate policy",
                        signer.selector, signer.domain
                    ))
                })?;
            write_key_file(&self.cipher, encrypted, Path::new(&signer.key_path))?;
        }
        Ok(())
    }
}

/// The webhook-secret materializer (spec 004 US4, FR-032): for each signed webhook
/// route the adopted snapshot references, decrypt this node's stored signing secret
/// and write it to a `0600` env file as `IRIS_WEBHOOK_SECRET_<n>`, which kumod reads
/// via `EnvironmentFile=`. The env-var index `<n>` is the route's position in the
/// snapshot's `inbound_routes` list — exactly the index the policy template emits.
/// Plaintext touches only that file; it is never rendered or logged. If no path is
/// configured (`env_path` empty) or the snapshot has no signed webhook routes, this
/// is a no-op.
// Holds a `Cipher` (key material) which deliberately does not implement Debug.
#[allow(missing_debug_implementations)]
pub struct WebhookSecretMaterializer {
    inbound: Arc<dyn iris_core::InboundRepository>,
    cipher: Cipher,
    env_path: String,
}

impl WebhookSecretMaterializer {
    #[must_use]
    pub fn new(
        inbound: Arc<dyn iris_core::InboundRepository>,
        cipher: Cipher,
        env_path: impl Into<String>,
    ) -> Self {
        Self {
            inbound,
            cipher,
            env_path: env_path.into(),
        }
    }
}

#[async_trait]
impl SecretMaterializer for WebhookSecretMaterializer {
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> DomainResult<()> {
        if self.env_path.is_empty() {
            return Ok(());
        }
        // (domain → encrypted secret) for enabled signed webhook routes. Not
        // short-circuited on empty: a signed route in the snapshot with no stored
        // secret must surface below as an abort, not be silently skipped.
        let material = self.inbound.webhook_signing_material().await?;
        let by_domain: BTreeMap<&str, &str> = material
            .iter()
            .map(|(d, s)| (d.as_str(), s.as_str()))
            .collect();

        // Index by position in the snapshot's inbound_routes — the SAME index the
        // policy template assigns to IRIS_WEBHOOK_SECRET_<n> (template loop.index0).
        let mut entries: Vec<(String, String)> = Vec::new();
        for (i, route) in snapshot.inbound_routes.iter().enumerate() {
            if route.kind != "webhook" || !route.webhook_sign {
                continue;
            }
            let encrypted = by_domain.get(route.domain.as_str()).ok_or_else(|| {
                DomainError::conflict(format!(
                    "no signing secret for webhook route {}; cannot activate policy",
                    route.domain
                ))
            })?;
            entries.push((format!("IRIS_WEBHOOK_SECRET_{i}"), (*encrypted).to_string()));
        }
        if entries.is_empty() {
            return Ok(());
        }
        write_env_file(&self.cipher, &entries, Path::new(&self.env_path))
    }
}

/// The SMTP-AUTH credential materializer (FR-006): for each username a require-auth
/// listener accepts (`snapshot.smtp_auth_users`), decrypt this node's stored password
/// and write it to a `0600` env file as `IRIS_SMTP_PW_<index>`, which the generated
/// policy's `smtp_server_auth_plain` handler reads via `os.getenv`. Indexed by the
/// SAME position the template uses (`loop.index0` over `smtp_auth_users`). Plaintext
/// touches only that file; it is never rendered or logged. If no path is configured
/// (`env_path` empty) or no listener requires auth (empty `smtp_auth_users`), this is
/// a no-op.
// Holds a `Cipher` (key material) which deliberately does not implement Debug.
#[allow(missing_debug_implementations)]
pub struct InjectionCredentialMaterializer {
    injection: Arc<dyn iris_core::InjectionRepository>,
    cipher: Cipher,
    env_path: String,
}

impl InjectionCredentialMaterializer {
    #[must_use]
    pub fn new(
        injection: Arc<dyn iris_core::InjectionRepository>,
        cipher: Cipher,
        env_path: String,
    ) -> Self {
        Self {
            injection,
            cipher,
            env_path,
        }
    }
}

#[async_trait]
impl SecretMaterializer for InjectionCredentialMaterializer {
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> DomainResult<()> {
        if self.env_path.is_empty() || snapshot.smtp_auth_users.is_empty() {
            return Ok(());
        }
        let mut entries: Vec<(String, String)> = Vec::new();
        for (i, username) in snapshot.smtp_auth_users.iter().enumerate() {
            let material = self
                .injection
                .auth_material(username)
                .await?
                .ok_or_else(|| {
                    DomainError::conflict(format!(
                    "no credential material for SMTP AUTH user {username}; cannot activate policy"
                ))
                })?;
            entries.push((format!("IRIS_SMTP_PW_{i}"), material.password_enc));
        }
        write_env_file(&self.cipher, &entries, Path::new(&self.env_path))
    }
}

/// Per-node config reconcile worker. Holds the node's convergence state in memory
/// (last adopted epoch + last installed init-checksum, for reload-vs-restart).
#[allow(missing_debug_implementations)]
pub struct ConfigReconciler {
    config_state: Arc<dyn ConfigStateRepository>,
    registry: Arc<dyn NodeRegistryRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: String,
    supported_format: i32,
    materializers: Vec<Arc<dyn SecretMaterializer>>,
    adopted_epoch: i64,
    adopted_checksum: Option<String>,
    last_init_checksum: Option<String>,
    /// What the last adopt used from the registry.
    adopted_surroundings: Option<Surroundings>,
    deployments: Option<Arc<dyn DeploymentRepository>>,
    /// What KumoMTA has may differ from what is recorded: an install or the recording of it
    /// failed.
    unsure: bool,
}

/// Why a node looks at a configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// It is published for all.
    Published,
    /// It is this node's turn in a deployment, which lets only one restart at a time.
    Turn,
    /// The same, after it was installed: the deployment watches how KumoMTA does.
    Watched,
    /// The node has it already, and must not take the published one.
    Kept,
}

/// What a node's policy depends on besides the published snapshot. It lives in the
/// registry, so a change must trigger a re-render by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Surroundings {
    /// Peers' proxy endpoints.
    proxies: BTreeMap<String, String>,
    maintenance: bool,
}

impl ConfigReconciler {
    #[must_use]
    pub fn new(
        config_state: Arc<dyn ConfigStateRepository>,
        registry: Arc<dyn NodeRegistryRepository>,
        mta: Arc<dyn MtaAdapter>,
        node_id: impl Into<String>,
        supported_format: i32,
    ) -> Self {
        Self {
            config_state,
            registry,
            mta,
            node_id: node_id.into(),
            supported_format,
            materializers: Vec::new(),
            adopted_epoch: 0,
            adopted_checksum: None,
            last_init_checksum: None,
            adopted_surroundings: None,
            deployments: None,
            unsure: false,
        }
    }

    /// Take a configuration that goes through the cluster node by node only when it is
    /// this node's turn (spec 017).
    #[must_use]
    pub fn with_deployments(mut self, deployments: Arc<dyn DeploymentRepository>) -> Self {
        self.deployments = Some(deployments);
        self
    }

    /// Attach a secret materializer (003 US3 / 004 US4): secrets the adopted
    /// snapshot references are written locally before render/install. May be called
    /// more than once; each materializer runs in attach order (e.g. DKIM keys, then
    /// webhook signing secrets). Any one failing aborts the adopt.
    #[must_use]
    pub fn with_materializer(mut self, materializer: Arc<dyn SecretMaterializer>) -> Self {
        self.materializers.push(materializer);
        self
    }

    /// The epoch this node has adopted so far (for status / tests).
    #[must_use]
    pub fn adopted_epoch(&self) -> i64 {
        self.adopted_epoch
    }

    /// Run one reconcile pass. Idempotent: adopts the published epoch if it is
    /// newer and renderable, otherwise does nothing. Returns the decision taken.
    pub async fn reconcile_once(&mut self) -> DomainResult<ReconcileDecision> {
        let published = self.config_state.get().await?;
        let deployment = self.deployments.clone().zip(published.deployment);
        let Some((deployments, id)) = deployment else {
            return self.adopt(&published, Why::Published).await;
        };
        let Some(turn) = deployments.turn(id, &self.node_id).await? else {
            return self.adopt(&published, Why::Published).await; // a node that was added since
        };
        if turn.state.holds() {
            // It can still have to render again, for example for maintenance.
            return match self.registry.adopted(&self.node_id).await? {
                Some(own) => self.adopt(&own, Why::Kept).await,
                None => {
                    tracing::debug!(node_id = %self.node_id,
                        "config: not this node's turn, and it has none yet");
                    Ok(ReconcileDecision::UpToDate)
                }
            };
        }
        // Later it is a node like any other, for example after a restart of Iris.
        let why = match turn.state {
            TurnState::Installing => Why::Turn,
            TurnState::Checking => Why::Watched,
            _ => Why::Published,
        };
        let result = self.adopt(&published, why).await;
        self.report_turn(&*deployments, id, &turn, &published, &result)
            .await?;
        result
    }

    /// Tells the deployment how this node is doing.
    async fn report_turn(
        &self,
        deployments: &dyn DeploymentRepository,
        id: i64,
        turn: &Turn,
        published: &AppliedConfig,
        result: &DomainResult<ReconcileDecision>,
    ) -> DomainResult<()> {
        let node = &self.node_id;
        match (turn.state, result) {
            (TurnState::Installing, Err(e)) => deployments.failed(id, node, &e.message).await,
            (TurnState::Installing, Ok(ReconcileDecision::Incompatible)) => {
                let error = "this configuration needs a newer version of Iris";
                deployments.failed(id, node, error).await
            }
            (TurnState::Installing, Ok(_)) if self.has(published) => {
                deployments.installed(id, node).await
            }
            // Installed once more, for example after a restart of this machine.
            (TurnState::Checking, Ok(ReconcileDecision::Adopt)) => {
                deployments.installed(id, node).await
            }
            // An old KumoMTA that answers proves nothing. The leader notices the silence.
            (TurnState::Checking, _) if result.is_err() || !self.has(published) => Ok(()),
            (TurnState::Checking, _) => match self.mta.check().await {
                Ok(()) => deployments.healthy(id, node).await,
                // After a restart KumoMTA needs a moment.
                Err(_) if turn.healthy_since.is_none() => Ok(()),
                Err(e) => deployments.failed(id, node, &e.message).await,
            },
            _ => Ok(()),
        }
    }

    fn has(&self, config: &AppliedConfig) -> bool {
        self.adopted_epoch == config.epoch
            && self.adopted_checksum.as_ref() == Some(&config.checksum)
    }

    /// Takes `published` if the node does not have it or its surroundings changed.
    async fn adopt(
        &mut self,
        published: &AppliedConfig,
        why: Why,
    ) -> DomainResult<ReconcileDecision> {
        let decision = reconcile_decision(
            published.epoch,
            published.policy_format,
            &published.checksum,
            self.adopted_epoch,
            self.adopted_checksum.as_deref(),
            self.supported_format,
        );
        let nodes = self.registry.list().await?;
        let me = nodes.iter().find(|n| n.node_id == self.node_id);
        let surroundings = Surroundings {
            proxies: peer_proxies(&nodes, &self.node_id),
            maintenance: me.is_some_and(|n| n.maintenance.is_some()),
        };
        let changed = published.epoch == self.adopted_epoch
            && self
                .adopted_surroundings
                .as_ref()
                .is_some_and(|s| *s != surroundings);
        match decision {
            ReconcileDecision::UpToDate if changed => {
                tracing::info!(node_id = %self.node_id,
                    "config: maintenance or a peer's proxy endpoint changed; re-rendering");
            }
            ReconcileDecision::UpToDate if self.unsure => {
                tracing::info!(node_id = %self.node_id, "config: installing it once more");
            }
            ReconcileDecision::UpToDate => return Ok(decision),
            ReconcileDecision::Incompatible => {
                tracing::warn!(
                    node_id = %self.node_id,
                    published_format = published.policy_format,
                    supported = self.supported_format,
                    "config: published snapshot needs a newer policy format than this node supports"
                );
                let _ = self.registry.set_status(&self.node_id, "catching_up").await;
                return Ok(decision);
            }
            ReconcileDecision::Adopt => {}
        }

        let Some(me) = me else {
            tracing::warn!(node_id = %self.node_id, "config: node not registered yet; deferring adopt");
            return Ok(ReconcileDecision::UpToDate);
        };
        let snapshot = decode_snapshot(&published.snapshot, me, &nodes)?;
        let identity = node_identity(me, &snapshot, &surroundings.proxies);

        // Materialize secrets (DKIM key files) BEFORE rendering/installing (FR-020/021):
        // the policy references key paths that must exist on this node before the
        // referencing signer activates. A failure here aborts the adopt — the node
        // keeps its previous policy rather than installing one with missing keys.
        // What the node keeps has its files already, and the database may have others by now.
        let materializers = self.materializers.iter().filter(|_| why != Why::Kept);
        for materializer in materializers {
            if let Err(e) = materializer.materialize(&snapshot).await {
                tracing::error!(node_id = %self.node_id, error = %e,
                    "config: secret materialization failed; keeping current policy");
                return Err(e);
            }
        }

        let rendered: RenderedPolicy = render_for_node(&snapshot, &identity)?;
        if !rendered.is_valid() {
            tracing::error!(node_id = %self.node_id, issues = rendered.lint_issues.len(),
                "config: local render failed lint; keeping current policy");
            return Err(iris_core::DomainError::conflict(
                "local render failed lint; not adopted",
            ));
        }

        // Reload vs restart is per-node: compare this node's own init-checksum.
        let class = classify(self.last_init_checksum.as_deref(), &rendered.init_checksum);
        let restart = class == InstallClass::Restart || self.mta.needs_restart();

        // Rolling-restart coordination (003 US6, FR-022/023): restart-class installs
        // serialize across the cluster — at most one node restarting at a time,
        // halting if a peer is down. Reload-only installs skip the gate (no intake
        // gap), so they never serialize.
        // A node in maintenance gets no mail anyway, and one that repairs itself is the peer
        // that others wait for.
        let ungated = matches!(why, Why::Turn | Why::Watched)
            || surroundings.maintenance
            || (why == Why::Kept && self.unsure);
        if restart && ungated {
            self.registry
                .set_status(&self.node_id, "restarting")
                .await?;
        } else if restart {
            let others: Vec<(String, String)> = self
                .registry
                .list()
                .await?
                .into_iter()
                .filter(|n| n.node_id != self.node_id)
                .map(|n| (n.node_id, n.status))
                .collect();
            match restart_gate(&others) {
                RolloutGate::WaitForPeer { peer } => {
                    tracing::info!(node_id = %self.node_id, peer,
                        "config: a peer is restarting; deferring this node's restart");
                    // Defer: do not install or advance; the next tick retries.
                    return Ok(ReconcileDecision::UpToDate);
                }
                RolloutGate::Halted { unhealthy } => {
                    tracing::error!(node_id = %self.node_id, unhealthy,
                        "config: rollout halted — a peer failed health; not restarting");
                    return Err(iris_core::DomainError::conflict(format!(
                        "rollout halted: peer {unhealthy} is down"
                    )));
                }
                RolloutGate::Proceed => {
                    // Take the restart slot so peers wait their turn.
                    self.registry
                        .set_status(&self.node_id, "restarting")
                        .await?;
                }
            }
        }

        // Install. A failed restart marks this node `down` so peers halt (FR-023).
        if let Err(e) = self.mta.apply_config(&rendered, restart).await {
            self.unsure = true;
            if restart {
                self.last_init_checksum = None;
                let _ = self.registry.set_status(&self.node_id, "down").await;
            }
            return Err(e);
        }

        self.last_init_checksum = Some(rendered.init_checksum.clone());
        self.unsure = true;
        self.registry
            .set_adopted(&self.node_id, published, "active", surroundings.maintenance)
            .await?;
        self.unsure = false;
        self.adopted_epoch = published.epoch;
        self.adopted_checksum = Some(published.checksum.clone());
        self.adopted_surroundings = Some(surroundings);
        tracing::info!(
            target: iris_cluster::CONFIG_PROPAGATION_TARGET,
            node_id = %self.node_id,
            config.epoch = published.epoch,
            adopted_epoch = self.adopted_epoch,
            restart,
            "config: adopted published epoch"
        );
        Ok(ReconcileDecision::Adopt)
    }

    /// Run the reconcile loop until `shutdown` fires. A reconcile runs on every
    /// periodic tick (the correctness backstop, FR-004) and on every `wake` kick
    /// (prompt convergence after a leader publishes). A missed kick is harmless —
    /// the next tick still converges.
    pub async fn run(
        mut self,
        interval: Duration,
        wake: std::sync::Arc<tokio::sync::Notify>,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) {
        let mut ticker = tokio::time::interval(interval);
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if let Err(e) = self.reconcile_once().await {
                        tracing::warn!(node_id = %self.node_id, error = %e, "config reconcile pass failed");
                    }
                }
                () = wake.notified() => {
                    if let Err(e) = self.reconcile_once().await {
                        tracing::warn!(node_id = %self.node_id, error = %e, "kicked config reconcile pass failed");
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() { break; }
                }
            }
        }
    }
}
