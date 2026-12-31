//! T062 / spec 009 US1 — the log ingestor stores each record once and suppresses
//! only for the recipient's own fault.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::{
    DomainError, DomainResult, IngestEffect, IngestOutcome, IngestRepository, NewDsn,
    NewMailRecord, NewSuppression,
};
use iris_testkit::FakeSettings;
use iris_workers::{LogIngestor, SettingsProvider};
use serde_json::json;

/// Stores each id once, with its suppression.
#[derive(Default)]
struct FakeRepo {
    seen: Mutex<HashSet<String>>,
    suppressed: Mutex<Vec<NewSuppression>>,
    /// Addresses a delivery was counted for.
    delivered: Mutex<Vec<String>>,
    /// Types of the events, which are stored apart from results.
    events: Mutex<Vec<(String, String)>>,
}

#[async_trait]
impl IngestRepository for FakeRepo {
    async fn message_recipient(&self, _: &str) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn ingest_mail(
        &self,
        rec: NewMailRecord,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        let inserted = self.seen.lock().unwrap().insert(rec.kumo_id);
        if let IngestEffect::Delivered { address } = &effect {
            self.delivered.lock().unwrap().push(address.clone());
        }
        let suppression = match effect {
            IngestEffect::Suppress(s) => Some(s),
            _ => None,
        };
        let suppressed = inserted && suppression.is_some();
        if inserted {
            self.suppressed.lock().unwrap().extend(suppression);
        }
        Ok(IngestOutcome {
            inserted,
            suppressed,
        })
    }
    async fn ingest_event(&self, rec: NewMailRecord, key: &str) -> DomainResult<bool> {
        let event = (rec.kind, key.to_string());
        let mut events = self.events.lock().unwrap();
        let new = !events.contains(&event);
        if new {
            events.push(event);
        }
        Ok(new)
    }
    async fn ingest_attempt(
        &self,
        rec: NewMailRecord,
        key: &str,
        _: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        let inserted = self.ingest_event(rec, key).await?;
        Ok(IngestOutcome {
            inserted,
            suppressed: false,
        })
    }
    async fn ingest_dsn(&self, _: NewDsn, _: IngestEffect) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
}

fn bounce(id: &str, recipient: &str, response: &str) -> serde_json::Value {
    json!({ "type": "Bounce", "id": id, "recipient": recipient, "response": response })
}

fn settings(s: GlobalSettings) -> Arc<SettingsProvider> {
    Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(s))))
}

const UNKNOWN_USER: &str = "550 5.1.1 user unknown";

#[tokio::test]
async fn persists_idempotently_on_kumo_id() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let rec = json!({ "type": "Delivery", "id": "dup-1", "recipient": "a@b.c" });
    assert!(ing.ingest(&rec).await.unwrap().inserted);
    assert!(!ing.ingest(&rec).await.unwrap().inserted, "redelivery");
}

#[tokio::test]
async fn a_rejection_for_the_recipients_fault_suppresses_once() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let rec = bounce("b-1", "dead@bad.example", UNKNOWN_USER);

    assert!(ing.ingest(&rec).await.unwrap().suppressed);
    assert!(!ing.ingest(&rec).await.unwrap().suppressed, "redelivery");

    let made = repo.suppressed.lock().unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].address, "dead@bad.example");
    assert_eq!(
        (made[0].reason.as_str(), made[0].source.as_str()),
        ("hard-bounce", "log")
    );
}

/// Spec 042: a mailbox of an own inbound route that its server refuses is not a
/// recipient to stop sending to.
#[tokio::test]
async fn a_refused_mailbox_of_an_own_route_is_not_suppressed() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    for (id, queue) in [("r-1", "iris_route_0"), ("r-2", "bulk@iris_route_3")] {
        let mut rec = bounce(id, "ghost@example.test", UNKNOWN_USER);
        rec["queue"] = queue.into();
        rec["peer_address"] = json!({ "name": "mail.internal", "addr": "10.0.0.5" });
        let out = ing.ingest(&rec).await.unwrap();
        assert!(out.inserted && !out.suppressed, "{queue}");
    }
    assert!(repo.suppressed.lock().unwrap().is_empty());
}

/// A delivery into an own mailbox does not clear what is known about sending elsewhere.
#[tokio::test]
async fn a_delivery_of_an_own_route_changes_nothing_for_the_address() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let delivery = |id: &str, queue: &str| json!({ "type": "Delivery", "id": id, "recipient": "a@b.c", "queue": queue });
    ing.ingest(&delivery("d-1", "iris_route_0")).await.unwrap();
    assert!(repo.delivered.lock().unwrap().is_empty());
    ing.ingest(&delivery("d-2", "b.c")).await.unwrap();
    assert_eq!(*repo.delivered.lock().unwrap(), ["a@b.c"]);
}

