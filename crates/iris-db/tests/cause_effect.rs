//! Spec 037 — failures counted per cause: thresholds within a period, durations that grow,
//! watch only, and what is left alone. Requires dev Postgres; skips if unreachable.

use chrono::{DateTime, Duration, Utc};
use iris_core::cause::Cause;
use iris_core::cause_policy::{CauseCount, CausePolicy, CausePolicyRepository, Mode};
use iris_core::{
    IngestEffect, IngestRepository, NewMailRecord, NewSuppression, SuppressionRepository,
};
use iris_db::{PgCausePolicyRepository, PgIngestRepository, PgSuppressionRepository};
use iris_testkit::{base_database_url, TestDb};
use sqlx::{PgPool, Row};

const DAY: u32 = 86_400;

async fn db_or_skip() -> Option<TestDb> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    Some(TestDb::new().await)
}

fn record(id: &str, kind: &str, recipient: &str, at: DateTime<Utc>) -> NewMailRecord {
    NewMailRecord {
        kumo_id: id.into(),
        kind: kind.into(),
        recipient: Some(recipient.into()),
        response: Some("452 4.2.2 over quota".into()),
        occurred_at: at,
        cause: Some("mailbox_full".into()),
        ..Default::default()
    }
}

fn full(target: &str, threshold: u32, durations: &[u32]) -> CauseCount {
    CauseCount {
        cause: Cause::MailboxFull,
        target: target.into(),
        watch: false,
        threshold,
        period_secs: (threshold > 1).then_some(3 * DAY),
        durations: durations.to_vec(),
        source: "log".into(),
    }
}

fn effect(count: CauseCount) -> IngestEffect {
    IngestEffect::Cause {
        count,
        legacy: Box::new(IngestEffect::None),
    }
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Seconds until the entry of `address` ends; `None`: it does not end.
async fn remaining(pool: &PgPool, address: &str) -> Option<i64> {
    sqlx::query_scalar(
        "SELECT extract(epoch FROM expires_at - now())::bigint FROM suppression_entries
         WHERE address = $1",
    )
    .bind(address)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn end_suppression(pool: &PgPool) {
    sqlx::query("UPDATE suppression_entries SET expires_at = now() - interval '1 second'")
        .execute(pool)
        .await
        .unwrap();
}

/// A failed attempt of `address`, `hours_ago`.
async fn attempt(
    repo: &PgIngestRepository,
    key: &str,
    address: &str,
    hours_ago: i64,
    count: CauseCount,
) -> bool {
    let at = Utc::now() - Duration::hours(hours_ago);
    let rec = record(key, "TransientFailure", address, at);
    let out = repo.ingest_attempt(rec, key, effect(count)).await.unwrap();
    out.suppressed
}

#[tokio::test]
async fn the_first_failure_can_suppress_at_once() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let count_ = CauseCount {
        cause: Cause::MailboxMissing,
        ..full("Dead@Example.com", 1, &[30 * DAY])
    };
    let rec = record("i-1", "Bounce", "Dead@Example.com", Utc::now());
    let out = repo.ingest_mail(rec, effect(count_)).await.unwrap();
    assert!(out.inserted && out.suppressed);

    let list = PgSuppressionRepository::new(db.pool().clone(), None);
    let page = list.list(Default::default()).await.unwrap();
    assert_eq!(page.total, 1);
    let entry = &page.items[0];
    assert_eq!(entry.address, "Dead@Example.com", "as the client wrote it");
    assert_eq!(
        (entry.source.as_str(), entry.reason.as_str()),
        ("log", "mailbox does not exist")
    );
    let left = remaining(db.pool(), "Dead@Example.com").await.unwrap();
    assert!((30 * 86_400 - 60..=30 * 86_400).contains(&left), "{left}");
    assert_eq!(
        count(db.pool(), "cause_failures").await,
        0,
        "nothing to count"
    );
    assert_eq!(count(db.pool(), "suppression_cache_sync").await, 1);
}

#[tokio::test]
async fn a_threshold_counts_only_within_its_period() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let c = || full("a@x.test", 3, &[7 * DAY, 30 * DAY]);

    assert!(!attempt(&repo, "k1", "a@x.test", 80, c()).await);
    assert!(!attempt(&repo, "k2", "A@x.test", 2, c()).await);
    assert!(
        !attempt(&repo, "k3", "a@x.test", 1, c()).await,
        "the first is too old"
    );
    assert_eq!(count(db.pool(), "suppression_entries").await, 0);

    assert!(
        attempt(&repo, "k4", "a@x.test", 0, c()).await,
        "three in 72 hours"
    );
    let reason: String = sqlx::query_scalar("SELECT reason FROM suppression_entries")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(reason, "mailbox full (3 failures, step 1 of 2)");
    let left = remaining(db.pool(), "a@x.test").await.unwrap();
    assert!((7 * 86_400 - 60..=7 * 86_400).contains(&left), "{left}");
    assert_eq!(
        count(db.pool(), "cause_failures").await,
        0,
        "the count starts over"
    );
    assert_eq!(
        count(db.pool(), "mail_events").await,
        4,
        "each attempt is in Mail Logs"
    );
}

