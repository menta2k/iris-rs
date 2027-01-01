//! Spec 037 — what the log worker makes of failures: the cause on each record, the
//! policy of the cause for final failures and for attempts, and what stays as before.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::bounce_rule::{BounceRuleSettings, RuleAction};
use iris_core::cause::Cause;
use iris_core::cause_policy::{CauseEvent, CauseNumbers, CausePolicy, CausePolicyRepository, Mode};
use iris_core::entity::GlobalSettings;
use iris_core::{
    BounceRule, BounceRuleRepository, DomainError, DomainResult, IngestEffect, IngestOutcome,
    IngestRepository, NewDsn, NewMailRecord,
};
use iris_testkit::FakeSettings;
use iris_workers::{LogIngestor, SettingsProvider};
use serde_json::json;
use uuid::Uuid;

/// What was stored: the record, whether as an attempt, and what it was meant to cause.
#[derive(Default)]
struct Stored(Mutex<Vec<(NewMailRecord, bool, IngestEffect)>>);

impl Stored {
    fn last(&self) -> (NewMailRecord, bool, IngestEffect) {
        self.0.lock().unwrap().last().cloned().expect("an event")
    }
}

#[async_trait]
impl IngestRepository for Stored {
    async fn message_recipient(&self, _: &str) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn ingest_mail(&self, r: NewMailRecord, e: IngestEffect) -> DomainResult<IngestOutcome> {
        self.0.lock().unwrap().push((r, false, e));
        Ok(IngestOutcome::default())
    }
    async fn ingest_event(&self, r: NewMailRecord, _: &str) -> DomainResult<bool> {
        self.0.lock().unwrap().push((r, false, IngestEffect::None));
        Ok(true)
    }
    async fn ingest_attempt(
        &self,
        r: NewMailRecord,
        _: &str,
        e: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        self.0.lock().unwrap().push((r, true, e));
        Ok(IngestOutcome::default())
    }
    async fn ingest_dsn(&self, _: NewDsn, _: IngestEffect) -> DomainResult<IngestOutcome> {
        Err(DomainError::dependency("not used"))
    }
}

struct Policies(Vec<CausePolicy>);

#[async_trait]
impl CausePolicyRepository for Policies {
    async fn list(&self) -> DomainResult<Vec<CausePolicy>> {
        Ok(self.0.clone())
    }
    async fn set(&self, p: CausePolicy) -> DomainResult<CausePolicy> {
        Ok(p)
    }
    async fn numbers(&self, _: u32) -> DomainResult<Vec<(Cause, CauseNumbers)>> {
        Ok(vec![])
    }
    async fn events_for_address(&self, _: u32, _: Option<&str>) -> DomainResult<Vec<CauseEvent>> {
        Ok(vec![])
    }
}

struct Rules(Vec<BounceRule>);

