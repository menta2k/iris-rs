//! Spec 052 — moving waiting mail, with the real worker of a node and a stand-in for
//! KumoMTA that empties a queue whose mail is moved.

use std::sync::Arc;

use iris_db::PgQueueRepository;
use iris_mta::StubMta;
use iris_workers::{queue_jobs, Job};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::support::Harness;

const MOVE: &str = "/api/v1/queues/move";
const MOVES: &str = "/api/v1/queues/moves";
const QUEUE: &str = "cold@x.test";

struct Env {
    h: Harness,
    owner: String,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Env {
    fn drop(&mut self) {
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

impl Env {
    async fn request(&self, method: &str, uri: &str, body: Option<Value>) -> (u16, Value) {
        let (status, r) = self.h.request(method, uri, Some(&self.owner), body).await;
        (status.as_u16(), r)
    }

    async fn created(&self, uri: &str, body: Value) -> Value {
        let (status, r) = self.request("POST", uri, Some(body)).await;
        assert_eq!(status, 201, "{uri}: {r}");
        r["data"].clone()
    }

    async fn get(&self, uri: &str) -> Value {
        let (status, r) = self.request("GET", uri, None).await;
        assert_eq!(status, 200, "{r}");
        r["data"].clone()
    }

    async fn moved(&self, body: Value) -> (u16, Value) {
        let (status, r) = self.request("POST", MOVE, Some(body)).await;
        let data = if status == 200 { r["data"].clone() } else { r };
        (status, data)
    }

    async fn apply(&self) {
        let (status, r) = self
            .request("POST", "/api/v1/kumo-config/apply", None)
            .await;
        assert_eq!(status, 200, "{r}");
    }

    /// Reports what KumoMTA would: every moved message arrives in its new queue.
    fn with_arrivals(&mut self) {
        let pool = self.h.db.pool().clone();
        self.tasks.push(tokio::spawn(async move {
            loop {
                arrivals(&pool).await;
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }));
    }
}

/// One event per message that a finished command of a node found.
async fn arrivals(pool: &PgPool) {
    let done: Vec<(uuid::Uuid, String, String)> = sqlx::query_as(
        "SELECT id, argument, result FROM node_commands c
         WHERE kind = 'move_queue' AND state = 'done'
           AND NOT EXISTS (SELECT 1 FROM mail_events e WHERE e.kumo_id = c.id::text)",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for (id, argument, result) in done {
        let order = iris_core::queue_move::MoveOrder::decode(&argument).unwrap();
        let count = iris_core::queue_move::NodeCount::decode(&result).unwrap();
        for n in 0..count.found {
            sqlx::query(
                "INSERT INTO mail_events (occurred_at, event_key, kumo_id, type, response)
                 VALUES (now(), $1, $2, 'AdminRebind', $3)",
            )
            .bind(format!("{id}-{n}"))
            .bind(id.to_string())
            .bind(format!("Rebound from {}: {}", order.queue, order.note()))
            .execute(pool)
            .await
            .unwrap();
        }
    }
}

/// Groups `cold` and `warm`, applied; node `n1` has mail in four queues.
async fn env() -> Option<Env> {
    let h = Harness::setup().await?;
    let owner = h.owner_token().await;
    let mta = Arc::new(StubMta::new("/tmp/iris-test.lua", true));
    mta.seed_queues(&[
        (QUEUE, 3),
        ("cold@yahoo.com", 2),
        ("cold@ymail.com", 1),
        ("iris_route_0", 4),
    ]);
    let repo = Arc::new(PgQueueRepository::new(h.db.pool().clone()));
    let (job, report) = queue_jobs(repo, mta, "n1");
    report.tick().await.unwrap();
    let worker = tokio::spawn(async move {
        loop {
            job.tick().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
    let e = Env {
        h,
        owner,
        tasks: vec![worker],
    };
    for (group, ip) in [("cold", "203.0.113.1"), ("warm", "203.0.113.2")] {
        let vmta = json!({"name": format!("{group}-1"), "ip_address": ip,
            "ehlo_domain": "mail.x.test"});
        let vmta = e.created("/api/v1/vmtas", vmta).await;
        let members = json!([{ "vmta_id": vmta["id"], "weight": 1 }]);
        let group = json!({"name": group, "members": members});
        e.created("/api/v1/vmta-groups", group).await;
    }
    // KumoMTA knows a single VMTA as a target only if a rule sends to it.
    let rule = json!({"name": "direct", "match_recipient": "direct.test", "egress_pool": "warm-2"});
    let vmta = json!({"name": "warm-2", "ip_address": "203.0.113.3", "ehlo_domain": "mail.x.test"});
    e.created("/api/v1/vmtas", vmta).await;
    e.created("/api/v1/routing-rules", rule).await;
    e.apply().await;
    Some(e)
}

#[tokio::test]
async fn the_options_say_what_would_move_and_where_to() {
    let Some(e) = env().await else { return };
    let r = e.get("/api/v1/queues/move/options?queue=cold@x.test").await;
    assert_eq!(
        (&r["messages"], &r["group"]),
        (&json!(3), &json!("cold")),
        "{r}"
    );
    assert_eq!(r["queues"][0]["movable"], true);
    assert!(r["blocked"].is_null() && r["provider"].is_null(), "{r}");
    let yahoo = e
        .get("/api/v1/queues/move/options?queue=cold@yahoo.com")
        .await;
    assert_eq!(yahoo["provider"]["key"], "yahoo", "{yahoo}");
    let target = |name: &str| {
        let targets = r["targets"].as_array().unwrap();
        targets.iter().find(|t| t["name"] == name).cloned().unwrap()
    };
    assert_eq!(
        (&target("warm")["usable"], &target("warm")["kind"]),
        (&json!(true), &json!("group"))
    );
    let single = target("warm-1");
    assert_eq!(
        (&single["kind"], &single["usable"]),
        (&json!("vmta"), &json!(false)),
        "{single}"
    );
    assert!(
        single["why_not"].as_str().unwrap().contains("routing rule"),
        "{single}"
    );
    let cold = target("cold");
    assert_eq!(cold["usable"], false);
    assert!(
        cold["why_not"].as_str().unwrap().contains("already"),
        "{cold}"
    );

    let r = e.get("/api/v1/queues/move/options?provider=yahoo").await;
    let names: Vec<_> = r["queues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| &q["queue"])
        .collect();
    assert_eq!(names, ["cold@yahoo.com", "cold@ymail.com"], "{r}");
    assert_eq!(r["messages"], 3);
    let r = e
        .get("/api/v1/queues/move/options?queue=iris_route_0")
        .await;
    assert_eq!(
        (&r["queues"][0]["movable"], &r["messages"]),
        (&json!(false), &json!(0))
    );
}

#[tokio::test]
async fn nothing_is_moved_on_an_unusable_request() {
    let Some(e) = env().await else { return };
    for (body, status, text) in [
        (
            json!({"target": "warm"}),
            400,
            "either a queue or a provider",
        ),
        (
            json!({"queue": QUEUE, "provider": "yahoo", "target": "warm"}),
            400,
            "either",
        ),
        (
            json!({"queue": "@", "target": "warm"}),
            400,
            "name one queue",
        ),
        (
            json!({"provider": "nobody", "target": "warm"}),
            400,
            "provider",
        ),
        (
            json!({"queue": QUEUE, "target": "none"}),
            400,
            "no group or VMTA",
        ),
        (
            json!({"queue": QUEUE, "target": "cold"}),
            400,
            "already uses",
        ),
        (
            json!({"queue": "iris_route_0", "target": "warm"}),
            400,
            "inbound route",
        ),
        (
            json!({"queue": "cold@empty.test", "target": "warm"}),
            409,
            "no mail is waiting",
        ),
        (
            json!({"queue": QUEUE, "target": "warm", "reason": "x".repeat(201)}),
            400,
            "reason",
        ),
    ] {
        let (got, r) = e.moved(body.clone()).await;
        assert_eq!(got, status, "{body}: {r}");
        assert!(r.to_string().contains(text), "{body}: {r}");
    }
    // What is saved and not applied is not what KumoMTA has.
    let vmta = json!({"name": "new", "ip_address": "203.0.113.9", "ehlo_domain": "mail.x.test"});
    e.created("/api/v1/vmtas", vmta).await;
    let (status, r) = e.moved(json!({"queue": QUEUE, "target": "warm"})).await;
    assert_eq!(status, 409, "{r}");
    assert!(r.to_string().contains("not applied yet"), "{r}");
    let r = e.get("/api/v1/queues/move/options?queue=cold@x.test").await;
    assert!(
        r["blocked"].as_str().unwrap().contains("not applied"),
        "{r}"
    );
    assert_eq!(e.get(MOVES).await, json!([]));

    let (status, _) = e.h.request("POST", MOVE, None, Some(json!({}))).await;
    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_move_is_counted_kept_and_audited() {
    let Some(mut e) = env().await else { return };
    e.with_arrivals();
    let body = json!({"queue": QUEUE, "target": "warm", "reason": "receiver defers cold"});
    let (status, r) = e.moved(body).await;
    assert_eq!((status, &r["state"]), (200, &json!("done")), "{r}");
    let numbers = |r: &Value| [&r["found"], &r["arrived"], &r["unaccounted"]].map(Value::clone);
    assert_eq!(numbers(&r), [json!(3), json!(3), json!(0)], "{r}");
    assert_eq!(r["summary"], "3 of 3 messages arrived in warm");
    assert_eq!(r["queues"][0]["nodes"][0]["node"], "n1");

    let moves = e.get(MOVES).await;
    let kept = &moves[0];
    assert_eq!(
        (&kept["source"], &kept["target"], &kept["state"]),
        (&json!(QUEUE), &json!("warm"), &json!("done"))
    );
    assert_eq!(kept["reason"], "receiver defers cold");
    assert!(
        kept["finished_at"].is_string() && kept["created_by"].is_string(),
        "{kept}"
    );

    let (_, audit) = e.request("GET", "/api/v1/audit", None).await;
    let entry = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["action"] == "queue.move");
    let entry = entry.expect("audited");
    assert_eq!(
        (&entry["success"], &entry["target_id"]),
        (&json!(true), &json!(QUEUE)),
        "{entry}"
    );
}

#[tokio::test]
async fn messages_that_do_not_arrive_are_reported_and_counted_later() {
    let Some(e) = env().await else { return };
    let (status, r) = e.moved(json!({"queue": QUEUE, "target": "warm-1"})).await;
    assert_eq!(status, 400, "no rule sends to it: {r}");
    let (status, r) = e.moved(json!({"queue": QUEUE, "target": "warm-2"})).await;
    assert_eq!((status, &r["state"]), (200, &json!("incomplete")), "{r}");
    assert_eq!(
        (&r["found"], &r["arrived"], &r["unaccounted"]),
        (&json!(3), &json!(0), &json!(3))
    );
    let summary = r["summary"].as_str().unwrap();
    assert!(
        summary.contains("3 were not seen in the new queue"),
        "{summary}"
    );
    let (_, audit) = e.request("GET", "/api/v1/audit", None).await;
    let entry = audit["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["action"] == "queue.move");
    assert_eq!(entry.unwrap()["success"], false);
    assert_eq!(e.get(MOVES).await[0]["state"], "incomplete");
    // KumoMTA's log can be late.
    arrivals(e.h.db.pool()).await;
    let moves = e.get(MOVES).await;
    assert_eq!(
        (&moves[0]["state"], &moves[0]["arrived"]),
        (&json!("done"), &json!(3)),
        "{moves}"
    );
}

#[tokio::test]
async fn all_queues_of_a_provider_move_at_once() {
    let Some(mut e) = env().await else { return };
    e.with_arrivals();
    let (status, r) = e
        .moved(json!({"provider": "yahoo", "target": "warm"}))
        .await;
    assert_eq!((status, &r["state"]), (200, &json!("done")), "{r}");
    assert_eq!(
        (&r["source"], &r["found"], &r["arrived"]),
        (&json!("provider:yahoo"), &json!(3), &json!(3))
    );
    let names: Vec<_> = r["queues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| &q["queue"])
        .collect();
    assert_eq!(names, ["cold@yahoo.com", "cold@ymail.com"]);
    // The others stay.
    let (status, r) = e.moved(json!({"queue": QUEUE, "target": "warm"})).await;
    assert_eq!((status, &r["found"]), (200, &json!(3)), "{r}");
}

#[tokio::test]
async fn a_queue_is_not_moved_twice_at_once_and_siblings_are_not_taken_along() {
    let Some(e) = env().await else { return };
    // A move that is kept as running holds its queue.
    sqlx::query(
        "INSERT INTO queue_moves (id, source, target, created_by, queues)
         VALUES (gen_random_uuid(), $1, 'warm', 'other', ARRAY[$1])",
    )
    .bind(QUEUE)
    .execute(e.h.db.pool())
    .await
    .unwrap();
    let (status, r) = e.moved(json!({"queue": QUEUE, "target": "warm"})).await;
    assert_eq!(status, 409, "{r}");
    assert!(
        r.to_string().contains("a move is running for: cold@x.test"),
        "{r}"
    );

    // KumoMTA would take the mail of a campaign's queue along with the plain one.
    let repo = PgQueueRepository::new(e.h.db.pool().clone());
    let queue = |queue: &str| iris_core::queue::NodeQueue {
        queue: queue.into(),
        messages: 2,
        oldest_at: None,
        next_attempt_at: None,
        suspended: false,
    };
    let report = [queue("cold@s.test"), queue("news:cold@s.test")];
    iris_core::NodeQueueRepository::report(&repo, "n3", &report, Some(4))
        .await
        .unwrap();
    let (status, r) = e
        .moved(json!({"queue": "cold@s.test", "target": "warm"}))
        .await;
    assert_eq!(status, 400, "{r}");
    assert!(r.to_string().contains("news:cold@s.test"), "{r}");
}