/// FR-018: a blocklisted IP or an unclear reason must not suppress the reader.
#[tokio::test]
async fn other_rejections_are_recorded_but_do_not_suppress() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    for (i, response) in [
        "550 5.7.1 blocked using zen.spamhaus.org",
        "552 5.2.2 mailbox full",
        "",
    ]
    .into_iter()
    .enumerate()
    {
        let out = ing
            .ingest(&bounce(&format!("s-{i}"), "ok@example.com", response))
            .await
            .unwrap();
        assert!(out.inserted && !out.suppressed, "{response}");
    }
    // A delivery that mentions such words is not a bounce at all.
    let ok =
        json!({ "type": "Delivery", "id": "d", "recipient": "a@b.c", "response": UNKNOWN_USER });
    assert!(!ing.ingest(&ok).await.unwrap().suppressed);
    assert!(repo.suppressed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn auto_suppress_can_be_disabled() {
    let repo = Arc::new(FakeRepo::default());
    let off = settings(GlobalSettings {
        auto_suppress_hard_bounces: false,
        ..Default::default()
    });
    let ing = LogIngestor::new(repo.clone(), off);
    let out = ing
        .ingest(&bounce("b-3", "x@y.z", UNKNOWN_USER))
        .await
        .unwrap();
    assert!(out.inserted && !out.suppressed);
    assert!(repo.suppressed.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_record_without_an_id_is_a_permanent_error() {
    let ing = LogIngestor::new(
        Arc::new(FakeRepo::default()),
        settings(GlobalSettings::default()),
    );
    let err = ing
        .ingest(&json!({ "type": "Delivery" }))
        .await
        .unwrap_err();
    assert_eq!(err.kind(), iris_core::ErrorKind::Validation);
}

// Spec 004 US3 / FR-021: both log transports put the same bytes, the output of
// `message:get_data()`, in the `record` field, so they ingest identically.
#[tokio::test]
async fn redis_direct_record_ingests_identically_to_http_path() {
    let repo = Arc::new(FakeRepo::default());
    let ing = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let record_field = r#"{"type":"Bounce","id":"xport-1","recipient":"gone@dead.example","response":{"code":550,"enhanced_code":{"class":5,"subject":1,"detail":1},"content":"no such user"}}"#;
    let value: serde_json::Value = serde_json::from_str(record_field).unwrap();
    let out = ing.ingest(&value).await.unwrap();
    assert!(out.inserted && out.suppressed);
}

/// Spec 012 FR-004: stored as the result, they would hide the real one.
#[tokio::test]
async fn what_happens_before_the_result_is_stored_apart() {
    let repo = Arc::new(FakeRepo::default());
    let ingestor = LogIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let record = |kind: &str, attempt: i64| {
        json!({ "type": kind, "id": "m", "recipient": "a@b.c", "timestamp": 1_798_329_600,
                "num_attempts": attempt, "response": "550 5.1.1 user unknown" })
    };
    for r in [
        record("Reception", 0),
        record("TransientFailure", 0),
        record("TransientFailure", 1),
        record("AdminRebind", 1),
    ] {
        assert!(ingestor.ingest(&r).await.unwrap().inserted);
        assert!(!ingestor.ingest(&r).await.unwrap().inserted, "again");
    }
    assert!(repo.seen.lock().unwrap().is_empty());
    assert!(
        ingestor
            .ingest(&record("Delivery", 2))
            .await
            .unwrap()
            .inserted
    );
    assert_eq!(repo.events.lock().unwrap().len(), 4);
    assert!(repo.suppressed.lock().unwrap().is_empty());
}

/// Spec 018 FR-006: the operator's rule decides before Iris does.
#[tokio::test]
async fn an_own_rule_decides_first() {
    use iris_core::bounce_rule::{BounceRuleSettings, RuleAction};
    use iris_core::{BounceRule, BounceRuleRepository};

    struct Rules(Vec<BounceRule>);
    #[async_trait]
    impl BounceRuleRepository for Rules {
        async fn list(&self) -> DomainResult<Vec<BounceRule>> {
            Ok(self.0.clone())
        }
        async fn create(&self, _: BounceRuleSettings) -> DomainResult<BounceRule> {
            unreachable!()
        }
        async fn update(
            &self,
            _: uuid::Uuid,
            _: &BounceRuleSettings,
            _: BounceRuleSettings,
        ) -> DomainResult<BounceRule> {
            unreachable!()
        }
        async fn delete(&self, _: uuid::Uuid) -> DomainResult<()> {
            unreachable!()
        }
        async fn reorder(&self, _: &[uuid::Uuid]) -> DomainResult<()> {
            unreachable!()
        }
    }
    let rule = |position, pattern: &str, action| BounceRule {
        id: uuid::Uuid::nil(),
        position,
        settings: BounceRuleSettings {
            pattern: pattern.into(),
            note: String::new(),
            action,
            min_attempts: 1,
            suppress_ttl: Some(3_600),
            enabled: true,
            cause: None,
        },
    };
    let rules = Rules(vec![
        rule(1, "5.1.1", RuleAction::Ignore),
        rule(2, "blocked", RuleAction::Suppress),
    ]);
    let repo = Arc::new(FakeRepo::default());
    let provider = SettingsProvider::new(Arc::new(FakeSettings::new(GlobalSettings::default())))
        .with_rules(Arc::new(rules));
    let ing = LogIngestor::new(repo.clone(), Arc::new(provider));

    let out = ing
        .ingest(&bounce("1", "a@x.test", UNKNOWN_USER))
        .await
        .unwrap();
    assert!(!out.suppressed);
    let out = ing
        .ingest(&bounce("2", "b@x.test", "550 5.7.1 blocked"))
        .await
        .unwrap();
    assert!(out.suppressed);
    let made = repo.suppressed.lock().unwrap();
    assert_eq!(
        (made[0].reason.as_str(), made[0].ttl_secs),
        ("rule: blocked", Some(3_600))
    );
}
