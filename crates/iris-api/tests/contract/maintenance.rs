//! Spec 017: maintenance and deployments node by node, with the real workers of three nodes.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::{
    ConfigSnapshot, DeploymentRepository, DomainError, DomainResult, NodeQueueRepository,
    RenderedPolicy,
};
use iris_db::{
    PgAuditRepository, PgConfigStateRepository, PgDeploymentRepository, PgNodeRegistryRepository,
    PgQueueRepository,
};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
use iris_workers::config_reconcile::ConfigReconciler;
use iris_workers::{DeploymentJob, Job, SecretMaterializer};
use serde_json::{json, Value};

use crate::support::Harness;

const APPLY: &str = "/api/v1/kumo-config/apply";
const CURRENT: &str = "/api/v1/cluster/deployments/current";
const NODES: [&str; 3] = ["n1", "n2", "n3"];

#[derive(Default)]
struct Mta {
    /// What was written, also if using it failed.
    policies: Mutex<Vec<String>>,
    restarts: AtomicUsize,
    refuses: AtomicBool,
    dead: AtomicBool,
}

#[async_trait]
impl MtaAdapter for Mta {
    async fn apply_config(
        &self,
        r: &RenderedPolicy,
        restarted: bool,
    ) -> DomainResult<ApplyOutcome> {
        self.policies.lock().unwrap().push(r.content.clone());
        if self.refuses.load(Ordering::Relaxed) {
            return Err(DomainError::dependency("restart hook failed"));
        }
        if restarted {
            self.restarts.fetch_add(1, Ordering::Relaxed);
        }
        Ok(ApplyOutcome {
            applied_path: String::new(),
            restarted,
            manual_restart_required: false,
            summary: String::new(),
        })
    }
    async fn check(&self) -> DomainResult<()> {
        if self.dead.load(Ordering::Relaxed) {
            return Err(DomainError::dependency("KumoMTA does not answer"));
        }
        Ok(())
    }
    async fn execute(&self, _: MtaCommand) -> DomainResult<String> {
        Ok(String::new())
    }
}

struct Cluster {
    h: Harness,
    token: String,
    nodes: Vec<(Arc<Mta>, ConfigReconciler)>,
    job: DeploymentJob,
}

/// The policies of causes are on in a new installation, which needs the newest format.
const FORMAT: u32 = iris_core::snapshot::CURRENT_POLICY_FORMAT;

fn reconciler(h: &Harness, mta: Arc<Mta>, node: &str) -> ConfigReconciler {
    let pool = h.db.pool().clone();
    ConfigReconciler::new(
        Arc::new(PgConfigStateRepository::new(pool.clone())),
        Arc::new(PgNodeRegistryRepository::new(pool.clone())),
        mta,
        node,
        FORMAT as i32,
    )
    .with_deployments(Arc::new(PgDeploymentRepository::new(pool)))
}

impl Cluster {
    /// Three nodes that use the same configuration, and an unapplied change.
    async fn new() -> Option<Self> {
        let h = Harness::setup_cluster().await?;
        let token = h.owner_token().await;
        let queues = PgQueueRepository::new(h.db.pool().clone());
        for node in NODES {
            let body = json!({ "node_id": node, "policy_format_supported": FORMAT });
            let uri = "/api/v1/cluster/nodes/register";
            let (status, r) = h.request("POST", uri, Some(&token), Some(body)).await;
            assert_eq!(status, 200, "{r}");
            queues.report(node, &[], Some(0)).await.unwrap();
        }
        let nodes = NODES
            .iter()
            .map(|node| {
                let mta = Arc::new(Mta::default());
                (mta.clone(), reconciler(&h, mta, node))
            })
            .collect();
        let pool = h.db.pool().clone();
        let job = DeploymentJob::new(
            Arc::new(PgDeploymentRepository::new(pool.clone())),
            Arc::new(PgAuditRepository::new(pool)),
        );
        let mut c = Self {
            h,
            token,
            nodes,
            job,
        };
        c.change("first").await;
        assert_eq!(c.send("POST", APPLY, json!({})).await.0, 200);
        for i in 0..3 {
            c.reconcile(i).await.unwrap();
        }
        c.change("second").await;
        Some(c)
    }

    async fn change(&self, name: &str) {
        self.h
            .exec(&format!(
                "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('{name}', '192.0.2.1', 'a.test')"
            ))
            .await;
    }