#[tokio::test]
async fn an_event_delivered_twice_counts_once() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let at = Utc::now();
    for _ in 0..3 {
        let rec = record("same", "TransientFailure", "a@x.test", at);
        let out = repo
            .ingest_attempt(rec, "same", effect(full("a@x.test", 2, &[DAY])))
            .await
            .unwrap();
        assert!(!out.suppressed);
    }
    assert_eq!(count(db.pool(), "cause_failures").await, 1);
    assert_eq!(count(db.pool(), "mail_events").await, 1);
}

#[tokio::test]
async fn each_suppression_lasts_longer_than_the_one_before() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let c = || full("a@x.test", 1, &[7 * DAY, 30 * DAY, 0]);
    let near = |left: i64, days: i64| (days * 86_400 - 60..=days * 86_400).contains(&left);

    assert!(attempt(&repo, "k1", "a@x.test", 0, c()).await);
    assert!(near(remaining(db.pool(), "a@x.test").await.unwrap(), 7));

    // Still suppressed: mail that was waiting fails again. Nothing changes.
    assert!(!attempt(&repo, "k1b", "a@x.test", 0, c()).await);
    assert!(near(remaining(db.pool(), "a@x.test").await.unwrap(), 7));

    end_suppression(db.pool()).await;
    assert!(attempt(&repo, "k2", "a@x.test", 0, c()).await);
    assert!(near(remaining(db.pool(), "a@x.test").await.unwrap(), 30));

    end_suppression(db.pool()).await;
    assert!(attempt(&repo, "k3", "a@x.test", 0, c()).await);
    assert_eq!(remaining(db.pool(), "a@x.test").await, None, "for good");

    // An operator let it out again: the last duration stays in use.
    end_suppression(db.pool()).await;
    assert!(attempt(&repo, "k4", "a@x.test", 0, c()).await);
    assert_eq!(remaining(db.pool(), "a@x.test").await, None);

    // A year without a suppression: from the start.
    end_suppression(db.pool()).await;
    sqlx::query("UPDATE cause_history SET last_at = now() - interval '366 days'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(attempt(&repo, "k5", "a@x.test", 0, c()).await);
    assert!(near(remaining(db.pool(), "a@x.test").await.unwrap(), 7));

    let repo = PgCausePolicyRepository::new(db.pool().clone());
    let steps: Vec<u32> = repo
        .events(10)
        .await
        .unwrap()
        .iter()
        .map(|e| e.step)
        .collect();
    assert_eq!(steps, [1, 3, 3, 2, 1], "the latest first");
}

#[tokio::test]
async fn watch_only_records_what_would_have_happened() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let c = || CauseCount {
        watch: true,
        ..full("a@x.test", 2, &[7 * DAY])
    };
    assert!(!attempt(&repo, "k1", "a@x.test", 1, c()).await);
    assert!(!attempt(&repo, "k2", "a@x.test", 0, c()).await);
    assert_eq!(count(db.pool(), "suppression_entries").await, 0);
    assert_eq!(count(db.pool(), "cause_history").await, 0);
    assert_eq!(
        count(db.pool(), "cause_failures").await,
        0,
        "the count starts over"
    );

    let causes = PgCausePolicyRepository::new(db.pool().clone());
    let events = causes.events(10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (
            events[0].target.as_str(),
            events[0].suppressed,
            events[0].failures
        ),
        ("a@x.test", false, 2)
    );
    let numbers = causes.numbers(7).await.unwrap();
    let of = |cause| {
        numbers
            .iter()
            .find(|(c, _)| *c == cause)
            .map(|(_, n)| *n)
            .unwrap_or_default()
    };
    let full_ = of(Cause::MailboxFull);
    assert_eq!((full_.failures, full_.suppressed, full_.would), (2, 0, 1));
    assert_eq!(of(Cause::MailboxMissing).failures, 0);
}

