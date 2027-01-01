//! T012/T013/T016 (spec 003) — the config reconcile worker. A node adopts a newly
//! published epoch (rendering its OWN policy and installing it), is a no-op for a
//! stale/equal epoch, converges to the latest after rapid publishes, and refuses a
//! snapshot needing a newer policy format than it supports.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::{ClusterNode, Listener, NodeRegistration, Vmta};
use iris_core::{
    AppliedConfig, ConfigSnapshot, ConfigStateRepository, DomainError, DomainResult,
    NodeRegistryRepository, RenderedPolicy,
};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
use iris_workers::config_reconcile::ConfigReconciler;
use iris_workers::SecretMaterializer;

// ---- in-memory ConfigStateRepository ----

#[derive(Default)]
struct FakeConfigState {
    inner: Mutex<AppliedConfig>,
}
impl FakeConfigState {
    fn publish_epoch(&self, snapshot: &ConfigSnapshot, epoch: i64, format: i32) {
        let json = serde_json::to_string(snapshot).unwrap();
        let mut g = self.inner.lock().unwrap();
        g.snapshot = json;
        g.epoch = epoch;
        g.policy_format = format;
        g.checksum = format!("sum-{epoch}");
    }
}
#[async_trait]
impl ConfigStateRepository for FakeConfigState {
    async fn get(&self) -> DomainResult<AppliedConfig> {
        Ok(self.inner.lock().unwrap().clone())
    }
}

// ---- in-memory NodeRegistryRepository ----

struct FakeRegistry {
    nodes: Mutex<Vec<ClusterNode>>,
    adopted: Mutex<Option<AppliedConfig>>,
    loses_records: std::sync::atomic::AtomicBool,
}
impl FakeRegistry {
    fn with_node(node: ClusterNode) -> Self {
        Self {
            nodes: Mutex::new(vec![node]),
            adopted: Mutex::default(),
            loses_records: Default::default(),
        }
    }
    fn adopted_of(&self, id: &str) -> (i64, String) {
        let g = self.nodes.lock().unwrap();
        let n = g.iter().find(|n| n.node_id == id).unwrap();
        (n.adopted_epoch, n.status.clone())
    }
}
#[async_trait]
impl NodeRegistryRepository for FakeRegistry {
    async fn upsert_identity(&self, _: &NodeRegistration) -> DomainResult<()> {
        Ok(())
    }
    async fn list(&self) -> DomainResult<Vec<ClusterNode>> {
        Ok(self.nodes.lock().unwrap().clone())
    }
    async fn get(&self, node_id: &str) -> DomainResult<Option<ClusterNode>> {
        Ok(self
            .nodes
            .lock()
            .unwrap()
            .iter()
            .find(|n| n.node_id == node_id)
            .cloned())
    }
    async fn set_adopted(
        &self,
        id: &str,
        config: &AppliedConfig,
        status: &str,
        _: bool,
    ) -> DomainResult<()> {
        if self
            .loses_records
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(DomainError::dependency("no database"));
        }
        let mut g = self.nodes.lock().unwrap();
        if let Some(n) = g.iter_mut().find(|n| n.node_id == id) {
            n.adopted_epoch = config.epoch;
            n.adopted_checksum = config.checksum.clone();
            *self.adopted.lock().unwrap() = Some(config.clone());
            n.status = status.into();
        }
        Ok(())
    }
    async fn adopted(&self, _: &str) -> DomainResult<Option<AppliedConfig>> {
        Ok(self.adopted.lock().unwrap().clone())
    }
    async fn set_status(&self, id: &str, status: &str) -> DomainResult<()> {
        let mut g = self.nodes.lock().unwrap();
        if let Some(n) = g.iter_mut().find(|n| n.node_id == id) {
            n.status = status.into();
        }
        Ok(())
    }
    async fn set_proxy_endpoint(&self, id: &str, proxy: Option<&str>) -> DomainResult<()> {
        let mut g = self.nodes.lock().unwrap();
        if let Some(n) = g.iter_mut().find(|n| n.node_id == id) {
            n.proxy_endpoint = proxy.map(str::to_string);
        }
        Ok(())
    }
    async fn owner_of_ip(&self, _: &str, _: &str) -> DomainResult<Option<String>> {
        Ok(None)
    }
}

// ---- recording MTA ----

