//! Spec 009 US3 — saved settings drive the workers, without a restart.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::{
    DomainResult, IngestEffect, IngestOutcome, IngestRepository, NewDsn, NewMailRecord,
};
use iris_testkit::FakeSettings;
use iris_workers::{LogIngestor, SettingsProvider};
use serde_json::json;

/// Remembers what each event was meant to cause.
#[derive(Default)]
struct Effects(Mutex<Vec<IngestEffect>>);

impl Effects {
    fn last(&self) -> IngestEffect {
        self.0.lock().unwrap().last().cloned().expect("an event")
    }
}

#[async_trait]
impl IngestRepository for Effects {
    async fn message_recipient(&self, _: &str) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn ingest_mail(&self, _: NewMailRecord, e: IngestEffect) -> DomainResult<IngestOutcome> {
        self.0.lock().unwrap().push(e);
        Ok(IngestOutcome::default())
    }
    async fn ingest_event(&self, _: NewMailRecord, _: &str) -> DomainResult<bool> {
        self.0.lock().unwrap().push(IngestEffect::None);
        Ok(true)
    }
    async fn ingest_attempt(
        &self,
        _: NewMailRecord,
        _: &str,
        e: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        self.0.lock().unwrap().push(e);
        Ok(IngestOutcome::default())
    }
    async fn ingest_dsn(&self, _: NewDsn, e: IngestEffect) -> DomainResult<IngestOutcome> {
        self.0.lock().unwrap().push(e);
        Ok(IngestOutcome::default())
    }
}

fn setup(store: &FakeSettings) -> (Arc<Effects>, LogIngestor) {
    let repo = Arc::new(Effects::default());
    let provider = SettingsProvider::new(Arc::new(store.clone()));
    let ingestor = LogIngestor::new(repo.clone(), Arc::new(provider));
    (repo, ingestor)
}

async fn send(ingestor: &LogIngestor, kind: &str, response: &str) {
    let rec = json!({ "type": kind, "id": "x", "recipient": "a@b.c", "response": response });
    ingestor.ingest(&rec).await.unwrap();
}

const HARD: &str = "550 5.1.1 user unknown";
const SOFT: &str = "552 5.2.2 mailbox full";

#[tokio::test(start_paused = true)]
async fn a_change_is_followed_within_ten_seconds() {
    let store = FakeSettings::new(GlobalSettings::default());
    let (repo, ingestor) = setup(&store);
    send(&ingestor, "Bounce", HARD).await;
    assert!(matches!(repo.last(), IngestEffect::Suppress(_)));

    store.set(Some(GlobalSettings {
        auto_suppress_hard_bounces: false,
        ..Default::default()
    }));
    tokio::time::advance(Duration::from_secs(9)).await;
    send(&ingestor, "Bounce", HARD).await;
    assert!(matches!(repo.last(), IngestEffect::None));
}

#[tokio::test(start_paused = true)]
async fn the_last_known_settings_are_used_while_they_cannot_be_read() {
    let store = FakeSettings::new(GlobalSettings {
        auto_suppress_hard_bounces: false,
        ..Default::default()
    });
    let (repo, ingestor) = setup(&store);
    send(&ingestor, "Bounce", HARD).await;
    store.set(None);
    tokio::time::advance(Duration::from_secs(3_600)).await;
    send(&ingestor, "Bounce", HARD).await;
    assert!(matches!(repo.last(), IngestEffect::None), "not the default");
}

/// Guessing could suppress addresses the administrator wanted left alone.
#[tokio::test(start_paused = true)]
async fn nothing_is_ingested_before_the_settings_are_known() {
    let store = FakeSettings::unreadable();
    let (repo, ingestor) = setup(&store);
    let rec = json!({ "type": "Bounce", "id": "x", "recipient": "a@b.c", "response": HARD });
    let err = ingestor.ingest(&rec).await.unwrap_err();
    assert_eq!(
        err.kind(),
        iris_core::ErrorKind::Dependency,
        "so it is retried"
    );
    assert!(repo.0.lock().unwrap().is_empty());

    store.set(Some(GlobalSettings::default()));
    ingestor
        .ingest(&rec)
        .await
        .expect("at once, without a pause");
}

#[tokio::test]
async fn the_duration_is_applied() {
    for secs in [2_592_000_u64, 0] {
        let store = FakeSettings::new(GlobalSettings {
            suppression_ttl_secs: i64::try_from(secs).unwrap(),
            ..Default::default()
        });
        let (repo, ingestor) = setup(&store);
        send(&ingestor, "Bounce", HARD).await;
        let IngestEffect::Suppress(s) = repo.last() else {
            panic!("not suppressed")
        };
        assert_eq!(s.ttl_secs, (secs > 0).then_some(secs), "0 never expires");
    }
}

#[tokio::test]
async fn events_are_sorted_into_the_right_effect() {
    let store = FakeSettings::new(GlobalSettings {
        soft_bounce_threshold: 3,
        ..Default::default()
    });
    let (repo, ingestor) = setup(&store);
    for (kind, response) in [
        ("Bounce", SOFT),
        ("Bounce", ""),
        ("Expiration", "551 5.4.7 exceeds the expiration time"),
    ] {
        send(&ingestor, kind, response).await;
        let effect = repo.last();
        let IngestEffect::SoftBounce {
            threshold,
            suppression,
        } = &effect
        else {
            panic!("{kind} {response}: {effect:?}")
        };
        assert_eq!(
            (*threshold, suppression.reason.as_str()),
            (3, "soft-bounces")
        );
        assert_eq!(suppression.ttl_secs, Some(2_592_000));
    }
    for (kind, response) in [
        ("Bounce", "550 5.7.1 blocked using zen.spamhaus.org"),
        ("Expiration", "421 4.7.0 IP has poor reputation"),
        ("AdminBounce", ""),
        ("TransientFailure", SOFT),
    ] {
        send(&ingestor, kind, response).await;
        let effect = repo.last();
        assert!(
            matches!(effect, IngestEffect::None),
            "{kind} {response}: {effect:?}"
        );
    }
    send(&ingestor, "Delivery", "250 ok").await;
    assert!(matches!(repo.last(), IngestEffect::Delivered { address } if address == "a@b.c"));
}

#[tokio::test]
async fn a_threshold_of_zero_disables_counting() {
    let store = FakeSettings::new(GlobalSettings {
        soft_bounce_threshold: 0,
        ..Default::default()
    });
    let (repo, ingestor) = setup(&store);
    send(&ingestor, "Bounce", SOFT).await;
    assert!(matches!(repo.last(), IngestEffect::None));
}