#[tokio::test]
async fn watch_leaves_the_judgement_of_before_in_force() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let watching = CauseCount {
        watch: true,
        ..full("a@x.test", 1, &[7 * DAY])
    };
    let legacy = IngestEffect::Suppress(NewSuppression {
        address: "a@x.test".into(),
        mailclass: String::new(),
        reason: "hard-bounce".into(),
        source: "log".into(),
        ttl_secs: None,
    });
    let rec = record("i-1", "Bounce", "a@x.test", Utc::now());
    let effect = IngestEffect::Cause {
        count: watching,
        legacy: Box::new(legacy),
    };
    let out = repo.ingest_mail(rec, effect).await.unwrap();
    assert!(out.suppressed);
    let reason: String = sqlx::query_scalar("SELECT reason FROM suppression_entries")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(reason, "hard-bounce");
    assert_eq!(
        count(db.pool(), "cause_events").await,
        1,
        "and it was watched"
    );
}

#[tokio::test]
async fn an_entry_made_by_hand_is_left_alone() {
    let Some(db) = db_or_skip().await else { return };
    let list = PgSuppressionRepository::new(db.pool().clone(), None);
    list.upsert(NewSuppression {
        address: "a@x.test".into(),
        mailclass: String::new(),
        reason: "asked by phone".into(),
        source: "manual".into(),
        ttl_secs: None,
    })
    .await
    .unwrap();
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    assert!(!attempt(&repo, "k1", "A@X.test", 0, full("A@X.test", 1, &[DAY])).await);
    let row = sqlx::query(
        "SELECT reason, source, expires_at IS NULL AS forever FROM suppression_entries",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("reason"), "asked by phone");
    assert_eq!(row.get::<String, _>("source"), "manual");
    assert!(row.get::<bool, _>("forever"));
    assert_eq!(count(db.pool(), "suppression_entries").await, 1);
    assert_eq!(count(db.pool(), "cause_events").await, 0);
}

#[tokio::test]
async fn a_delivery_forgets_the_failures() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let c = || full("a@x.test", 3, &[DAY]);
    assert!(!attempt(&repo, "k1", "a@x.test", 3, c()).await);
    assert!(!attempt(&repo, "k2", "a@x.test", 2, c()).await);
    assert!(
        !attempt(
            &repo,
            "o1",
            "other@x.test",
            2,
            full("other@x.test", 3, &[DAY])
        )
        .await
    );

    let delivered = record(
        "d-1",
        "Delivery",
        "A@x.test",
        Utc::now() - Duration::hours(1),
    );
    let effect = IngestEffect::Delivered {
        address: "A@x.test".into(),
    };
    repo.ingest_mail(delivered, effect).await.unwrap();
    assert_eq!(
        count(db.pool(), "cause_failures").await,
        1,
        "only the other address"
    );

    assert!(
        !attempt(&repo, "k3", "a@x.test", 0, c()).await,
        "one since the delivery"
    );
}

#[tokio::test]
async fn a_whole_domain_can_be_suppressed() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgIngestRepository::new(db.pool().clone(), None);
    let domain = CauseCount {
        cause: Cause::DomainMissing,
        ..full("@gone.test", 1, &[30 * DAY])
    };
    assert!(attempt(&repo, "k1", "someone@gone.test", 0, domain).await);
    let row = sqlx::query("SELECT address, reason FROM suppression_entries")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("address"), "@gone.test");
    assert_eq!(row.get::<String, _>("reason"), "domain does not exist");
    let marked: String = sqlx::query_scalar("SELECT address FROM suppression_cache_sync")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(marked, "@gone.test", "the policy looks this key up");

    // Every address of the domain is then suppressed, and says why.
    let suppressions = PgSuppressionRepository::new(db.pool().clone(), None);
    assert!(suppressions
        .is_suppressed("anyone@gone.test")
        .await
        .unwrap());
    assert!(!suppressions
        .is_suppressed("anyone@here.test")
        .await
        .unwrap());
    use iris_core::suppression_list::SuppressionDirectory;
    let found = suppressions
        .lookup("Anyone@Gone.test", false)
        .await
        .unwrap();
    assert_eq!(found.entries.len(), 1);
    assert_eq!(found.entries[0].address, "@gone.test");
}

