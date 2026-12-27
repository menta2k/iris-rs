//! Spec 014: queues, suspensions and commands in Postgres.

use chrono::{Duration, Utc};
use iris_core::queue::{
    NewSuspension, NodeQueue, NodeQueueRepository, QueueCommandKind, QueueFilter, QueueRow,
};
use iris_core::QueueRepository;
use iris_db::PgQueueRepository;
use iris_testkit::{base_database_url, TestDb};

struct Env {
    db: TestDb,
    repo: PgQueueRepository,
}

fn queue(name: &str, messages: i64) -> NodeQueue {
    NodeQueue {
        queue: name.into(),
        messages,
        oldest_at: Some(Utc::now() - Duration::minutes(messages)),
        next_attempt_at: None,
        suspended: false,
    }
}

impl Env {
    async fn new() -> Option<Self> {
        if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
            eprintln!("skipping: Postgres not reachable");
            return None;
        }
        let db = TestDb::new().await;
        Some(Self {
            repo: PgQueueRepository::new(db.pool().clone()),
            db,
        })
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }

    async fn rows(&self, node: Option<&str>) -> Vec<QueueRow> {
        let filter = QueueFilter {
            node_id: node.map(Into::into),
            search: None,
        };
        self.repo.list(&filter, 50, 0).await.unwrap().rows
    }

    async fn suspend(&self, node: Option<&str>, minutes: Option<i64>) {
        let suspension = NewSuspension {
            queue: "a".into(),
            node_id: node.map(Into::into),
            until: minutes.map(|m| Utc::now() + Duration::minutes(m)),
            reason: String::new(),
            created_by: "me".into(),
        };
        self.repo.suspend(suspension).await.unwrap();
    }

    async fn wanted(&self, node: &str) -> usize {
        self.repo.wanted(node).await.unwrap().len()
    }
}

#[tokio::test]
async fn nodes_are_added_up_and_old_numbers_marked() {
    let Some(e) = Env::new().await else { return };
    e.repo
        .report("n1", &[queue("a", 3), queue("b", 1)], Some(0))
        .await
        .unwrap();
    e.repo
        .report("n2", &[queue("a", 4)], Some(0))
        .await
        .unwrap();
    let rows = e.rows(None).await;
    assert_eq!(
        (rows[0].name.as_str(), rows[0].messages, rows[0].nodes.len()),
        ("a", 7, 2)
    );
    assert!(rows[0].oldest_at.unwrap() < Utc::now() - Duration::minutes(3));
    let filtered = &e.rows(Some("n2")).await[0];
    assert_eq!((filtered.messages, filtered.nodes.len()), (4, 2));
    // A report replaces the one before.
    e.repo.report("n1", &[], Some(0)).await.unwrap();
    assert_eq!(e.rows(None).await.len(), 1);
    e.repo.report_error("n2", "refused").await.unwrap();
    e.exec(
        "UPDATE node_queue_state SET seen_at = now() - interval '61 seconds' WHERE node_id = 'n2'",
    )
    .await;
    let nodes = e.repo.nodes().await.unwrap();
    assert_eq!((nodes[0].stale, nodes[1].stale), (false, true));
    assert_eq!(nodes[1].error.as_deref(), Some("refused"));
    assert_eq!(e.rows(None).await[0].messages, 4, "the last numbers stay");
}

#[tokio::test]
async fn growth_needs_a_report_an_hour_ago() {
    let Some(e) = Env::new().await else { return };
    e.repo
        .report("n1", &[queue("a", 10), queue("new", 2)], Some(0))
        .await
        .unwrap();
    assert_eq!(e.rows(None).await[0].growth_1h, None);
    e.exec("UPDATE node_queue_history SET at = at - interval '1 hour', messages = 4")
        .await;
    e.exec("DELETE FROM node_queue_history WHERE queue = 'new'")
        .await;
    let rows = e.rows(None).await;
    assert_eq!((rows[0].growth_1h, rows[1].growth_1h), (Some(6), Some(2)));
    e.repo
        .report("n2", &[queue("a", 1)], Some(0))
        .await
        .unwrap();
    assert_eq!(
        e.rows(None).await[0].growth_1h,
        None,
        "unknown for the new node"
    );
    assert_eq!(e.rows(Some("n1")).await[0].growth_1h, Some(6));
}

