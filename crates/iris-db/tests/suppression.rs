//! Spec 009 FR-005 — which suppression wins when two sources disagree, and when
//! the lookup is marked out of date. Requires dev Postgres; skips if unreachable.

use iris_core::entity::SuppressionEntry;
use iris_core::{NewSuppression, SuppressionRepository};
use iris_db::PgSuppressionRepository;
use iris_testkit::{base_database_url, TestDb};
use sqlx::PgPool;

const DAY: u64 = 86_400;

async fn setup() -> Option<(TestDb, PgSuppressionRepository)> {
    if PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgSuppressionRepository::new(db.pool().clone(), None);
    Some((db, repo))
}

fn entry(address: &str, source: &str, ttl_secs: Option<u64>) -> NewSuppression {
    NewSuppression {
        address: address.into(),
        mailclass: String::new(),
        reason: format!("because {source}"),
        source: source.into(),
        ttl_secs,
    }
}

fn days_left(e: &SuppressionEntry) -> Option<i64> {
    e.expires_at
        .map(|t| (t - chrono::Utc::now()).num_hours() / 24 + 1)
}

#[tokio::test]
async fn automatic_never_changes_an_active_manual_entry() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    repo.upsert(entry("m@example.com", "manual", Some(10 * DAY)))
        .await
        .unwrap();
    let e = repo
        .upsert(entry("m@example.com", "log", None))
        .await
        .unwrap();
    assert_eq!((e.source.as_str(), days_left(&e)), ("manual", Some(10)));
}

#[tokio::test]
async fn an_expired_entry_is_replaced_whoever_made_it() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    repo.upsert(entry("x@example.com", "manual", Some(DAY)))
        .await
        .unwrap();
    sqlx::query("UPDATE suppression_entries SET expires_at = now() - interval '1 day'")
        .execute(db.pool())
        .await
        .unwrap();
    let e = repo
        .upsert(entry("x@example.com", "log", Some(30 * DAY)))
        .await
        .unwrap();
    assert_eq!((e.source.as_str(), days_left(&e)), ("log", Some(30)));
}

#[tokio::test]
async fn between_automatic_entries_the_later_expiry_wins() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    let addr = "a@example.com";
    repo.upsert(entry(addr, "log", Some(30 * DAY)))
        .await
        .unwrap();

    let e = repo
        .upsert(entry(addr, "dsn", Some(5 * DAY)))
        .await
        .unwrap();
    assert_eq!(
        (e.source.as_str(), days_left(&e)),
        ("log", Some(30)),
        "not shortened"
    );
    let e = repo
        .upsert(entry(addr, "dsn", Some(60 * DAY)))
        .await
        .unwrap();
    assert_eq!(
        (e.source.as_str(), days_left(&e)),
        ("dsn", Some(60)),
        "extended"
    );
    let e = repo.upsert(entry(addr, "fbl", None)).await.unwrap();
    assert_eq!(
        (e.source.as_str(), days_left(&e)),
        ("fbl", None),
        "never beats a date"
    );
    let e = repo
        .upsert(entry(addr, "log", Some(30 * DAY)))
        .await
        .unwrap();
    assert_eq!(
        (e.source.as_str(), days_left(&e)),
        ("fbl", None),
        "stays permanent"
    );
}

#[tokio::test]
async fn an_operator_can_always_overwrite() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    repo.upsert(entry("o@example.com", "log", None))
        .await
        .unwrap();
    let e = repo
        .upsert(entry("o@example.com", "manual", Some(DAY)))
        .await
        .unwrap();
    assert_eq!((e.source.as_str(), days_left(&e)), ("manual", Some(1)));
}

/// The SMTP-time lookup is case-sensitive, so the spelling must survive.
#[tokio::test]
async fn automatic_addresses_keep_their_spelling() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    let e = repo
        .upsert(entry("  User@Example.COM ", "log", None))
        .await
        .unwrap();
    assert_eq!(e.address, "User@Example.COM");
}

#[tokio::test]
async fn every_change_renews_the_marker() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let version = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT version FROM suppression_cache_sync WHERE address = 'v@example.com'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap()
    };
    let e = repo
        .upsert(entry("v@example.com", "manual", None))
        .await
        .unwrap();
    let created = version().await;
    repo.delete(e.id).await.unwrap();
    assert!(
        version().await > created,
        "a delete marks the address again"
    );
}
