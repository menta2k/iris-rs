//! Spec 038 — the setup of a sending domain in the database: one per domain, the rule the
//! wizard makes, tests and their fate, activation and abandoning. Requires dev Postgres.

use chrono::{Duration, Utc};
use iris_core::onboarding::{Choices, NewOnboardingTest, OnboardingRepository, OnboardingState};
use iris_core::{IngestEffect, IngestRepository, NewMailRecord};
use iris_db::{PgIngestRepository, PgOnboardingRepository};
use iris_testkit::{base_database_url, TestDb};
use sqlx::Row;

async fn db_or_skip() -> Option<TestDb> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    Some(TestDb::new().await)
}

const DOMAIN: &str = "new.example";

#[tokio::test]
async fn there_is_one_setup_per_domain_and_an_abandoned_one_starts_again() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgOnboardingRepository::new(db.pool().clone());
    let (first, made) = repo
        .start(DOMAIN, "a@example.test", "t1", true)
        .await
        .unwrap();
    assert!(made && first.created_dkim && first.state == OnboardingState::InProgress);
    let (again, made) = repo
        .start(DOMAIN, "b@example.test", "t2", false)
        .await
        .unwrap();
    assert!(!made);
    assert_eq!(
        (again.started_by.as_str(), again.test_token.as_str()),
        ("a@example.test", "t1")
    );
    assert_eq!(repo.list().await.unwrap().len(), 1);

    repo.abandon(DOMAIN, false).await.unwrap();
    let (new, made) = repo
        .start(DOMAIN, "b@example.test", "t2", false)
        .await
        .unwrap();
    assert!(made);
    assert_eq!(
        (new.state, new.test_token.as_str()),
        (OnboardingState::InProgress, "t2")
    );
    assert!(repo.get("other.example").await.unwrap().is_none());
}

#[tokio::test]
async fn choosing_a_group_makes_one_rule_that_is_off() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgOnboardingRepository::new(db.pool().clone());
    repo.start(DOMAIN, "a@example.test", "t1", true)
        .await
        .unwrap();
    let choices = Choices {
        pool: Some("bulk".into()),
        skipped: Some(vec!["dmarc".into()]),
        ..Choices::default()
    };
    let o = repo.choose(DOMAIN, choices).await.unwrap();
    assert_eq!(
        (o.pool.as_deref(), o.skipped.as_slice()),
        (Some("bulk"), &["dmarc".to_string()][..])
    );
    sqlx::query(
        "INSERT INTO routing_rules (priority, match_type, match_conditions, mailclass, egress_pool, name)
         VALUES (50, 'recipient_domain', '{}', 'default', 'x', 'old')",
    )
    .execute(db.pool())
    .await
    .unwrap();
    let rule = repo.set_rule(DOMAIN, "bulk").await.unwrap();
    assert_eq!(
        repo.set_rule(DOMAIN, "other").await.unwrap(),
        rule,
        "the same rule is changed"
    );
    let rows = sqlx::query("SELECT * FROM routing_rules WHERE name <> 'old'")
        .fetch_all(db.pool())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(r.get::<String, _>("match_type"), "sender_domain");
    assert_eq!(
        r.get::<Option<String>, _>("match_sender_domain").as_deref(),
        Some(DOMAIN)
    );
    assert_eq!(r.get::<String, _>("egress_pool"), "other");
    assert_eq!(r.get::<String, _>("name"), "From new.example");
    assert_eq!(
        r.get::<i32, _>("priority"),
        40,
        "before the rules that exist"
    );
    assert!(!r.get::<bool, _>("enabled"));
    // What is not given stays.
    let o = repo.choose(DOMAIN, Choices::default()).await.unwrap();
    assert_eq!(
        (o.pool.as_deref(), o.created_rule),
        (Some("bulk"), Some(rule))
    );
}