#[tokio::test]
async fn a_suspension_can_be_for_all_nodes_or_one() {
    let Some(e) = Env::new().await else { return };
    for node in ["n1", "n2"] {
        e.repo.report(node, &[], Some(0)).await.unwrap();
    }
    e.suspend(None, None).await;
    let rows = e.rows(None).await;
    assert_eq!(
        (rows[0].status.as_str(), rows[0].messages),
        ("suspended", 0)
    );
    assert_eq!(rows[0].suspension.as_ref().unwrap().by, "me");
    let before = e.repo.wanted("n1").await.unwrap()[0].id;
    // It stays on the others.
    assert!(e.repo.resume("a", Some("n1")).await.unwrap());
    assert_eq!((e.wanted("n1").await, e.wanted("n2").await), (0, 1));
    assert_eq!(e.rows(None).await[0].nodes.len(), 1);
    assert_eq!(e.wanted("n3").await, 1, "also for a node that is added");
    e.suspend(Some("n1"), Some(5)).await;
    assert_eq!(e.rows(None).await[0].status, "suspended");
    e.suspend(None, Some(5)).await;
    let wanted = e.repo.wanted("n1").await.unwrap();
    assert!(wanted.len() == 1 && wanted[0].id != before && wanted[0].until.is_some());
    e.suspend(None, Some(-1)).await;
    assert_eq!(
        (e.wanted("n1").await, e.rows(None).await.len()),
        (0, 0),
        "over"
    );
    e.suspend(None, None).await;
    assert!(e.repo.resume("a", None).await.unwrap());
    assert_eq!(e.wanted("n2").await, 0);
    assert!(!e.repo.resume("a", None).await.unwrap(), "nothing to end");
}

#[tokio::test]
async fn resuming_one_node_does_not_resume_another() {
    let Some(e) = Env::new().await else { return };
    for node in ["n1", "n2"] {
        e.repo.report(node, &[], Some(0)).await.unwrap();
    }
    e.suspend(None, None).await;
    e.suspend(Some("n2"), Some(-1)).await; // was short, and is over
    e.repo.resume("a", Some("n1")).await.unwrap();
    assert_eq!((e.wanted("n1").await, e.wanted("n2").await), (0, 1));
    e.repo.resume("a", Some("n2")).await.unwrap();
    assert_eq!(e.wanted("n3").await, 0, "resumed everywhere is over");
    assert!(e.rows(None).await.is_empty());
}

#[tokio::test]
async fn a_queue_that_drained_on_a_node_counts_for_growth() {
    let Some(e) = Env::new().await else { return };
    e.repo
        .report("n1", &[queue("a", 100)], Some(0))
        .await
        .unwrap();
    e.repo
        .report("n2", &[queue("a", 10)], Some(0))
        .await
        .unwrap();
    e.exec("UPDATE node_queue_history SET at = at - interval '1 hour'")
        .await;
    e.repo.report("n1", &[], Some(0)).await.unwrap();
    assert_eq!(e.rows(None).await[0].growth_1h, Some(-100));
}

#[tokio::test]
async fn only_a_silent_node_is_forgotten() {
    let Some(e) = Env::new().await else { return };
    e.repo
        .report("old", &[queue("a", 1)], Some(0))
        .await
        .unwrap();
    assert!(!e.repo.forget_node("old").await.unwrap());
    e.exec("UPDATE node_queue_state SET tried_at = now() - interval '2 minutes'")
        .await;
    assert!(e.repo.forget_node("old").await.unwrap());
    assert!(e.rows(None).await.is_empty());
}

#[tokio::test]
async fn a_command_is_given_out_once_and_not_late() {
    let Some(e) = Env::new().await else { return };
    let nodes = ["n1".to_string(), "n2".to_string()];
    let send = || e.repo.send(&nodes, QueueCommandKind::Bounce, "a", "me");
    let ids = send().await.unwrap();
    let (one, two) = tokio::join!(e.repo.claim("n1"), e.repo.claim("n1"));
    let taken = [one.unwrap(), two.unwrap()];
    assert_eq!(taken.iter().flatten().count(), 1);
    let command = taken.into_iter().flatten().next().unwrap();
    assert_eq!(
        (command.kind, command.queue.as_str()),
        (QueueCommandKind::Bounce, "a")
    );
    e.repo
        .finish(command.id, false, &"x".repeat(900))
        .await
        .unwrap();
    e.repo.expire(&ids).await.unwrap();
    let results = e.repo.results(&ids).await.unwrap();
    assert_eq!(
        (results[0].state.as_str(), results[1].state.as_str()),
        ("failed", "expired")
    );
    assert_eq!(results[0].result.as_ref().unwrap().len(), 500);
    assert_eq!(e.repo.claim("n2").await.unwrap(), None);
    send().await.unwrap();
    e.exec("UPDATE node_commands SET created_at = now() - interval '61 seconds'")
        .await;
    assert_eq!(e.repo.claim("n2").await.unwrap(), None);
}

#[tokio::test]
async fn answers_are_grouped() {
    let Some(e) = Env::new().await else { return };
    e.exec(
        "INSERT INTO mail_events (event_key, occurred_at, kumo_id, type, recipient, queue, response)
         SELECT 'k' || n, now() - n * interval '1 minute', 'm', 'TransientFailure', 'r', q, r
         FROM (VALUES (1, 'a', '451 <x1@y.test> later'), (2, 'a', '451 <x2@y.test> later'),
                      (3, 'a', '421 busy'),
                      (5, 'a', '451 4.4.4 KumoMTA internal: scheduled queue is suspended: x'), (4, 'b', '421 other')) v(n, q, r)",
    )
    .await;
    let errors = e.repo.errors("a").await.unwrap();
    assert_eq!((errors.len(), errors[0].count), (2, 2));
    assert!(
        !errors[0].response.contains("y.test"),
        "{}",
        errors[0].response
    );
}