#[derive(Default)]
struct RecordingMta {
    installs: Mutex<Vec<(String, bool)>>, // (init_checksum, restart)
    contents: Mutex<Vec<String>>,
    needs_restart: std::sync::atomic::AtomicBool,
}
#[async_trait]
impl MtaAdapter for RecordingMta {
    async fn apply_config(&self, r: &RenderedPolicy, restart: bool) -> DomainResult<ApplyOutcome> {
        self.installs
            .lock()
            .unwrap()
            .push((r.init_checksum.clone(), restart));
        self.contents.lock().unwrap().push(r.content.clone());
        Ok(ApplyOutcome {
            applied_path: "/tmp/policy.lua".into(),
            restarted: restart,
            manual_restart_required: false,
            summary: "recorded".into(),
        })
    }
    fn needs_restart(&self) -> bool {
        self.needs_restart.load(std::sync::atomic::Ordering::SeqCst)
    }
    async fn execute(&self, _: MtaCommand) -> DomainResult<String> {
        Err(DomainError::internal("unused"))
    }
}

fn node(node_id: &str) -> ClusterNode {
    ClusterNode {
        node_id: node_id.into(),
        status: "catching_up".into(),
        listeners: vec![Listener {
            id: uuid::Uuid::new_v4(),
            name: "mx".into(),
            kind: "inbound-mx".into(),
            bind: "10.70.0.31".into(),
            port: 2525,
            hostname: "mta1.example.com".into(),
            relay_allowlist: vec![],
            tls_enabled: false,
            tls_cert_path: String::new(),
            tls_key_path: String::new(),
            require_auth: false,
            max_message_size: 0,
            allowed_from_domains: vec![],
            node_id: None,
            enabled: true,
        }],
        hostname: "mta1.example.com".into(),
        spool_data_path: "/var/spool/kumomta/data".into(),
        spool_meta_path: "/var/spool/kumomta/meta".into(),
        owned_egress_ips: vec!["203.0.113.5".into()],
        proxy_endpoint: Some("10.70.0.31:5000".into()),
        adopted_epoch: 0,
        adopted_checksum: String::new(),
        policy_format_supported: 1,
        last_seen: chrono::Utc::now(),
        maintenance: None,
    }
}

fn reconciler(
    cs: Arc<FakeConfigState>,
    reg: Arc<FakeRegistry>,
    mta: Arc<RecordingMta>,
) -> ConfigReconciler {
    ConfigReconciler::new(cs, reg, mta, "iris-1", 1)
}

#[tokio::test]
async fn adopts_new_epoch_and_is_idempotent() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    let before = reg.list_with_adopted().await.unwrap();
    assert_eq!(before[0].0.node_id, "iris-1");
    assert!(before[0].1.is_none());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone());

    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Adopt");
    assert_eq!(r.adopted_epoch(), 1);
    assert_eq!(mta.installs.lock().unwrap().len(), 1);
    assert!(mta.installs.lock().unwrap()[0].1, "first install restarts");
    let (ep, status) = reg.adopted_of("iris-1");
    assert_eq!(ep, 1);
    assert_eq!(status, "active");
    let after = reg.list_with_adopted().await.unwrap();
    assert_eq!(after[0].0.adopted_epoch, 1);
    assert_eq!(
        after[0].1,
        Some(serde_json::to_value(ConfigSnapshot::default()).unwrap())
    );

    // Same epoch again → up to date, no new install.
    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "UpToDate");
    assert_eq!(mta.installs.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn converges_to_latest_after_rapid_publishes() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone());

    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    cs.publish_epoch(&ConfigSnapshot::default(), 2, 1); // superseded before reconcile
    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Adopt");
    assert_eq!(
        r.adopted_epoch(),
        2,
        "node lands on the latest epoch, not an older one"
    );
}

#[tokio::test]
async fn refuses_snapshot_needing_newer_format() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 2); // needs format 2; node supports 1
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone());

    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Incompatible");
    assert_eq!(
        r.adopted_epoch(),
        0,
        "must not adopt an unrenderable snapshot"
    );
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        0,
        "no install on incompatible"
    );
}

// ---- T028 [US3] secret materialization gates adopt ----

struct RecordingMaterializer {
    calls: Mutex<usize>,
    fail: bool,
}
impl RecordingMaterializer {
    fn new(fail: bool) -> Self {
        Self {
            calls: Mutex::new(0),
            fail,
        }
    }
}
#[async_trait]
impl SecretMaterializer for RecordingMaterializer {
    async fn materialize(&self, _s: &ConfigSnapshot) -> DomainResult<()> {
        *self.calls.lock().unwrap() += 1;
        if self.fail {
            Err(DomainError::conflict("undecryptable/missing key"))
        } else {
            Ok(())
        }
    }
}