#[tokio::test]
async fn activation_switches_the_rule_on_and_extends_only_lists_that_exist() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgOnboardingRepository::new(db.pool().clone());
    let listener = |name: &'static str, port: i32, list: Vec<String>| {
        let pool = db.pool().clone();
        async move {
            sqlx::query_scalar::<_, uuid::Uuid>(
                "INSERT INTO listeners (name, port, allowed_from_domains) VALUES ($1,$2,$3) RETURNING id",
            )
            .bind(name)
            .bind(port)
            .bind(list)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let with_list = listener("with", 587, vec!["old.example".into()]).await;
    let open = listener("open", 2525, vec![]).await;
    let untouched = listener("other", 2526, vec!["old.example".into()]).await;
    repo.start(DOMAIN, "a@example.test", "t1", true)
        .await
        .unwrap();
    let choices = Choices {
        pool: Some("bulk".into()),
        listeners: Some(vec![with_list, open]),
        ..Choices::default()
    };
    repo.choose(DOMAIN, choices).await.unwrap();
    let rule = repo.set_rule(DOMAIN, "bulk").await.unwrap();

    let done = repo.activate(DOMAIN, "b@example.test").await.unwrap();
    assert_eq!(
        (done.rule, done.listeners.as_slice()),
        (Some(rule), &["with".to_string()][..])
    );
    let again = repo.activate(DOMAIN, "b@example.test").await.unwrap();
    assert!(again.listeners.is_empty(), "the domain is not listed twice");
    assert!(
        repo.abandon(DOMAIN, true).await.is_err(),
        "an active domain is not abandoned"
    );
    let list = |id| {
        let pool = db.pool().clone();
        async move {
            sqlx::query_scalar::<_, Vec<String>>(
                "SELECT allowed_from_domains FROM listeners WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    assert_eq!(list(with_list).await, ["old.example", DOMAIN]);
    assert!(list(open).await.is_empty());
    assert_eq!(list(untouched).await, ["old.example"]);
    let on: bool = sqlx::query_scalar("SELECT enabled FROM routing_rules WHERE id = $1")
        .bind(rule)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert!(on);
    let o = repo.get(DOMAIN).await.unwrap().unwrap();
    assert_eq!(
        (o.state, o.activated_by.as_deref()),
        (OnboardingState::Active, Some("b@example.test"))
    );
}

#[tokio::test]
async fn abandoning_removes_the_rule_only_when_asked() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgOnboardingRepository::new(db.pool().clone());
    let count = || {
        let pool = db.pool().clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM routing_rules")
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    repo.start(DOMAIN, "a@example.test", "t1", true)
        .await
        .unwrap();
    repo.set_rule(DOMAIN, "bulk").await.unwrap();
    repo.abandon(DOMAIN, false).await.unwrap();
    assert_eq!(count().await, 1);
    repo.abandon(DOMAIN, true).await.unwrap();
    assert_eq!(count().await, 0);
    assert_eq!(repo.get(DOMAIN).await.unwrap().unwrap().created_rule, None);
    assert!(repo.abandon("none.example", true).await.is_err());
}

#[tokio::test]
async fn the_fate_of_a_test_is_read_from_the_mail_log() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgOnboardingRepository::new(db.pool().clone());
    let ingest = PgIngestRepository::new(db.pool().clone(), None);
    repo.start(DOMAIN, "a@example.test", "t1", true)
        .await
        .unwrap();
    let sender = "onboarding-abc123@new.example";
    let new = NewOnboardingTest {
        domain: DOMAIN,
        sender,
        recipient: "me@example.org",
        node: "node-1",
        by: "a@example.test",
        pool: "bulk",
    };
    let test = repo.reserve_test(new, 2).await.unwrap();
    assert_eq!(test.pool, "bulk");
    let other = NewOnboardingTest {
        sender: "other@new.example",
        ..new
    };
    repo.reserve_test(other, 2).await.unwrap();
    let third = repo.reserve_test(new, 2).await.unwrap_err();
    assert_eq!(third.code, "TOO_MANY_TESTS");
    let unknown = NewOnboardingTest {
        domain: "none.example",
        ..new
    };
    assert!(repo.reserve_test(unknown, 2).await.is_err());
    assert_eq!(
        repo.fate(sender, test.sent_at).await.unwrap().status,
        "unknown"
    );

    let record = |id: &str, kind: &str, response: &str, secs: i64| NewMailRecord {
        kumo_id: id.into(),
        kind: kind.into(),
        sender: Some("Onboarding-ABC123@new.example".into()),
        recipient: Some("me@example.org".into()),
        response: Some(response.into()),
        egress_source: Some("vmta-1".into()),
        occurred_at: Utc::now() + Duration::seconds(secs),
        ..Default::default()
    };
    ingest
        .ingest_event(record("m1", "Reception", "", 0), "m1-r")
        .await
        .unwrap();
    assert_eq!(
        repo.fate(sender, test.sent_at).await.unwrap().status,
        "accepted"
    );
    let attempt = NewMailRecord {
        cause: Some("temporary".into()),
        ..record("m1", "TransientFailure", "451 try later", 1)
    };
    ingest.ingest_event(attempt, "m1-t").await.unwrap();
    let fate = repo.fate(sender, test.sent_at).await.unwrap();
    assert_eq!(
        (fate.status.as_str(), fate.cause.as_deref()),
        ("deferred", Some("temporary"))
    );
    ingest
        .ingest_mail(record("m1", "Delivery", "250 ok", 2), IngestEffect::None)
        .await
        .unwrap();
    let fate = repo.fate(sender, test.sent_at).await.unwrap();
    assert_eq!(
        (
            fate.status.as_str(),
            fate.source.as_deref(),
            fate.answer.as_deref()
        ),
        ("delivered", Some("vmta-1"), Some("250 ok"))
    );
    assert!(fate.delivered());
    // An older message of the same sender is not this test.
    assert_eq!(
        repo.fate(sender, Utc::now() + Duration::hours(1))
            .await
            .unwrap()
            .status,
        "unknown"
    );
    assert_eq!(repo.tests(DOMAIN, 10).await.unwrap().len(), 2);
    // Started again after it was abandoned, the earlier tests prove nothing.
    repo.abandon(DOMAIN, false).await.unwrap();
    assert!(repo.activate(DOMAIN, "a@example.test").await.is_err());
    assert!(repo.choose(DOMAIN, Choices::default()).await.is_err());
    let (again, _) = repo
        .start(DOMAIN, "a@example.test", "t2", false)
        .await
        .unwrap();
    assert!(again.created_dkim, "the key the wizard made stays its own");
    assert!(repo.tests(DOMAIN, 10).await.unwrap().is_empty());
}