#[tokio::test]
async fn what_is_too_old_to_matter_is_forgotten() {
    use iris_core::retention::RetentionRepository;
    let Some(db) = db_or_skip().await else { return };
    for (table, column, age) in [
        ("cause_failures", "at", "40 days"),
        ("cause_failures", "at", "2 days"),
        ("cause_history", "last_at", "13 months"),
        ("cause_history", "last_at", "2 months"),
    ] {
        let extra = if table == "cause_history" {
            ", step"
        } else {
            ""
        };
        let value = if table == "cause_history" { ", 1" } else { "" };
        sqlx::query(&format!(
            "INSERT INTO {table} (target, cause, {column}{extra})
             VALUES ('a-' || $1 || '@x.test', 'mailbox_full', now() - $1::interval{value})"
        ))
        .bind(age)
        .execute(db.pool())
        .await
        .unwrap();
    }
    for age in ["100 days", "5 days"] {
        sqlx::query(
            "INSERT INTO cause_events (at, cause, target, kind, failures)
             VALUES (now() - $1::interval, 'mailbox_full', 'a@x.test', 'would', 3)",
        )
        .bind(age)
        .execute(db.pool())
        .await
        .unwrap();
    }
    // Needs no confirmation: none of this is mail history.
    iris_db::PgRetentionRepository::new(db.pool().clone())
        .tidy()
        .await
        .unwrap();
    for table in ["cause_failures", "cause_history", "cause_events"] {
        assert_eq!(count(db.pool(), table).await, 1, "{table}");
    }
}

#[tokio::test]
async fn the_policies_start_as_planned_and_can_be_changed() {
    let Some(db) = db_or_skip().await else { return };
    let repo = PgCausePolicyRepository::new(db.pool().clone());
    let mut stored = repo.list().await.unwrap();
    let mut planned = CausePolicy::defaults();
    stored.sort_by_key(|p| p.cause);
    planned.sort_by_key(|p| p.cause);
    assert_eq!(stored, planned, "the migration and the code agree");

    let new = CausePolicy {
        cause: Cause::MailboxFull,
        mode: Mode::On,
        threshold: 5,
        period_secs: Some(7 * DAY),
        durations: vec![DAY, 0],
    };
    assert_eq!(repo.set(new.clone()).await.unwrap(), new);
    let again = repo.list().await.unwrap();
    assert_eq!(
        again.iter().find(|p| p.cause == Cause::MailboxFull),
        Some(&new)
    );
    assert_eq!(again.len(), 4);
}

/// An installation that does not suppress hard bounces keeps that.
#[tokio::test]
async fn the_upgrade_keeps_what_the_operator_chose() {
    let Some(db) = db_or_skip().await else { return };
    sqlx::query(
        "INSERT INTO global_settings (id, auto_suppress_hard_bounces, suppression_ttl_secs)
         VALUES (1, false, 0)
         ON CONFLICT (id) DO UPDATE SET auto_suppress_hard_bounces = false, suppression_ttl_secs = 0",
    )
    .execute(db.pool())
    .await
    .unwrap();
    // The statement of migration 0044 again, on these settings.
    sqlx::query("DELETE FROM cause_policies")
        .execute(db.pool())
        .await
        .unwrap();
    let migration = include_str!("../migrations/0044_suppression_causes.sql");
    let start = migration.find("INSERT INTO cause_policies").unwrap();
    let end = start + migration[start..].find(';').unwrap();
    sqlx::query(&migration[start..end])
        .execute(db.pool())
        .await
        .unwrap();

    let repo = PgCausePolicyRepository::new(db.pool().clone());
    let stored = repo.list().await.unwrap();
    let of = |cause| stored.iter().find(|p| p.cause == cause).unwrap();
    assert_eq!(of(Cause::MailboxMissing).mode, Mode::Off);
    assert_eq!(
        of(Cause::MailboxMissing).durations,
        [0],
        "for good, as it was"
    );
    assert_eq!(of(Cause::MailboxDisabled).mode, Mode::Off);
    assert_eq!(of(Cause::DomainMissing).mode, Mode::Watch);
    assert_eq!(of(Cause::MailboxFull).mode, Mode::Watch);
}
