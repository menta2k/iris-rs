//! Spec 009 US4 — worker status of every node. Skips without Postgres.

use chrono::{DateTime, Duration, Utc};
use iris_core::{WorkerStatus, WorkerStatusRepository};
use iris_db::PgWorkerStatusRepository;
use iris_testkit::{base_database_url, TestDb};

async fn repo_or_skip() -> Option<(TestDb, PgWorkerStatusRepository)> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgWorkerStatusRepository::new(db.pool().clone());
    Some((db, repo))
}

fn worker(name: &str, state: &str, heartbeat_at: DateTime<Utc>) -> WorkerStatus {
    WorkerStatus {
        node_id: "n1".into(),
        worker: name.into(),
        state: state.into(),
        heartbeat_at,
        last_success_at: None,
        restarts: 2,
        last_error: Some("redis: refused".into()),
        started_at: heartbeat_at,
        stalled: false,
    }
}

#[tokio::test]
async fn a_node_replaces_only_its_own_workers() {
    let Some((_db, repo)) = repo_or_skip().await else {
        return;
    };
    let now = Utc::now();
    let both = [worker("a", "running", now), worker("b", "waiting", now)];
    repo.publish("n1", now, &both).await.unwrap();
    repo.publish("n2", now, &both[..1]).await.unwrap();
    // "b" no longer exists in the new version of n1.
    repo.publish("n1", now, &[worker("a", "waiting", now)])
        .await
        .unwrap();

    let all = repo.list().await.unwrap();
    let seen: Vec<_> = all
        .iter()
        .map(|w| (w.node_id.as_str(), w.worker.as_str(), w.state.as_str()))
        .collect();
    assert_eq!(seen, [("n1", "a", "waiting"), ("n2", "a", "running")]);
    assert_eq!(all[0].restarts, 2);
    assert_eq!(all[0].last_error.as_deref(), Some("redis: refused"));
}

#[tokio::test]
async fn a_silent_worker_is_stalled_unless_it_stopped() {
    let Some((_db, repo)) = repo_or_skip().await else {
        return;
    };
    let now = Utc::now();
    let ago = |secs| now - Duration::seconds(secs);
    let workers = [
        worker("fresh", "running", ago(50)),
        worker("hung", "running", ago(70)),
        worker("stopped", "stopped", ago(70)),
    ];
    repo.publish("n1", now, &workers).await.unwrap();
    let found = repo.list().await.unwrap();
    let stalled: Vec<_> = found.iter().map(|w| w.stalled).collect();
    assert_eq!(stalled, [false, true, false]);
}

/// Otherwise a node whose clock is a minute off always looks stalled.
#[tokio::test]
async fn the_clock_of_a_node_does_not_matter() {
    let Some((_db, repo)) = repo_or_skip().await else {
        return;
    };
    let clock = Utc::now() - Duration::hours(3);
    repo.publish("n1", clock, &[worker("a", "running", clock)])
        .await
        .unwrap();
    let found = repo.list().await.unwrap().remove(0);
    assert!(!found.stalled);
    assert!((Utc::now() - found.heartbeat_at).num_seconds().abs() < 30);
}

/// A removed node must not raise an alarm for ever.
#[tokio::test]
async fn nodes_are_forgotten_after_a_week() {
    let Some((_db, repo)) = repo_or_skip().await else {
        return;
    };
    let now = Utc::now();
    let old = worker("a", "running", now - Duration::days(8));
    repo.publish("gone", now, &[old]).await.unwrap();
    assert!(repo.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_error_text_that_does_not_fit_is_cut() {
    let Some((db, repo)) = repo_or_skip().await else {
        return;
    };
    let now = Utc::now();
    let long = WorkerStatus {
        last_error: Some(format!("{}\0", "é".repeat(600))),
        ..worker("a", "waiting", now)
    };
    repo.publish("n1", now, &[long]).await.unwrap();
    let error = repo.list().await.unwrap().remove(0).last_error.unwrap();
    assert_eq!(error.chars().count(), 500);
    assert_eq!(repo.pending_suppression_syncs().await.unwrap(), 0);
    sqlx::query("INSERT INTO suppression_cache_sync (address) VALUES ('a@b.c')")
        .execute(db.pool())
        .await
        .unwrap();
    assert_eq!(repo.pending_suppression_syncs().await.unwrap(), 1);
}