#[tokio::test]
async fn materializes_secrets_then_adopts() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    let mat = Arc::new(RecordingMaterializer::new(false));
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone()).with_materializer(mat.clone());

    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Adopt");
    assert_eq!(
        *mat.calls.lock().unwrap(),
        1,
        "secrets materialized on adopt"
    );
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        1,
        "installed after materialize"
    );
}

#[tokio::test]
async fn materialize_failure_aborts_adopt_and_keeps_prior_policy() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    let mat = Arc::new(RecordingMaterializer::new(true)); // undecryptable/missing
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone()).with_materializer(mat.clone());

    let err = r.reconcile_once().await.unwrap_err();
    assert!(format!("{err}").contains("undecryptable") || format!("{err}").contains("key"));
    assert_eq!(*mat.calls.lock().unwrap(), 1, "materialize was attempted");
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        0,
        "NO install when a secret fails"
    );
    assert_eq!(r.adopted_epoch(), 0, "adopt aborted; prior policy stays");
}

// ---- T033 [US3] two-step rotation: provision key BEFORE activating policy ----

struct OrderMta {
    log: Arc<Mutex<Vec<String>>>,
}
#[async_trait]
impl MtaAdapter for OrderMta {
    async fn apply_config(
        &self,
        _r: &RenderedPolicy,
        _restart: bool,
    ) -> DomainResult<ApplyOutcome> {
        self.log.lock().unwrap().push("install".into());
        Ok(ApplyOutcome {
            applied_path: "/tmp/p.lua".into(),
            restarted: false,
            manual_restart_required: false,
            summary: "ok".into(),
        })
    }
    async fn execute(&self, _c: MtaCommand) -> DomainResult<String> {
        Err(DomainError::internal("unused"))
    }
}

struct OrderMaterializer {
    log: Arc<Mutex<Vec<String>>>,
}
#[async_trait]
impl SecretMaterializer for OrderMaterializer {
    async fn materialize(&self, _s: &ConfigSnapshot) -> DomainResult<()> {
        self.log.lock().unwrap().push("provision".into());
        Ok(())
    }
}

#[tokio::test]
async fn provisions_key_before_activating_policy() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let log = Arc::new(Mutex::new(Vec::new()));
    let mta = Arc::new(OrderMta { log: log.clone() });
    let mat = Arc::new(OrderMaterializer { log: log.clone() });
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = ConfigReconciler::new(cs, reg, mta, "iris-1", 1).with_materializer(mat);

    r.reconcile_once().await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        vec!["provision".to_string(), "install".to_string()],
        "the key must be provisioned before the referencing policy activates"
    );
}

// ---- T037 [US5] self-heal: a rejoining node converges from an old adopted epoch ----

#[tokio::test]
async fn rejoining_node_converges_and_flips_catching_up_to_active() {
    // A node whose registry row says it previously adopted epoch 3 and is now
    // "catching_up" (e.g. it was down during a change). On restart its in-memory
    // adopted epoch is 0; the cluster is at epoch 5. One reconcile converges it.
    let cs = Arc::new(FakeConfigState::default());
    let mut n = node("iris-1");
    n.adopted_epoch = 3;
    n.status = "catching_up".into();
    let reg = Arc::new(FakeRegistry::with_node(n));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 5, 1);
    let mut r = reconciler(cs, reg.clone(), mta.clone());

    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Adopt");
    assert_eq!(
        r.adopted_epoch(),
        5,
        "rejoining node converges to current epoch"
    );
    let (ep, status) = reg.adopted_of("iris-1");
    assert_eq!(ep, 5);
    assert_eq!(status, "active", "catching_up → active after converging");
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        1,
        "re-rendered + installed"
    );
}

// ---- T042 [US6] rolling-restart gating in the reconcile install ----

fn peer(node_id: &str, status: &str) -> ClusterNode {
    let mut n = node(node_id);
    n.status = status.into();
    n
}

#[tokio::test]
async fn restart_defers_while_a_peer_is_restarting() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    reg.nodes.lock().unwrap().push(peer("iris-2", "restarting"));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1); // first install = restart-class
    let mut r = reconciler(cs, reg, mta.clone());

    let d = r.reconcile_once().await.unwrap();
    assert_eq!(
        format!("{d:?}"),
        "UpToDate",
        "deferred: a peer holds the restart slot"
    );
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        0,
        "no restart while a peer restarts"
    );
    assert_eq!(r.adopted_epoch(), 0, "epoch not advanced while deferred");
}

