//! Spec 009 US1 — a bounce and its suppression are stored together or not at
//! all, once per event. Requires dev Postgres; skips if unreachable.

use iris_core::{IngestRepository, NewDsn, NewMailRecord, NewSuppression, SuppressionRepository};
use iris_db::{PgIngestRepository, PgSuppressionRepository};
use iris_testkit::{base_database_url, TestDb};
use sqlx::PgPool;

async fn db_or_skip() -> Option<TestDb> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    Some(TestDb::new().await)
}

fn bounce(id: &str, recipient: &str) -> NewMailRecord {
    NewMailRecord {
        kumo_id: id.into(),
        kind: "Bounce".into(),
        recipient: Some(recipient.into()),
        sender: None,
        from_header: None,
        domain: None,
        mailclass: None,
        classification: None,
        egress_source: None,
        diagnostic: None,
        response: Some("550 5.1.1 user unknown".into()),
        next_attempt: None,
        occurred_at: chrono::Utc::now(),
        size_bytes: None,
    }
}

fn suppression(address: &str) -> NewSuppression {
    NewSuppression {
        address: address.into(),
        mailclass: String::new(),
        reason: "hard-bounce".into(),
        source: "log".into(),
        ttl_secs: None,
    }
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn record_and_suppression_are_stored_together() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);

    let out = repo
        .ingest_mail(
            bounce("i-1", "Dead@Example.com"),
            Some(suppression("Dead@Example.com")),
        )
        .await
        .unwrap();
    assert!(out.inserted && out.suppressed);

    let list = PgSuppressionRepository::new(db.pool().clone(), None);
    let page = list.list(Default::default()).await.unwrap();
    assert_eq!(page.total, 1, "visible on the Suppressions page");
    assert_eq!(page.items[0].address, "Dead@Example.com");
    assert_eq!(page.items[0].source, "log");
    assert_eq!(
        count(db.pool(), "suppression_cache_sync").await,
        1,
        "the lookup is marked out of date in the same transaction"
    );
}

#[tokio::test]
async fn a_failed_suppression_leaves_no_record_behind() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);

    // Postgres text cannot hold a NUL, so the second statement fails.
    let res = repo
        .ingest_mail(
            bounce("i-2", "a@example.com"),
            Some(suppression("a\0@example.com")),
        )
        .await;
    let err = res.unwrap_err();
    assert_eq!(
        err.kind(),
        iris_core::ErrorKind::Validation,
        "data that can never be stored is a permanent error"
    );
    assert_eq!(count(db.pool(), "mail_records").await, 0);

    // The retry is therefore not mistaken for a duplicate.
    let out = repo
        .ingest_mail(
            bounce("i-2", "a@example.com"),
            Some(suppression("a@example.com")),
        )
        .await
        .unwrap();
    assert!(out.inserted && out.suppressed);
}

#[tokio::test]
async fn a_duplicate_changes_nothing() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let list = PgSuppressionRepository::new(db.pool().clone(), None);
    let send = || {
        repo.ingest_mail(
            bounce("i-3", "d@example.com"),
            Some(suppression("d@example.com")),
        )
    };

    send().await.unwrap();
    let id = list.list(Default::default()).await.unwrap().items[0].id;
    list.delete(id).await.unwrap(); // the operator removed it
    let again = send().await.unwrap(); // late redelivery

    assert!(!again.inserted && !again.suppressed);
    assert_eq!(
        count(db.pool(), "suppression_entries").await,
        0,
        "not brought back"
    );
    assert_eq!(count(db.pool(), "mail_records").await, 1);
}

#[tokio::test]
async fn concurrent_delivery_on_two_nodes_stores_one_row() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    for i in 0..25 {
        let mail = format!("race-{i}");
        let dsn = || NewDsn {
            stream_id: Some(format!("{i}-0")),
            raw: "x".into(),
            ..Default::default()
        };
        let (a, b, c, d) = tokio::join!(
            repo.ingest_mail(bounce(&mail, "r@example.com"), None),
            repo.ingest_mail(bounce(&mail, "r@example.com"), None),
            repo.ingest_dsn(dsn(), None),
            repo.ingest_dsn(dsn(), None),
        );
        assert!(
            a.unwrap().inserted ^ b.unwrap().inserted,
            "round {i}: one mail winner"
        );
        assert!(
            c.unwrap().inserted ^ d.unwrap().inserted,
            "round {i}: one dsn winner"
        );
    }
    assert_eq!(count(db.pool(), "mail_records").await, 25);
    assert_eq!(count(db.pool(), "dsn_messages").await, 25);
}

#[tokio::test]
async fn dsns_without_a_stream_id_are_never_duplicates() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    for _ in 0..2 {
        assert!(
            repo.ingest_dsn(NewDsn::default(), None)
                .await
                .unwrap()
                .inserted
        );
    }
    assert_eq!(count(db.pool(), "dsn_messages").await, 2);
}

/// Postgres refuses these for reasons other than a wrong data type. They would
/// be refused every time, so they must not be retried.
#[tokio::test]
async fn an_oversized_address_is_a_permanent_error() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    // Too large for an index entry, and random enough not to compress.
    let huge: String = (0..400).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    let err = repo
        .ingest_mail(bounce("i-big", "a@example.com"), Some(suppression(&huge)))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), iris_core::ErrorKind::Validation, "{err}");
}
