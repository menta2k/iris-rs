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
    ConfigSnapshot, ConfigStateRepository, DkimRepository, DomainError, DomainResult, NodeIdentity,
    NodeRegistryRepository, RenderedPolicy,
};
use iris_mta::MtaAdapter;
use iris_policy::render_for_node;
use iris_secrets::{write_key_file, Cipher};

/// Materializes the secret files the adopted snapshot references, locally and
/// per-node (spec 003 US3, FR-020/021). Called before render/install; an error
/// aborts the adopt so the node keeps its previous policy rather than activating
/// one whose key files are missing.
#[async_trait]
pub trait SecretMaterializer: Send + Sync {
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> DomainResult<()>;
}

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

/// Per-node config reconcile worker. Holds the node's convergence state in memory
/// (last adopted epoch + last installed init-checksum, for reload-vs-restart).
#[allow(missing_debug_implementations)]
pub struct ConfigReconciler {
    config_state: Arc<dyn ConfigStateRepository>,
    registry: Arc<dyn NodeRegistryRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: String,
    supported_format: i32,
    materializer: Option<Arc<dyn SecretMaterializer>>,
    adopted_epoch: i64,
    last_init_checksum: Option<String>,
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
            materializer: None,
            adopted_epoch: 0,
            last_init_checksum: None,
        }
    }

    /// Attach a secret materializer (003 US3): secrets the adopted snapshot
    /// references are written locally before render/install.
    #[must_use]
    pub fn with_materializer(mut self, materializer: Arc<dyn SecretMaterializer>) -> Self {
        self.materializer = Some(materializer);
        self
    }

    /// The epoch this node has adopted so far (for status / tests).
    #[must_use]
    pub fn adopted_epoch(&self) -> i64 {
        self.adopted_epoch
    }

    /// Build this node's render identity from the registry: its own declared
    /// facts plus the egress owner map (IP → owner node's proxy) for IPs it does
    /// not own (research D7). Returns `None` if the node has not registered yet.
    async fn node_identity(&self) -> DomainResult<Option<NodeIdentity>> {
        let Some(me) = self.registry.get(&self.node_id).await? else {
            return Ok(None);
        };
        let mut egress_owner_map = BTreeMap::new();
        for other in self.registry.list().await? {
            if other.node_id == self.node_id {
                continue;
            }
            if let Some(proxy) = &other.proxy_endpoint {
                for ip in &other.owned_egress_ips {
                    egress_owner_map.insert(ip.clone(), proxy.clone());
                }
            }
        }
        Ok(Some(NodeIdentity {
            node_id: me.node_id,
            listeners: me.listeners,
            hostname: me.hostname,
            spool_data_path: me.spool_data_path,
            spool_meta_path: me.spool_meta_path,
            owned_egress_ips: me.owned_egress_ips,
            egress_owner_map,
        }))
    }

    /// Run one reconcile pass. Idempotent: adopts the published epoch if it is
    /// newer and renderable, otherwise does nothing. Returns the decision taken.
    pub async fn reconcile_once(&mut self) -> DomainResult<ReconcileDecision> {
        let published = self.config_state.get().await?;
        let decision = reconcile_decision(
            published.epoch,
            published.policy_format,
            self.adopted_epoch,
            self.supported_format,
        );
        match decision {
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

        let Some(identity) = self.node_identity().await? else {
            tracing::warn!(node_id = %self.node_id, "config: node not registered yet; deferring adopt");
            return Ok(ReconcileDecision::UpToDate);
        };

        let snapshot: ConfigSnapshot = serde_json::from_str(&published.snapshot)
            .map_err(|e| iris_core::DomainError::internal(format!("decode snapshot: {e}")))?;

        // Materialize secrets (DKIM key files) BEFORE rendering/installing (FR-020/021):
        // the policy references key paths that must exist on this node before the
        // referencing signer activates. A failure here aborts the adopt — the node
        // keeps its previous policy rather than installing one with missing keys.
        if let Some(materializer) = &self.materializer {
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
        let restart = class == InstallClass::Restart;

        // Rolling-restart coordination (003 US6, FR-022/023): restart-class installs
        // serialize across the cluster — at most one node restarting at a time,
        // halting if a peer is down. Reload-only installs skip the gate (no intake
        // gap), so they never serialize.
        if restart {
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
            if restart {
                let _ = self.registry.set_status(&self.node_id, "down").await;
            }
            return Err(e);
        }

        self.last_init_checksum = Some(rendered.init_checksum.clone());
        self.adopted_epoch = published.epoch;
        self.registry
            .set_adopted(
                &self.node_id,
                published.epoch,
                &published.checksum,
                "active",
            )
            .await?;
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
