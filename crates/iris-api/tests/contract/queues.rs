//! Spec 014 — `/queues`, with the real worker of a node and a stand-in for KumoMTA.

use std::sync::Arc;

use iris_core::queue::{NodeQueue, NodeQueueRepository};
use iris_db::PgQueueRepository;
use iris_workers::{queue_jobs, Job};
use serde_json::{json, Value};

use crate::support::Harness;

const ACTION: &str = "/api/v1/queues/action";
const QUEUE: &str = "bulk@x.test";

struct Env {
    h: Harness,
    repo: Arc<PgQueueRepository>,
    owner: String,
    worker: tokio::task::JoinHandle<()>,
}

impl Drop for Env {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

/// Node `n1` works; `n2` reported once and is gone.
async fn env() -> Option<Env> {
    let mut mta = None;
    let h = Harness::setup_with(|s| mta = Some(s.mta.clone())).await?;
    let repo = Arc::new(PgQueueRepository::new(h.db.pool().clone()));
    let queue = |queue: &str, messages| NodeQueue {
        queue: queue.into(),
        messages,
        oldest_at: None,
        next_attempt_at: None,
        suspended: false,
    };
    repo.report("n2", &[queue(QUEUE, 5), queue("x.test", 1)], Some(0))
        .await
        .unwrap();
    let (job, report) = queue_jobs(repo.clone(), mta.unwrap(), "n1");
    report.tick().await.unwrap();
    let worker = tokio::spawn(async move {
        loop {
            job.tick().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    let owner = h.owner_token().await;
    Some(Env {
        h,
        repo,
        owner,
        worker,
    })
}

impl Env {
    async fn post(&self, body: Value) -> (u16, Value) {
        let (status, r) = self
            .h
            .request("POST", ACTION, Some(&self.owner), Some(body))
            .await;
        (status.as_u16(), r)
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, r) = self.h.request("GET", uri, Some(&self.owner), None).await;
        assert_eq!(status, 200, "{r}");
        r
    }
}

#[tokio::test]
async fn queues_of_all_nodes_are_listed() {
    let Some(e) = env().await else { return };
    let r = e.get("/api/v1/queues").await;
    let first = &r["data"][0];
    assert_eq!(
        (&first["name"], &first["messages"], &first["status"]),
        (&json!(QUEUE), &json!(5), &json!("active"))
    );
    assert_eq!(first["nodes"][0]["node_id"], "n2");
    assert!(first["growth_1h"].is_null());
    assert_eq!(
        (&r["meta"]["total"], &r["meta"]["messages"]),
        (&json!(2), &json!(6))
    );
    assert_eq!(r["meta"]["nodes"][1]["stale"], false);
    let r = e.get("/api/v1/queues?search=BULK&page_size=1").await;
    assert_eq!(r["meta"]["total"], 1);
    let r = e.get("/api/v1/queues?node=n1").await;
    assert_eq!(r["data"], json!([]));
}

#[tokio::test]
async fn an_action_reports_what_happened_and_is_audited() {
    let Some(e) = env().await else { return };
    let body = json!({"action": "suspend", "queue": QUEUE, "node": "n1",
        "duration_secs": 3600, "reason": "too fast"});
    let (status, r) = e.post(body).await;
    assert_eq!(
        (status, &r["data"]["nodes"][0]["state"]),
        (200, &json!("done")),
        "{r}"
    );
    assert_eq!(
        r["data"]["summary"],
        "bulk@x.test: suspended on 1 of 1 nodes"
    );
    let r = e.get("/api/v1/queues?search=bulk").await;
    let row = &r["data"][0];
    assert_eq!(row["status"], "partly_suspended");
    assert_eq!(row["suspension"]["reason"], "too fast");
    assert!(row["suspension"]["until"].is_string());

    let (_, r) = e
        .post(json!({"action": "retry", "queue": QUEUE, "node": "n1"}))
        .await;
    assert_eq!(r["data"]["nodes"][0]["state"], "failed", "{r}");
    let (_, r) = e
        .post(json!({"action": "resume", "queue": QUEUE, "node": "n1"}))
        .await;
    assert_eq!(r["data"]["nodes"][0]["state"], "done", "{r}");
    let r = e.get("/api/v1/queues?search=bulk").await;
    assert_eq!(r["data"][0]["status"], "active");

    let r = e.get("/api/v1/audit").await;
    let entries: Vec<_> = r["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["target_type"] == "queue")
        .map(|a| {
            (
                a["action"].as_str().unwrap(),
                a["success"].as_bool().unwrap(),
            )
        })
        .collect();
    let want = [
        ("queue.resume", true),
        ("queue.retry", false),
        ("queue.suspend", true),
    ];
    assert_eq!(entries, want);
}

#[tokio::test]
async fn a_node_that_is_gone_is_told_apart() {
    let Some(e) = env().await else { return };
    let (status, r) = e.post(json!({"action": "bounce", "queue": QUEUE})).await;
    assert_eq!(status, 200, "{r}");
    let nodes = &r["data"]["nodes"];
    assert_eq!(
        (&nodes[0]["state"], &nodes[1]["state"]),
        (&json!("done"), &json!("expired"))
    );
    // It must not happen when the node is back.
    assert_eq!(e.repo.claim("n2").await.unwrap(), None);
}

#[tokio::test]
async fn unusable_requests_are_refused() {
    let Some(e) = env().await else { return };
    for (body, want) in [
        (json!({"action": "bounce", "queue": ""}), 400),
        (json!({"action": "bounce", "queue": "@"}), 400),
        (json!({"action": "retry", "queue": "@!mx"}), 400),
        (json!({"action": "drop", "queue": QUEUE}), 400),
        (json!({"action": "bounce", "queue": "x\n"}), 400),
        (
            json!({"action": "suspend", "queue": QUEUE, "duration_secs": 59}),
            400,
        ),
        (
            json!({"action": "suspend", "queue": QUEUE, "reason": "x".repeat(201)}),
            400,
        ),
        (
            json!({"action": "bounce", "queue": QUEUE, "duration_secs": 60}),
            400,
        ),
        (
            json!({"action": "bounce", "queue": QUEUE, "node": "n9"}),
            404,
        ),
    ] {
        assert_eq!(e.post(body.clone()).await.0, want, "{body}");
    }
    let t = e.h.token_with("queue:read").await;
    let body = json!({"action": "retry", "queue": QUEUE});
    assert_eq!(
        e.h.request("POST", ACTION, Some(&t), Some(body)).await.0,
        403
    );
    let errors = "/api/v1/queues/x.test/errors";
    assert_eq!(e.h.request("GET", errors, Some(&t), None).await.0, 403);
    assert_eq!(
        e.h.request("GET", "/api/v1/queues", Some(&t), None).await.0,
        200
    );
}

#[tokio::test]
async fn the_last_answers_are_counted_without_addresses() {
    let Some(e) = env().await else { return };
    let r = e.get("/api/v1/queues/bulk%40x.test/errors").await;
    assert_eq!((&r["data"], &r["recorded"]), (&json!([]), &json!(false)));
}

#[tokio::test]
async fn a_node_that_is_gone_can_be_forgotten() {
    let Some(e) = env().await else { return };
    let uri = "/api/v1/queues/nodes/n2";
    let (status, _) = e.h.request("DELETE", uri, Some(&e.owner), None).await;
    assert_eq!(status, 409, "it still reports");
    e.h.exec(
        "UPDATE node_queue_state SET tried_at = now() - interval '5 minutes' WHERE node_id = 'n2'",
    )
    .await;
    for want in [204, 404] {
        let (status, _) = e.h.request("DELETE", uri, Some(&e.owner), None).await;
        assert_eq!(status, want);
    }
    let r = e.get("/api/v1/queues").await;
    assert_eq!(r["meta"]["nodes"].as_array().unwrap().len(), 1);
}