#[tokio::test]
async fn restart_halts_when_a_peer_is_down() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    reg.nodes.lock().unwrap().push(peer("iris-2", "down"));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs, reg, mta.clone());

    let err = r.reconcile_once().await.unwrap_err();
    assert!(
        format!("{err}").contains("halt"),
        "a down peer halts the rollout: {err}"
    );
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        0,
        "no restart during a halted rollout"
    );
}

/// Spec 022: KumoMTA reads passwords only when it starts.
#[tokio::test]
async fn changed_passwords_restart_and_wait_for_their_turn() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone());
    r.reconcile_once().await.unwrap();

    mta.needs_restart
        .store(true, std::sync::atomic::Ordering::SeqCst);
    reg.nodes.lock().unwrap().push(peer("iris-2", "restarting"));
    cs.publish_epoch(&ConfigSnapshot::default(), 2, 1);
    r.reconcile_once().await.unwrap();
    assert_eq!(mta.installs.lock().unwrap().len(), 1, "a peer restarts");
    reg.nodes.lock().unwrap().pop();
    r.reconcile_once().await.unwrap();
    let installs = mta.installs.lock().unwrap().clone();
    assert_eq!(installs.len(), 2);
    assert!(installs[1].1, "restarted");
}

#[tokio::test]
async fn reload_only_skips_restart_serialization() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    // First adopt (restart-class, no peers) sets this node's init-checksum.
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs.clone(), reg.clone(), mta.clone());
    r.reconcile_once().await.unwrap();
    assert_eq!(mta.installs.lock().unwrap().len(), 1);

    // Now a peer is restarting, and a content-only change arrives (same init
    // checksum ⇒ reload-only). It must install WITHOUT waiting for the peer.
    reg.nodes.lock().unwrap().push(peer("iris-2", "restarting"));
    cs.publish_epoch(&ConfigSnapshot::default(), 2, 1);
    let d = r.reconcile_once().await.unwrap();
    assert_eq!(format!("{d:?}"), "Adopt");
    assert_eq!(
        r.adopted_epoch(),
        2,
        "reload-only adopts despite a restarting peer"
    );
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        2,
        "reload install not serialized"
    );
    assert!(
        !mta.installs.lock().unwrap()[1].1,
        "second install is a reload, not a restart"
    );
}

// ---- Spec 008: per-node scope, legacy snapshots, proxy changes ----

fn vmta(name: &str, ip: &str, owner: Option<&str>) -> Vmta {
    Vmta {
        id: uuid::Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.example.com"),
        tls_mode: "opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: owner.map(str::to_string),
        enabled: true,
    }
}

/// iris-1 plus a peer iris-2 that owns 203.0.113.6 behind 10.70.0.32:5000.
fn two_nodes() -> Arc<FakeRegistry> {
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mut n2 = peer("iris-2", "active");
    n2.owned_egress_ips = vec!["203.0.113.6".into()];
    n2.proxy_endpoint = Some("10.70.0.32:5000".into());
    reg.nodes.lock().unwrap().push(n2);
    reg
}

fn last_content(mta: &RecordingMta) -> String {
    mta.contents.lock().unwrap().last().unwrap().clone()
}

/// Publish `snapshot` exactly as a <= v0.3.0 leader serialized it.
fn publish_legacy(cs: &FakeConfigState, snapshot: &ConfigSnapshot, epoch: i64) {
    cs.publish_epoch(snapshot, epoch, 1);
    let mut g = cs.inner.lock().unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&g.snapshot).unwrap();
    v.as_object_mut().unwrap().remove("node_scoped");
    for (list, key) in [("listeners", "node_id"), ("vmtas", "owner_node")] {
        for item in v[list].as_array_mut().unwrap() {
            item.as_object_mut().unwrap().remove(key);
        }
    }
    g.snapshot = v.to_string();
}

#[tokio::test]
async fn egress_ownership_is_derived_from_vmta_owner() {
    let cs = Arc::new(FakeConfigState::default());
    let mta = Arc::new(RecordingMta::default());
    let snap = ConfigSnapshot {
        node_scoped: true,
        // Deliberately the reverse of the registry's owned_egress_ips.
        vmtas: vec![
            vmta("mine", "203.0.113.6", Some("iris-1")),
            vmta("theirs", "203.0.113.5", Some("iris-2")),
        ],
        ..Default::default()
    };
    cs.publish_epoch(&snap, 1, 1);
    reconciler(cs, two_nodes(), mta.clone())
        .reconcile_once()
        .await
        .unwrap();
    let c = last_content(&mta);
    assert!(c.contains("source_address = '203.0.113.6'"), "{c}");
    assert!(c.contains("socks5_proxy_server = '10.70.0.32:5000'"), "{c}");
    assert!(
        c.contains("socks5_proxy_source_address = '203.0.113.5'"),
        "{c}"
    );
}