    async fn send(&self, method: &str, uri: &str, body: Value) -> (u16, Value) {
        let body = (method != "GET").then_some(body);
        let (status, r) = self.h.request(method, uri, Some(&self.token), body).await;
        (status.as_u16(), r)
    }

    async fn reconcile(&mut self, node: usize) -> DomainResult<()> {
        self.nodes[node].1.reconcile_once().await.map(|_| ())
    }

    /// Every node and the leader once.
    async fn round(&mut self) {
        for i in 0..3 {
            let _ = self.reconcile(i).await;
        }
        self.job.tick().await.unwrap();
    }

    /// As if the time of checking were over.
    async fn soaked(&mut self) {
        self.round().await;
        self.h
            .exec("UPDATE deployment_nodes SET healthy_since = now() - interval '1 minute' WHERE state = 'checking'")
            .await;
    }

    async fn one_by_one(&self) -> i64 {
        let body = json!({ "rollout": { "mode": "one_by_one" } });
        let (status, r) = self.send("POST", APPLY, body).await;
        assert_eq!(status, 200, "{r}");
        r["deployment_id"].as_i64().unwrap()
    }

    /// Which nodes use the changed configuration.
    fn have(&self, name: &str) -> [bool; 3] {
        self.contain(&format!("'{name}'"))
    }

    fn contain(&self, text: &str) -> [bool; 3] {
        [0, 1, 2].map(|i| self.policy(i).contains(text))
    }

    fn policy(&self, node: usize) -> String {
        self.nodes[node]
            .0
            .policies
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone()
    }

    async fn states(&self) -> (String, Vec<String>) {
        let (_, r) = self
            .send("GET", "/api/v1/cluster/deployments", json!({}))
            .await;
        let d = &r["data"][0];
        let text = |v: &Value| v.as_str().unwrap().to_string();
        let nodes = d["nodes"].as_array().unwrap();
        (
            text(&d["state"]),
            nodes.iter().map(|n| text(&n["state"])).collect(),
        )
    }

    /// As if Iris were started again there.
    fn restart(&mut self, node: usize) {
        self.nodes[node].1 = reconciler(&self.h, self.nodes[node].0.clone(), NODES[node]);
    }

    fn restarts(&self, node: usize) -> usize {
        self.nodes[node].0.restarts.load(Ordering::Relaxed)
    }

    async fn behind(&self) -> Value {
        let (_, r) = self
            .send("GET", "/api/v1/kumo-config/status", json!({}))
            .await;
        r["data"]["behind"].clone()
    }

    async fn maintenance(&self, node: &str, body: Value) -> (u16, Value) {
        let uri = format!("/api/v1/cluster/nodes/{node}/maintenance");
        self.send("PUT", &uri, body).await
    }
}

#[tokio::test]
async fn nodes_take_a_configuration_one_after_the_other() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.one_by_one().await;
    c.round().await; // the leader starts the first
    assert_eq!(c.have("second"), [false; 3]);
    c.round().await;
    assert_eq!(c.have("second"), [true, false, false]);
    for _ in 0..3 {
        c.round().await;
    }
    assert_eq!(
        c.have("second"),
        [true, false, false],
        "still checking the first"
    );
    assert_eq!(c.states().await.1, ["checking", "waiting", "waiting"]);
    let (status, r) = c.send("POST", APPLY, json!({})).await;
    assert_eq!(
        (status, &r["error"]["code"]),
        (409, &json!("DEPLOYMENT_ACTIVE"))
    );
    // A new leader goes on with what is in the database.
    let pool = c.h.db.pool().clone();
    c.job = DeploymentJob::new(
        Arc::new(PgDeploymentRepository::new(pool.clone())),
        Arc::new(PgAuditRepository::new(pool)),
    );
    for _ in 0..12 {
        c.soaked().await;
    }
    assert_eq!(c.have("second"), [true; 3]);
    assert_eq!(
        c.states().await,
        ("done".into(), vec!["done".to_string(); 3])
    );
    assert_eq!(
        c.send("GET", CURRENT, json!({})).await.1["data"],
        Value::Null
    );
    // The usual Apply goes to all again.
    c.change("third").await;
    assert_eq!(c.send("POST", APPLY, json!({})).await.0, 200);
    c.round().await;
    assert_eq!(c.have("third"), [true; 3]);
}