#[async_trait]
impl BounceRuleRepository for Rules {
    async fn list(&self) -> DomainResult<Vec<BounceRule>> {
        Ok(self.0.clone())
    }
    async fn create(&self, _: BounceRuleSettings) -> DomainResult<BounceRule> {
        Err(DomainError::dependency("not used"))
    }
    async fn update(
        &self,
        _: Uuid,
        _: &BounceRuleSettings,
        _: BounceRuleSettings,
    ) -> DomainResult<BounceRule> {
        Err(DomainError::dependency("not used"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn reorder(&self, _: &[Uuid]) -> DomainResult<()> {
        Ok(())
    }
}

fn with(mode: Mode, cause: Cause) -> CausePolicy {
    CausePolicy {
        mode,
        ..CausePolicy::default_for(cause).unwrap()
    }
}

fn setup(policies: Vec<CausePolicy>, rules: Vec<BounceRule>) -> (Arc<Stored>, LogIngestor) {
    let repo = Arc::new(Stored::default());
    let provider = SettingsProvider::new(Arc::new(FakeSettings::new(GlobalSettings::default())))
        .with_rules(Arc::new(Rules(rules)))
        .with_causes(Arc::new(Policies(policies)));
    (repo.clone(), LogIngestor::new(repo, Arc::new(provider)))
}

async fn send(ing: &LogIngestor, kind: &str, recipient: &str, response: &str) {
    let rec = json!({ "type": kind, "id": "x", "recipient": recipient, "response": response,
                      "timestamp": 1_700_000_000, "num_attempts": 2 });
    ing.ingest(&rec).await.unwrap();
}

const FULL: &str = "452 4.2.2 The recipient's inbox is out of storage space.";
const NXDOMAIN: &str = "451 4.4.4 KumoMTA internal: gone.test error while inserting into ready \
    queue: failed to resolve queue gone.test: MX lookup for gone.test failed after 2ms: NXDOMAIN";

#[tokio::test]
async fn a_failed_attempt_counts_for_a_policy_that_is_on() {
    let (repo, ing) = setup(vec![with(Mode::On, Cause::MailboxFull)], vec![]);
    send(&ing, "TransientFailure", "Joe@x.test", FULL).await;
    let (rec, as_attempt, effect) = repo.last();
    assert!(as_attempt);
    assert_eq!(rec.cause.as_deref(), Some("mailbox_full"));
    let IngestEffect::Cause { count, legacy } = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(
        (count.cause, count.target.as_str()),
        (Cause::MailboxFull, "Joe@x.test")
    );
    assert_eq!(
        (count.watch, count.threshold, count.period_secs),
        (false, 3, Some(259_200))
    );
    assert_eq!(count.durations, [604_800, 2_592_000]);
    assert_eq!(count.source, "log");
    assert_eq!(*legacy, IngestEffect::None);
}

#[tokio::test]
async fn an_attempt_without_a_policy_only_gets_its_cause() {
    let (repo, ing) = setup(vec![with(Mode::Off, Cause::MailboxFull)], vec![]);
    send(&ing, "TransientFailure", "joe@x.test", FULL).await;
    let (rec, as_attempt, effect) = repo.last();
    assert!(as_attempt);
    assert_eq!(rec.cause.as_deref(), Some("mailbox_full"));
    assert_eq!(effect, IngestEffect::None);

    send(
        &ing,
        "TransientFailure",
        "joe@x.test",
        "451 4.7.1 Greylisted",
    )
    .await;
    let (rec, _, effect) = repo.last();
    assert_eq!(rec.cause.as_deref(), Some("temporary"));
    assert_eq!(effect, IngestEffect::None);
}

#[tokio::test]
async fn our_own_lookup_suppresses_the_whole_domain() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    send(&ing, "TransientFailure", "Joe@Gone.Test", NXDOMAIN).await;
    let (rec, _, effect) = repo.last();
    assert_eq!(rec.cause.as_deref(), Some("domain_missing"));
    let IngestEffect::Cause { count, .. } = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(count.target, "@gone.test");
    assert_eq!((count.threshold, count.watch), (1, false));

    // The same words from another server prove nothing: only the address counts.
    let relayed = json!({ "type": "Bounce", "id": "y", "recipient": "joe@gone.test",
        "response": NXDOMAIN.replacen("451 4.4.4", "550 5.4.4", 1),
        "peer_address": { "name": "relay.example.", "addr": "192.0.2.9" },
        "timestamp": 1_700_000_000, "num_attempts": 0 });
    ing.ingest(&relayed).await.unwrap();
    let IngestEffect::Cause { count, .. } = repo.last().2 else {
        panic!("no count")
    };
    assert_eq!(count.target, "joe@gone.test");
    // And our own lookup of another name, such as a smart host, is not about this domain.
    let other = NXDOMAIN.replace("gone.test", "relay.example");
    send(&ing, "TransientFailure", "joe@here.test", &other).await;
    let IngestEffect::Cause { count, .. } = repo.last().2 else {
        panic!("no count")
    };
    assert_eq!(count.target, "joe@here.test");

    // Another server's word is about the address.
    send(
        &ing,
        "Bounce",
        "Joe@Gone.Test",
        "550 5.1.2 Host or domain name not found",
    )
    .await;
    let (_, _, effect) = repo.last();
    let IngestEffect::Cause { count, .. } = effect else {
        panic!("{effect:?}")
    };
    assert_eq!(count.target, "Joe@Gone.Test");
}

#[tokio::test]
async fn a_final_failure_follows_the_policy_that_is_on() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    send(&ing, "Bounce", "joe@x.test", "550 5.1.1 User unknown").await;
    let (rec, as_attempt, effect) = repo.last();
    assert!(!as_attempt);
    assert_eq!(rec.cause.as_deref(), Some("mailbox_missing"));
    let IngestEffect::Cause { count, legacy } = effect else {
        panic!("{effect:?}")
    };
    assert_eq!((count.cause, count.threshold), (Cause::MailboxMissing, 1));
    assert_eq!(*legacy, IngestEffect::None, "not suppressed twice");
}

#[tokio::test]
async fn watch_keeps_the_judgement_of_before() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    send(&ing, "Bounce", "joe@x.test", "552 5.2.2 Mailbox full").await;
    let (_, _, effect) = repo.last();
    let IngestEffect::Cause { count, legacy } = effect else {
        panic!("{effect:?}")
    };
    assert!(count.watch);
    assert!(
        matches!(*legacy, IngestEffect::SoftBounce { .. }),
        "{legacy:?}"
    );
}