#[tokio::test]
async fn restart_on_a_pre_upgrade_snapshot_keeps_registry_listeners_and_egress() {
    let cs = Arc::new(FakeConfigState::default());
    let mta = Arc::new(RecordingMta::default());
    let mut shared = node("x").listeners.remove(0);
    shared.bind = "10.1.111.81".into();
    let snap = ConfigSnapshot {
        listeners: vec![shared],
        vmtas: vec![
            vmta("a", "203.0.113.5", None),
            vmta("b", "203.0.113.6", None),
        ],
        ..Default::default()
    };
    publish_legacy(&cs, &snap, 1);
    reconciler(cs, two_nodes(), mta.clone())
        .reconcile_once()
        .await
        .unwrap();
    let c = last_content(&mta);
    assert!(
        c.contains("listen = '10.70.0.31:2525'"),
        "registry listener kept: {c}"
    );
    assert!(
        !c.contains("10.1.111.81"),
        "catalog was not rendered before: {c}"
    );
    assert!(c.contains("source_address = '203.0.113.5'"), "{c}");
    assert!(
        c.contains("socks5_proxy_source_address = '203.0.113.6'"),
        "{c}"
    );
}

#[tokio::test]
async fn a_v0_4_0_snapshot_without_the_marker_still_uses_catalog_scope() {
    let cs = Arc::new(FakeConfigState::default());
    let mta = Arc::new(RecordingMta::default());
    let mut shared = node("x").listeners.remove(0);
    shared.bind = "10.1.111.81".into();
    cs.publish_epoch(
        &ConfigSnapshot {
            listeners: vec![shared],
            ..Default::default()
        },
        1,
        1,
    );
    reconciler(cs, two_nodes(), mta.clone())
        .reconcile_once()
        .await
        .unwrap();
    let c = last_content(&mta);
    assert!(c.contains("listen = '10.1.111.81:2525'"), "{c}");
    assert!(!c.contains("10.70.0.31"), "{c}");
}

#[tokio::test]
async fn peer_proxy_change_rerenders_without_a_new_publish() {
    let cs = Arc::new(FakeConfigState::default());
    let reg = two_nodes();
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(
        &ConfigSnapshot {
            node_scoped: true,
            vmtas: vec![vmta("b", "203.0.113.6", Some("iris-2"))],
            ..Default::default()
        },
        1,
        1,
    );
    let mut r = reconciler(cs, reg.clone(), mta.clone());
    r.reconcile_once().await.unwrap();
    r.reconcile_once().await.unwrap();
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        1,
        "steady state is a no-op"
    );

    reg.set_proxy_endpoint("iris-2", Some("10.70.0.99:5000"))
        .await
        .unwrap();
    r.reconcile_once().await.unwrap();
    assert!(last_content(&mta).contains("socks5_proxy_server = '10.70.0.99:5000'"));
    assert!(!mta.installs.lock().unwrap()[1].1, "reload, not a restart");
    r.reconcile_once().await.unwrap();
    assert_eq!(
        mta.installs.lock().unwrap().len(),
        2,
        "re-renders exactly once"
    );
}

#[tokio::test]
async fn an_install_that_could_not_be_recorded_is_repeated() {
    use std::sync::atomic::Ordering::Relaxed;
    let cs = Arc::new(FakeConfigState::default());
    let reg = Arc::new(FakeRegistry::with_node(node("iris-1")));
    let mta = Arc::new(RecordingMta::default());
    cs.publish_epoch(&ConfigSnapshot::default(), 1, 1);
    let mut r = reconciler(cs, reg.clone(), mta.clone());
    reg.loses_records.store(true, Relaxed);
    assert!(r.reconcile_once().await.is_err());
    reg.loses_records.store(false, Relaxed);
    r.reconcile_once().await.unwrap();
    assert_eq!(reg.adopted_of("iris-1"), (1, "active".into()));
    r.reconcile_once().await.unwrap();
    assert_eq!(mta.installs.lock().unwrap().len(), 2, "then all is well");
}
