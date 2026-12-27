//! Retention against TimescaleDB (spec 010 US5).

use std::time::{Duration, Instant};

use iris_core::{ErrorKind, RetentionRepository, RetentionResult};
use iris_db::PgRetentionRepository;
use iris_testkit::TestDb;
use sqlx::PgPool;

async fn setup() -> Option<(TestDb, PgRetentionRepository)> {
    let reachable = PgPool::connect(&iris_testkit::base_database_url()).await;
    if reachable.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgRetentionRepository::new(db.pool().clone());
    Some((db, repo))
}

/// One record a day for `days` days.
async fn fill(pool: &PgPool, days: i32) {
    sqlx::query(
        "INSERT INTO mail_records (occurred_at, kumo_id, type)
         SELECT now() - make_interval(days => i), 'm' || i, 'Delivery'
         FROM generate_series(0, $1 - 1) i",
    )
    .bind(days)
    .execute(pool)
    .await
    .unwrap();
}

async fn count(pool: &PgPool, older_than_days: i32) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM mail_records WHERE occurred_at < now() - make_interval(days => $1)",
    )
    .bind(older_than_days)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn of<'a>(results: &'a [RetentionResult], table: &str) -> &'a RetentionResult {
    results.iter().find(|r| r.table == table).unwrap()
}

#[tokio::test]
async fn old_data_is_deleted_and_the_rest_is_kept() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let pool = db.pool();
    fill(pool, 60).await;
    repo.upsert("mail_records", 10, 30).await.unwrap();

    let results = repo.run().await.unwrap();
    let r = of(&results, "mail_records");
    assert_eq!(r.error, None);
    assert!(r.dropped >= 3 && r.compressed >= 1, "{r:?}");
    assert_eq!(count(pool, 37).await, 0, "a chunk covers 7 days");
    assert_eq!(
        count(pool, 0).await - count(pool, 30).await,
        30,
        "all newer ones"
    );

    let state = repo.state().await.unwrap();
    assert!(state.last_run_at.is_some());
    let recorded = state.last_result.unwrap();
    let mut recorded = recorded.as_array().unwrap().iter();
    let mail = recorded.find(|r| r["table"] == "mail_records").unwrap();
    assert_eq!(mail["dropped"], r.dropped);
    let again = repo.run().await.unwrap();
    let again = of(&again, "mail_records");
    assert_eq!((again.dropped, again.compressed), (0, 0));
}

#[tokio::test]
async fn nothing_is_deleted_before_it_is_confirmed() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    fill(db.pool(), 60).await;
    repo.upsert("mail_records", 10, 30).await.unwrap();
    sqlx::query("UPDATE retention_state SET confirmed_at = NULL")
        .execute(db.pool())
        .await
        .unwrap();

    assert_eq!(repo.run().await.unwrap_err().kind(), ErrorKind::Conflict);
    assert_eq!(count(db.pool(), -1).await, 60);
    repo.confirm().await.unwrap();
    let first = repo.state().await.unwrap().confirmed_at;
    repo.confirm().await.unwrap();
    assert_eq!(repo.state().await.unwrap().confirmed_at, first);
    assert!(of(&repo.run().await.unwrap(), "mail_records").dropped > 0);
}

#[tokio::test]
async fn zero_from_an_old_version_means_never() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    fill(db.pool(), 60).await;
    sqlx::query(
        "INSERT INTO retention_policies (table_name, compress_after_days, drop_after_days)
         VALUES ('mail_records', 0, 0), ('users', 1, 1)",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let results = repo.run().await.unwrap();
    assert!(results.iter().all(|r| r.table != "users"));
    let r = of(&results, "mail_records");
    assert_eq!((r.dropped, r.compressed), (0, 0));
    assert_eq!(count(db.pool(), -1).await, 60);
    assert!(repo.upsert("users", 1, 2).await.is_err());
}

#[tokio::test]
async fn every_table_can_be_compressed_and_a_failure_is_reported() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    for sql in [
        "INSERT INTO mail_records (occurred_at, kumo_id, type) VALUES (now() - interval '40 days', 'x', 'Bounce')",
        "INSERT INTO audit_entries (occurred_at, action, success) VALUES (now() - interval '40 days', 'x', true)",
        "INSERT INTO worker_error_logs (occurred_at, worker, error) VALUES (now() - interval '40 days', 'x', 'x')",
        "INSERT INTO rspamd_filter_results (occurred_at, message_id) VALUES (now() - interval '40 days', 'x')",
        "INSERT INTO mail_events (occurred_at, event_key, kumo_id, type) VALUES (now() - interval '40 days', 'x', 'x', 'Reception')",
    ] {
        sqlx::query(sql).execute(db.pool()).await.unwrap();
    }
    for table in iris_core::RETENTION_TABLES {
        repo.upsert(table, 7, 90).await.unwrap();
    }
    for r in repo.run().await.unwrap() {
        assert_eq!((r.compressed, &r.error), (1, &None), "{r:?}");
    }

    sqlx::query("ALTER TABLE worker_error_logs RENAME TO gone")
        .execute(db.pool())
        .await
        .unwrap();
    let results = repo.run().await.unwrap();
    let failed: Vec<_> = results.iter().filter(|r| r.error.is_some()).collect();
    assert_eq!((results.len(), failed.len()), (5, 1));
    assert_eq!(failed[0].table, "worker_error_logs");
}

/// Compressed records have no index on their id, and every new record is looked up.
#[tokio::test]
async fn compression_does_not_slow_down_recording() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let pool = db.pool();
    sqlx::query(
        "INSERT INTO mail_records (occurred_at, kumo_id, type)
         SELECT now() - interval '15 days' - i * interval '2 seconds', md5(i::text), 'Delivery'
         FROM generate_series(1, 400000) i",
    )
    .execute(pool)
    .await
    .unwrap();
    repo.upsert("mail_records", 7, 90).await.unwrap();
    assert!(of(&repo.run().await.unwrap(), "mail_records").compressed >= 1);

    let mut conn = pool.acquire().await.unwrap();
    let started = Instant::now();
    for i in 0..200 {
        let new: bool = sqlx::query_scalar("SELECT mail_record_is_new($1, now())")
            .bind(format!("new-{i}"))
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert!(new);
    }
    let took = started.elapsed();
    assert!(took < Duration::from_millis(600), "{took:?} for 200");
    let known: bool = sqlx::query_scalar(
        "SELECT mail_record_is_new(kumo_id, occurred_at) FROM mail_records
         WHERE occurred_at < now() - interval '20 days' LIMIT 1",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert!(!known, "a compressed record is still recognised");
}