#[tokio::test]
async fn a_configuration_that_fails_on_the_first_node_reaches_no_other() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.nodes[0].0.refuses.store(true, Ordering::Relaxed);
    let id = c.one_by_one().await;
    for _ in 0..4 {
        c.soaked().await;
    }
    assert_eq!(c.have("second"), [false; 3]);
    let (_, r) = c.send("GET", CURRENT, json!({})).await;
    assert_eq!(r["data"]["state"], "stopped");
    assert_eq!(r["data"]["reason"], "n1: restart hook failed");
    // It fails again, then KumoMTA dies while it is checked, then all is well.
    let act = |action: &str| format!("/api/v1/cluster/deployments/{id}/{action}");
    assert_eq!(c.send("POST", &act("retry"), json!({})).await.0, 204);
    assert_eq!(
        c.send("POST", &act("retry"), json!({})).await.0,
        409,
        "it runs"
    );
    c.nodes[0].0.refuses.store(false, Ordering::Relaxed);
    c.round().await;
    c.round().await;
    c.nodes[0].0.dead.store(true, Ordering::Relaxed);
    c.round().await;
    let (_, r) = c.send("GET", CURRENT, json!({})).await;
    assert_eq!(r["data"]["reason"], "n1: KumoMTA does not answer");
    assert_eq!(c.have("second"), [true, false, false]);
    assert_eq!(c.send("POST", &act("skip"), json!({})).await.0, 204);
    for _ in 0..12 {
        c.soaked().await;
    }
    assert_eq!(
        c.states().await,
        (
            "done".into(),
            ["excluded", "done", "done"].map(String::from).to_vec()
        )
    );
    let (_, r) = c.send("GET", "/api/v1/audit", json!({})).await;
    let actions: Vec<_> = r["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["action"].as_str().unwrap())
        .filter(|a| a.starts_with("deployment"))
        .collect();
    assert_eq!(
        actions,
        [
            "deployment.done",
            "deployment.skip",
            "deployment.stop",
            "deployment.retry",
            "deployment.retry",
            "deployment.stop"
        ]
    );
}

#[tokio::test]
async fn after_cancelling_the_nodes_keep_what_they_have() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    let id = c.one_by_one().await;
    c.round().await;
    c.round().await;
    let cancel = format!("/api/v1/cluster/deployments/{id}/cancel");
    assert_eq!(c.send("POST", &cancel, json!({})).await.0, 204);
    for _ in 0..3 {
        c.round().await;
    }
    assert_eq!(c.have("second"), [true, false, false]);
    // Also after a restart of Iris, and with maintenance, which renders the old one again.
    let mta = c.nodes[2].0.clone();
    c.nodes[2].1 = reconciler(&c.h, mta, "n3");
    assert_eq!(c.maintenance("n2", json!({ "enabled": true })).await.0, 200);
    c.round().await;
    assert_eq!(c.have("second"), [true, false, false]);
    assert_eq!(c.contain("in maintenance"), [false, true, false]);
    let (_, r) = c.send("GET", "/api/v1/cluster/status", json!({})).await;
    let states = r["data"]["config_nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["config_state"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(states, ["in_sync", "catching_up", "catching_up"]);
    // Applying the same configuration again brings it to the others.
    assert_eq!(c.send("POST", APPLY, json!({})).await.0, 200);
    c.round().await;
    assert_eq!(c.have("second"), [true; 3]);
}

#[tokio::test]
async fn a_node_that_is_off_is_only_skipped_in_maintenance() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    let off = |node: &str| {
        format!("UPDATE node_queue_state SET tried_at = now() - interval '2 minutes' WHERE node_id = '{node}'")
    };
    c.h.exec(&off("n1")).await;
    let body = json!({ "rollout": { "mode": "one_by_one" } });
    let (status, r) = c.send("POST", APPLY, body.clone()).await;
    assert_eq!(status, 409, "{r}");
    assert!(r["error"]["message"]
        .as_str()
        .unwrap()
        .starts_with("n1 is off"));
    assert_eq!(c.maintenance("n1", json!({ "enabled": true })).await.0, 200);
    c.one_by_one().await;
    c.job.tick().await.unwrap();
    c.job.tick().await.unwrap();
    assert_eq!(c.states().await.1, ["skipped", "installing", "waiting"]);
    c.reconcile(0).await.unwrap();
    assert_eq!(
        c.have("second"),
        [true, false, false],
        "it is back and gets it"
    );
}

