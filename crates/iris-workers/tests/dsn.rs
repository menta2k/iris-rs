//! Bounce messages (DSNs): whose address failed, whether the return path is
//! genuine (spec 004 US1), and whose fault it was (spec 009 FR-018).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::GlobalSettings;
use iris_core::{
    DomainError, DomainResult, IngestEffect, IngestOutcome, IngestRepository, NewDsn, NewMailRecord,
};
use iris_testkit::FakeSettings;
use iris_workers::{DsnIngestor, SettingsProvider};

#[derive(Default)]
struct FakeRepo {
    stored: Mutex<Vec<(NewDsn, IngestEffect)>>,
}

#[async_trait]
impl IngestRepository for FakeRepo {
    async fn ingest_mail(&self, _: NewMailRecord, _: IngestEffect) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_dsn(&self, dsn: NewDsn, effect: IngestEffect) -> DomainResult<IngestOutcome> {
        let suppressed = matches!(effect, IngestEffect::Suppress(_));
        self.stored.lock().unwrap().push((dsn, effect));
        Ok(IngestOutcome {
            inserted: true,
            suppressed,
        })
    }
}

fn settings(s: GlobalSettings) -> Arc<SettingsProvider> {
    Arc::new(SettingsProvider::new(Arc::new(FakeSettings::new(s))))
}

const SECRET: &str = "test-dsn-verp-secret";
const LEN: usize = iris_core::VERP_DEFAULT_HMAC_LEN;
const LEGACY_VERP: &str = "bounce+joe=example.com@mail.sender.com";

fn dsn(status: &str, diagnostic: &str) -> String {
    format!(
        "Final-Recipient: rfc822; victim@dest.example\r\nStatus: {status}\r\nDiagnostic-Code: smtp; {diagnostic}\r\n"
    )
}

#[tokio::test]
async fn an_unknown_recipient_is_suppressed() {
    let repo = Arc::new(FakeRepo::default());
    let ing = DsnIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let raw = dsn("5.1.1", "550 5.1.1 user unknown");
    let out = ing
        .ingest(Some(LEGACY_VERP), &raw, Some("7-0"))
        .await
        .unwrap();

    assert_eq!(out.recipient.as_deref(), Some("joe@example.com"));
    assert_eq!(out.classification, "BadMailbox");
    assert!(out.suppressed);
    let stored = repo.stored.lock().unwrap();
    let (saved, effect) = &stored[0];
    assert_eq!(
        saved.stream_id.as_deref(),
        Some("7-0"),
        "kept to spot redelivery"
    );
    let IngestEffect::Suppress(s) = effect else {
        panic!("not suppressed: {effect:?}")
    };
    assert_eq!(
        (s.address.as_str(), s.source.as_str()),
        ("joe@example.com", "dsn")
    );
}

#[tokio::test]
async fn other_causes_are_recorded_without_suppressing() {
    let repo = Arc::new(FakeRepo::default());
    let ing = DsnIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    for (status, diagnostic) in [
        ("5.7.1", "554 5.7.1 blocked using zen.spamhaus.org"),
        ("5.2.2", "552 5.2.2 mailbox full"),
        ("4.7.1", "451 4.7.1 greylisted"),
        ("5.6.0", "554 5.6.0 invalid header"),
    ] {
        let out = ing
            .ingest(Some(LEGACY_VERP), &dsn(status, diagnostic), None)
            .await
            .unwrap();
        assert!(!out.suppressed, "{diagnostic}");
    }
    assert_eq!(repo.stored.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn auto_suppression_can_be_disabled() {
    let ing = DsnIngestor::new(
        Arc::new(FakeRepo::default()),
        settings(GlobalSettings {
            auto_suppress_hard_bounces: false,
            ..Default::default()
        }),
    );
    let raw = dsn("5.1.1", "550 5.1.1 user unknown");
    assert!(
        !ing.ingest(Some(LEGACY_VERP), &raw, None)
            .await
            .unwrap()
            .suppressed
    );
}

#[tokio::test]
async fn a_genuine_return_path_suppresses_the_recipient_named_in_the_body() {
    let ing = DsnIngestor::new(
        Arc::new(FakeRepo::default()),
        settings(GlobalSettings::default()),
    )
    .with_verp_secret(SECRET, LEN);
    let path =
        iris_core::encode_verp_return_path("msg-abc", SECRET.as_bytes(), "bounce.example.com", LEN);
    let raw = dsn("5.1.1", "550 5.1.1 user unknown");
    let out = ing.ingest(Some(&path), &raw, None).await.unwrap();
    assert_eq!(out.recipient.as_deref(), Some("victim@dest.example"));
    assert!(out.suppressed);
}

#[tokio::test]
async fn a_forged_return_path_never_suppresses() {
    // Spec 004 SC-002.
    let repo = Arc::new(FakeRepo::default());
    let ing = DsnIngestor::new(repo.clone(), settings(GlobalSettings::default()))
        .with_verp_secret(SECRET, LEN);
    let forged = "b+00000000000000ff.msg-abc@bounce.example.com";
    let raw = dsn("5.1.1", "550 5.1.1 user unknown");
    assert!(
        !ing.ingest(Some(forged), &raw, None)
            .await
            .unwrap()
            .suppressed
    );
    assert_eq!(repo.stored.lock().unwrap().len(), 1, "still recorded");
}

/// Only a final failure counts: not a delay notice, and not an auto-reply that
/// was sent to the return address.
#[tokio::test]
async fn only_final_failures_count_as_soft_bounces() {
    let repo = Arc::new(FakeRepo::default());
    let ing = DsnIngestor::new(repo.clone(), settings(GlobalSettings::default()));
    let cases = [
        ("Status: 5.2.2\r\n", true),
        ("Action: failed\r\nStatus: 4.4.1\r\n", true),
        ("Action: delayed\r\nStatus: 4.4.1\r\n", false),
        ("Action: delivered\r\nStatus: 2.0.0\r\n", false),
        ("Status: 4.4.1\r\n", false),
        ("Subject: Out of office\r\n\r\nI am away.", false),
        ("Status: 5.7.1\r\n", false), // the sender's fault
    ];
    for (raw, _) in &cases {
        ing.ingest(Some(LEGACY_VERP), raw, None).await.unwrap();
    }
    let stored = repo.stored.lock().unwrap();
    for ((raw, counts), (_, effect)) in cases.iter().zip(stored.iter()) {
        let soft = matches!(effect, IngestEffect::SoftBounce { .. });
        assert_eq!(soft, *counts, "{raw}");
    }
}

/// The sender of a bounce message is not trusted.
#[tokio::test]
async fn hostile_messages_are_handled_quickly() {
    let folded = " x\n".repeat(1_000_000);
    let raw = format!("Action: failed\nStatus: 5.1.1\n{folded}\nNUL: \0\n");
    let started = std::time::Instant::now();
    let repo = Arc::new(FakeRepo::default());
    let out = DsnIngestor::new(repo.clone(), settings(GlobalSettings::default()))
        .ingest(Some(LEGACY_VERP), &raw, None)
        .await
        .unwrap();
    assert!(out.suppressed);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(iris_core::dsn_failure_text(&raw).len() < 10_000);
    let stored = repo.stored.lock().unwrap();
    assert!(!stored[0].0.raw.contains('\0'), "Postgres refuses NUL");
}
