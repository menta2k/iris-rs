//! Bounce messages (DSNs): whose address failed, whether the return path is
//! genuine (spec 004 US1), and whose fault it was (spec 009 FR-018).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::{
    DomainError, DomainResult, IngestOutcome, IngestRepository, NewDsn, NewMailRecord,
    NewSuppression,
};
use iris_workers::DsnIngestor;

#[derive(Default)]
struct FakeRepo {
    stored: Mutex<Vec<(NewDsn, Option<NewSuppression>)>>,
}

#[async_trait]
impl IngestRepository for FakeRepo {
    async fn ingest_mail(
        &self,
        _: NewMailRecord,
        _: Option<NewSuppression>,
    ) -> DomainResult<IngestOutcome> {
        Err(DomainError::internal("not used"))
    }
    async fn ingest_dsn(
        &self,
        dsn: NewDsn,
        suppression: Option<NewSuppression>,
    ) -> DomainResult<IngestOutcome> {
        let suppressed = suppression.is_some();
        self.stored.lock().unwrap().push((dsn, suppression));
        Ok(IngestOutcome {
            inserted: true,
            suppressed,
        })
    }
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
    let ing = DsnIngestor::new(repo.clone(), true);
    let raw = dsn("5.1.1", "550 5.1.1 user unknown");
    let out = ing
        .ingest(Some(LEGACY_VERP), &raw, Some("7-0"))
        .await
        .unwrap();

    assert_eq!(out.recipient.as_deref(), Some("joe@example.com"));
    assert_eq!(out.classification, "BadMailbox");
    assert!(out.suppressed);
    let stored = repo.stored.lock().unwrap();
    let (saved, suppression) = &stored[0];
    assert_eq!(
        saved.stream_id.as_deref(),
        Some("7-0"),
        "kept to spot redelivery"
    );
    let s = suppression.as_ref().unwrap();
    assert_eq!(
        (s.address.as_str(), s.source.as_str()),
        ("joe@example.com", "dsn")
    );
}

#[tokio::test]
async fn other_causes_are_recorded_without_suppressing() {
    let repo = Arc::new(FakeRepo::default());
    let ing = DsnIngestor::new(repo.clone(), true);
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
    let ing = DsnIngestor::new(Arc::new(FakeRepo::default()), false);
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
    let ing = DsnIngestor::new(Arc::new(FakeRepo::default()), true).with_verp_secret(SECRET, LEN);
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
    let ing = DsnIngestor::new(repo.clone(), true).with_verp_secret(SECRET, LEN);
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