#[tokio::test]
async fn a_node_in_maintenance_refuses_mail_and_becomes_empty() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.reconcile(0).await.unwrap();
    let before = c.policy(0);
    let on = json!({ "enabled": true, "reason": "new kernel" });
    let (status, r) = c.maintenance("n1", on.clone()).await;
    assert_eq!(status, 200, "{r}");
    let m = &r["data"]["maintenance"];
    assert_eq!(
        (&m["reason"], &m["state"]),
        (&json!("new kernel"), &json!("accepting"))
    );
    let state = |r: &Value| {
        (
            r["data"][0]["maintenance"]["state"].clone(),
            r["data"][0]["maintenance"]["messages"].clone(),
        )
    };
    c.h.exec("UPDATE cluster_nodes SET maintenance_since = now() - interval '2 minutes'")
        .await;
    let (_, r) = c.send("GET", "/api/v1/cluster/nodes", json!({})).await;
    assert_eq!(state(&r).0, "accepting", "the node did nothing about it");
    c.reconcile(0).await.unwrap();
    assert!(c.policy(0).starts_with(before.trim_end()));
    assert!(c.policy(0).contains("421, '4.3.2"));
    let (_, r) = c.send("GET", "/api/v1/cluster/nodes", json!({})).await;
    assert_eq!(state(&r).0, "draining", "KumoMTA needs a moment");
    c.h.exec("UPDATE cluster_nodes SET maintenance_refuses_since = now() - interval '2 minutes' WHERE node_id = 'n1'").await;
    let (_, r) = c.send("GET", "/api/v1/cluster/nodes", json!({})).await;
    assert_eq!(state(&r), (json!("empty"), json!(0)));
    c.h.exec("UPDATE node_queue_state SET messages = 7").await;
    let (_, r) = c.send("GET", "/api/v1/cluster/nodes", json!({})).await;
    assert_eq!(state(&r), (json!("draining"), json!(7)));
    c.h.exec(
        "UPDATE node_queue_state SET seen_at = now() - interval '5 minutes' WHERE node_id = 'n1'",
    )
    .await;
    let (_, r) = c.send("GET", "/api/v1/cluster/nodes", json!({})).await;
    assert_eq!(state(&r).0, "unknown");
    assert_eq!(
        c.maintenance("n1", json!({ "enabled": false })).await.0,
        200
    );
    c.reconcile(0).await.unwrap();
    assert_eq!(c.policy(0), before);
}