#[tokio::test]
async fn a_blocked_sender_never_counts_against_the_recipient() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    let blocked = "550 5.7.1 Client host [203.0.113.5] blocked using zen.spamhaus.org";
    send(&ing, "Bounce", "joe@x.test", blocked).await;
    let (rec, _, effect) = repo.last();
    assert_eq!(rec.cause.as_deref(), Some("sender_blocked"));
    assert_eq!(effect, IngestEffect::None);
    send(
        &ing,
        "TransientFailure",
        "joe@x.test",
        "421 4.7.0 [TSS04] user complaints",
    )
    .await;
    assert_eq!(repo.last().2, IngestEffect::None);
}

#[tokio::test]
async fn a_rule_gives_its_cause_to_the_answers_it_matches() {
    let rule = BounceRule {
        id: Uuid::new_v4(),
        position: 1,
        settings: BounceRuleSettings {
            pattern: "taking a nap".into(),
            note: String::new(),
            action: RuleAction::Assign,
            min_attempts: 1,
            suppress_ttl: None,
            enabled: true,
            cause: Some(Cause::MailboxFull),
        },
    };
    let (repo, ing) = setup(vec![with(Mode::On, Cause::MailboxFull)], vec![rule]);
    send(
        &ing,
        "TransientFailure",
        "joe@x.test",
        "450 the mailbox is taking a nap",
    )
    .await;
    let (rec, _, effect) = repo.last();
    assert_eq!(rec.cause.as_deref(), Some("mailbox_full"));
    assert!(matches!(effect, IngestEffect::Cause { .. }));
}

/// The bounce that ends waiting mail of a suppressed recipient must not count again.
#[tokio::test]
async fn mail_ended_by_iris_has_no_consequence() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    send(
        &ing,
        "Bounce",
        "joe@x.test",
        "550 5.1.1 iris: recipient is suppressed",
    )
    .await;
    let (rec, _, effect) = repo.last();
    assert_eq!(rec.cause, None);
    assert_eq!(effect, IngestEffect::None);
}

#[tokio::test]
async fn what_is_no_failure_has_no_cause() {
    let (repo, ing) = setup(CausePolicy::defaults(), vec![]);
    send(&ing, "Delivery", "joe@x.test", "250 ok").await;
    assert_eq!(repo.last().0.cause, None);
    send(&ing, "Reception", "joe@x.test", "").await;
    let (rec, as_attempt, _) = repo.last();
    assert_eq!((rec.cause, as_attempt), (None, false));
    // Our own refusal of a missing domain is shown with its cause.
    send(
        &ing,
        "Rejection",
        "joe@gone.test",
        "550 5.1.2 iris: domain gone.test does not exist",
    )
    .await;
    assert_eq!(repo.last().0.cause.as_deref(), Some("domain_missing"));
    send(&ing, "Rejection", "joe@x.test", "550 5.7.1 relaying denied").await;
    assert_eq!(
        repo.last().0.cause,
        None,
        "our refusal of the sender is no cause"
    );
}

/// Without policies, as in an installation that is being upgraded node by node.
#[tokio::test]
async fn without_policies_everything_is_as_before() {
    let (repo, ing) = setup(vec![], vec![]);
    send(&ing, "Bounce", "joe@x.test", "550 5.1.1 User unknown").await;
    assert!(matches!(repo.last().2, IngestEffect::Suppress(_)));
    send(&ing, "TransientFailure", "joe@x.test", FULL).await;
    assert_eq!(repo.last().2, IngestEffect::None);
}
