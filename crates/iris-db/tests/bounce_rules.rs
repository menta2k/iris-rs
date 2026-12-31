//! Spec 018 US3 — the operator's bounce rules and the failures they count. Requires dev
//! Postgres; skips if unreachable.

use iris_core::bounce_rule::{BounceRuleSettings, RuleAction};
use iris_core::{
    BounceRuleRepository, ErrorKind, IngestEffect, IngestRepository, NewMailRecord, NewSuppression,
};
use iris_db::{PgBounceRuleRepository, PgIngestRepository};
use iris_testkit::{base_database_url, TestDb};
use sqlx::PgPool;
use uuid::Uuid;

async fn setup() -> Option<(TestDb, PgBounceRuleRepository)> {
    if PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable");
        return None;
    }
    let db = TestDb::new().await;
    let repo = PgBounceRuleRepository::new(db.pool().clone());
    Some((db, repo))
}

fn rule(pattern: &str) -> BounceRuleSettings {
    BounceRuleSettings {
        pattern: pattern.into(),
        note: "why".into(),
        action: RuleAction::Suppress,
        min_attempts: 3,
        suppress_ttl: Some(3_600),
        enabled: true,
        cause: None,
    }
}

async fn order(repo: &PgBounceRuleRepository) -> Vec<(i32, String)> {
    let rules = repo.list().await.unwrap();
    rules
        .into_iter()
        .map(|r| (r.position, r.settings.pattern))
        .collect()
}

fn numbered(patterns: &[&str]) -> Vec<(i32, String)> {
    (1..).zip(patterns.iter().map(|p| p.to_string())).collect()
}

#[tokio::test]
async fn rules_keep_their_order_without_gaps() {
    let Some((_db, repo)) = setup().await else {
        return;
    };
    assert!(repo.list().await.unwrap().is_empty(), "none are built in");
    let a = repo.create(rule("aaa")).await.unwrap();
    // At the same time: each gets its own number.
    let (b, c) = tokio::join!(repo.create(rule("bbb")), repo.create(rule("bbb")));
    let (b, c) = (b.unwrap(), c.unwrap());
    assert_eq!(a.settings, rule("aaa"), "stored as given");

    repo.reorder(&[c.id, a.id, b.id]).await.unwrap();
    assert_eq!(order(&repo).await, numbered(&["bbb", "aaa", "bbb"]));
    for wrong in [
        vec![a.id],
        vec![a.id, b.id, b.id],
        vec![a.id, b.id, Uuid::new_v4()],
        vec![],
    ] {
        let err = repo.reorder(&wrong).await.unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Conflict);
    }
    repo.delete(c.id).await.unwrap();
    assert_eq!(order(&repo).await, numbered(&["aaa", "bbb"]));
    assert_eq!(
        repo.delete(c.id).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        repo.update(c.id, &c.settings, rule("x"))
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::NotFound
    );
}

struct Failures {
    ingest: PgIngestRepository,
    rule_id: Uuid,
}

impl Failures {
    fn record(id: &str, kind: &str) -> NewMailRecord {
        NewMailRecord {
            kumo_id: id.into(),
            kind: kind.into(),
            recipient: Some("A@x.test".into()),
            occurred_at: chrono::Utc::now(),
            ..Default::default()
        }
    }

    /// True if it suppressed the address.
    async fn fail(&self, id: &str) -> bool {
        let effect = IngestEffect::RuleBounce {
            rule_id: self.rule_id,
            threshold: 3,
            suppression: NewSuppression {
                address: "A@x.test".into(),
                mailclass: String::new(),
                reason: "rule: full".into(),
                source: "log".into(),
                ttl_secs: Some(3_600),
            },
        };
        let record = Self::record(id, "Bounce");
        self.ingest
            .ingest_mail(record, effect)
            .await
            .unwrap()
            .suppressed
    }

    async fn deliver(&self, id: &str) {
        let address = "a@X.test".to_string();
        let effect = IngestEffect::Delivered { address };
        let record = Self::record(id, "Delivery");
        self.ingest.ingest_mail(record, effect).await.unwrap();
    }
}

#[tokio::test]
async fn failures_count_until_a_delivery_or_a_changed_rule() {
    let Some((db, repo)) = setup().await else {
        return;
    };
    let made = repo.create(rule("full")).await.unwrap();
    let f = Failures {
        ingest: PgIngestRepository::new(db.pool().clone(), None),
        rule_id: made.id,
    };
    assert!(!f.fail("1").await && !f.fail("2").await);
    assert!(!f.fail("2").await, "the same message counts once");
    f.deliver("3").await;
    assert!(!f.fail("4").await && !f.fail("5").await);

    // A new note is no other rule, a new pattern is.
    let noted = BounceRuleSettings {
        note: "new".into(),
        ..rule("full")
    };
    let update = |old, new| repo.update(made.id, old, new);
    update(&made.settings, noted.clone()).await.unwrap();
    let lost = update(&made.settings, rule("lost")).await.unwrap_err();
    assert_eq!(lost.kind(), ErrorKind::Conflict, "somebody was faster");
    assert!(f.fail("6").await, "the third");
    assert!(!f.fail("7").await && !f.fail("8").await, "starts over");
    update(&noted, rule("quota")).await.unwrap();
    assert!(!f.fail("9").await);

    // Counting for a rule that was deleted meanwhile is no error.
    repo.delete(made.id).await.unwrap();
    for id in ["10", "11", "12"] {
        assert!(!f.fail(id).await);
    }
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM bounce_rule_counters")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(kept, 0);
}