#[tokio::test]
async fn the_last_node_needs_a_confirmation() {
    let Some(c) = Cluster::new().await else {
        return;
    };
    let on = json!({ "enabled": true });
    assert_eq!(c.maintenance("n1", on.clone()).await.0, 200);
    c.h.exec(
        "UPDATE node_queue_state SET tried_at = now() - interval '2 minutes' WHERE node_id = 'n2'",
    )
    .await;
    let (status, r) = c.maintenance("n3", on.clone()).await;
    assert_eq!((status, &r["error"]["code"]), (409, &json!("LAST_NODE")));
    let sure = json!({ "enabled": true, "confirm_last": true });
    assert_eq!(c.maintenance("n3", sure).await.0, 200);
    assert_eq!(c.maintenance("n9", on).await.0, 404);
    let reader = c.h.token_with("cluster:read").await;
    let uri = "/api/v1/cluster/nodes/n1/maintenance";
    let body = json!({ "enabled": false });
    let (status, _) = c.h.request("PUT", uri, Some(&reader), Some(body)).await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn unusable_rollouts_are_refused() {
    let Some(c) = Cluster::new().await else {
        return;
    };
    for rollout in [
        json!({ "mode": "two_by_two" }),
        json!({ "mode": "all", "soak_secs": 30 }),
        json!({ "mode": "one_by_one", "soak_secs": 5 }),
        json!({ "mode": "one_by_one", "order": ["n1", "n2"] }),
        json!({ "mode": "one_by_one", "order": ["n1", "n2", "n2"] }),
    ] {
        let (status, r) = c.send("POST", APPLY, json!({ "rollout": rollout })).await;
        assert_eq!(status, 400, "{r}");
    }
    let order = json!({ "mode": "one_by_one", "order": ["n3", "n1", "n2"], "soak_secs": 15 });
    let (status, r) = c.send("POST", APPLY, json!({ "rollout": order })).await;
    assert_eq!(status, 200, "{r}");
    let (_, r) = c.send("GET", CURRENT, json!({})).await;
    assert_eq!(r["data"]["nodes"][0]["node_id"], "n3");
}

#[tokio::test]
async fn load_balancers_can_ask_without_a_login() {
    let mta = Arc::new(Mta::default());
    let used = mta.clone();
    let Some(h) = Harness::setup_with(|s| s.mta = used).await else {
        return;
    };
    let (status, r) = h.request("GET", "/health/traffic", None, None).await;
    assert_eq!((status.as_u16(), r), (200, json!({ "status": "ok" })));
    mta.dead.store(true, Ordering::Relaxed);
    let (status, _) = h.request("GET", "/health/traffic", None, None).await;
    assert_eq!(status, 200, "asked again after 2 seconds only");
    let (status, r) = h
        .request(
            "POST",
            APPLY,
            Some(&h.owner_token().await),
            Some(json!({ "rollout": { "mode": "one_by_one" } })),
        )
        .await;
    assert_eq!(status, 409, "no cluster: {r}");
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    let (status, r) = h.request("GET", "/health/traffic", None, None).await;
    assert_eq!(
        (status.as_u16(), r),
        (503, json!({ "status": "mta_unavailable" }))
    );

    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let token = h.owner_token().await;
    let body = json!({ "node_id": "iris-test", "policy_format_supported": FORMAT });
    h.request(
        "POST",
        "/api/v1/cluster/nodes/register",
        Some(&token),
        Some(body),
    )
    .await;
    h.exec("UPDATE cluster_nodes SET maintenance_since = now()")
        .await;
    let (status, r) = h.request("GET", "/health/traffic", None, None).await;
    assert_eq!(
        (status.as_u16(), r),
        (503, json!({ "status": "maintenance" }))
    );
}

/// Without an answer of the database the last one holds, and the answer comes in time.
#[tokio::test]
async fn load_balancers_get_an_answer_while_the_database_hangs() {
    let Some(h) = Harness::setup_cluster().await else {
        return;
    };
    let mut lock = h.db.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE cluster_nodes IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let asked = std::time::Instant::now();
    let (status, _) = h.request("GET", "/health/traffic", None, None).await;
    let took = asked.elapsed();
    lock.rollback().await.unwrap();
    assert_eq!(status, 200);
    assert!(took < std::time::Duration::from_secs(2));
}

#[tokio::test]
async fn a_node_that_was_left_out_keeps_what_it_had() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.nodes[0].0.refuses.store(true, Ordering::Relaxed);
    let id = c.one_by_one().await;
    for _ in 0..3 {
        c.round().await;
    }
    c.nodes[0].0.refuses.store(false, Ordering::Relaxed);
    c.reconcile(0).await.unwrap();
    assert!(!c.have("second")[0], "the earlier policy is written back");
    let skip = format!("/api/v1/cluster/deployments/{id}/skip");
    assert_eq!(c.send("POST", &skip, json!({})).await.0, 204);
    for _ in 0..12 {
        c.soaked().await;
    }
    c.restart(0);
    c.round().await;
    assert_eq!(c.have("second"), [false, true, true]);
    assert_eq!(c.states().await.1, ["excluded", "done", "done"]);
    // This is said, although nothing is left to apply.
    assert_eq!(c.behind().await, json!(["n1"]));
    let (_, r) = c
        .send("GET", "/api/v1/kumo-config/preview", json!({}))
        .await;
    let changed: Vec<_> = r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["changed"].as_bool().unwrap())
        .collect();
    assert_eq!(changed, [true, false, false]);
    assert_eq!(c.send("POST", APPLY, json!({})).await.0, 200);
    c.round().await;
    assert_eq!((c.have("second"), c.behind().await), ([true; 3], json!([])));
}

/// After an update every Iris starts again, and each restarts its KumoMTA.
#[tokio::test]
async fn a_finished_deployment_does_not_lift_the_limit_on_restarts() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.one_by_one().await;
    for _ in 0..12 {
        c.soaked().await;
    }
    assert_eq!(c.states().await.0, "done");
    c.h.exec("UPDATE cluster_nodes SET status = 'restarting' WHERE node_id = 'n2'")
        .await;
    let before = c.restarts(0);
    c.restart(0);
    c.reconcile(0).await.unwrap();
    assert_eq!(c.restarts(0), before, "n2 restarts right now");
    c.h.exec("UPDATE cluster_nodes SET status = 'active'").await;
    c.reconcile(0).await.unwrap();
    assert_eq!(c.restarts(0), before + 1);
}

/// Its machine restarts, for example.
#[tokio::test]
async fn a_node_that_starts_again_while_it_is_checked_has_time_again() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.one_by_one().await;
    c.round().await;
    c.round().await;
    c.round().await;
    assert_eq!(c.states().await.1[0], "checking");
    c.nodes[0].0.dead.store(true, Ordering::Relaxed);
    c.restart(0);
    c.round().await;
    c.round().await;
    assert_eq!(c.states().await.1[0], "checking");
    c.nodes[0].0.dead.store(false, Ordering::Relaxed);
    for _ in 0..12 {
        c.soaked().await;
    }
    assert_eq!(c.states().await.0, "done");
}

#[tokio::test]
async fn cancelling_does_not_hide_what_a_node_installs_just_then() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    let id = c.one_by_one().await;
    c.round().await;
    assert_eq!(c.states().await.1[0], "installing");
    let cancel = format!("/api/v1/cluster/deployments/{id}/cancel");
    assert_eq!(c.send("POST", &cancel, json!({})).await.0, 204);
    let repo = PgDeploymentRepository::new(c.h.db.pool().clone());
    repo.installed(id, "n1").await.unwrap();
    assert_eq!(
        c.states().await,
        (
            "cancelled".into(),
            ["done", "waiting", "waiting"].map(String::from).to_vec()
        )
    );
}

#[tokio::test]
async fn one_by_one_needs_the_right_to_end_it_and_is_audited() {
    let Some(c) = Cluster::new().await else {
        return;
    };
    let body = json!({ "rollout": { "mode": "one_by_one", "order": ["n2", "n1", "n3"] } });
    let editor = c.h.token_with("vmta:write").await;
    let (status, _) =
        c.h.request("POST", APPLY, Some(&editor), Some(body.clone()))
            .await;
    assert_eq!(status, 403);
    c.h.exec("UPDATE cluster_nodes SET adopted_snapshot = NULL WHERE node_id = 'n3'")
        .await;
    let (status, r) = c.send("POST", APPLY, body.clone()).await;
    assert_eq!(status, 409, "{r}");
    assert!(r["error"]["message"].as_str().unwrap().starts_with("n3 "));
    c.h.exec("UPDATE cluster_nodes SET adopted_snapshot = '{}'")
        .await;
    let (status, applied) = c.send("POST", APPLY, body).await;
    assert_eq!(status, 200, "{applied}");
    let (_, r) = c.send("GET", "/api/v1/audit", json!({})).await;
    let detail = &r["data"][0]["detail"];
    assert_eq!(detail["deployment_id"], applied["deployment_id"], "{r}");
    assert_eq!(detail["one_by_one"]["order"], json!(["n2", "n1", "n3"]));
}

/// Of an entry that was deleted since, for example.
struct NoSecret;

#[async_trait]
impl SecretMaterializer for NoSecret {
    async fn materialize(&self, _: &ConfigSnapshot) -> DomainResult<()> {
        Err(DomainError::conflict("no key"))
    }
}

/// Its files are there, and new ones are for the configuration that it must not have yet.
#[tokio::test]
async fn a_node_that_waits_can_refuse_mail_without_the_present_secrets() {
    let Some(mut c) = Cluster::new().await else {
        return;
    };
    c.one_by_one().await;
    c.round().await;
    let mta = c.nodes[2].0.clone();
    c.nodes[2].1 = reconciler(&c.h, mta, "n3").with_materializer(Arc::new(NoSecret));
    assert_eq!(c.maintenance("n3", json!({ "enabled": true })).await.0, 200);
    c.reconcile(2).await.unwrap();
    assert_eq!(c.contain("in maintenance"), [false, false, true]);
    assert!(!c.have("second")[2]);
}
