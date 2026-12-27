//! Certificate, account, DNS provider and notification channel storage (spec 010).

use std::time::Duration;

use chrono::{Duration as Days, Utc};
use iris_core::{
    CertificateRepository, ClaimRule, ErrorKind, NewNotificationChannel, NotificationRepository,
    StoredCertificate,
};
use iris_db::{PgCertificateRepository, PgNotificationRepository};
use iris_testkit::{base_database_url, TestDb};
use serde_json::json;

const RULE: ClaimRule = ClaimRule {
    renew_before: Duration::from_secs(30 * 86_400),
    lease: Duration::from_secs(1200),
};

async fn database() -> Option<TestDb> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return None;
    }
    Some(TestDb::new().await)
}

fn issued(domain: &str, days: i64, fingerprint: &str) -> StoredCertificate {
    StoredCertificate {
        domain: domain.into(),
        cert_pem: "CERT".into(),
        key_enc: "ENCRYPTED".into(),
        fingerprint: fingerprint.into(),
        expires_at: Utc::now() + Days::days(days),
    }
}

#[tokio::test]
async fn a_certificate_from_request_to_expiry() {
    let Some(db) = database().await else { return };
    let repo = PgCertificateRepository::new(db.pool().clone());

    let c = repo.request("mx.example.com", None).await.unwrap();
    assert_eq!((c.status.as_str(), c.attempts), ("pending", 0));
    let again = repo.request("mx.example.com", None).await.unwrap_err();
    assert_eq!(again.kind(), ErrorKind::Conflict);

    // One node takes it; the lease keeps the others away.
    let (a, b) = tokio::join!(repo.claim_due(RULE), repo.claim_due(RULE));
    let taken = [a.unwrap(), b.unwrap()].into_iter().flatten().count();
    assert_eq!(taken, 1, "claimed once");

    // A failure waits for its retry time.
    let later = Utc::now() + Days::hours(1);
    repo.record_failure(c.id, &"x".repeat(900), later)
        .await
        .unwrap();
    let failed = repo.list().await.unwrap().remove(0);
    assert_eq!((failed.status.as_str(), failed.attempts), ("failed", 1));
    assert_eq!(failed.last_error.unwrap().chars().count(), 500);
    assert!(repo.claim_due(RULE).await.unwrap().is_none());
    repo.record_failure(c.id, "again", Utc::now())
        .await
        .unwrap();
    let retried = repo.claim_due(RULE).await.unwrap().expect("due again");
    assert_eq!((retried.status.as_str(), retried.attempts), ("pending", 2));

    repo.record_issued(c.id, &issued("mx.example.com", 90, "f1"))
        .await
        .unwrap();
    let active = repo.list().await.unwrap().remove(0);
    assert_eq!((active.status.as_str(), active.attempts), ("active", 0));
    assert!(active.last_error.is_none() && active.next_attempt_at.is_none());
    assert!(repo.claim_due(RULE).await.unwrap().is_none(), "not due yet");

    // Renewing keeps it in use, also when that fails.
    assert_eq!(repo.renew(c.id).await.unwrap().status, "active");
    assert!(repo.claim_due(RULE).await.unwrap().is_some());
    repo.record_failure(c.id, "authority is down", later)
        .await
        .unwrap();
    let kept = repo.active().await.unwrap();
    assert_eq!(kept[0].fingerprint, "f1");
    assert_eq!(kept[0].key_enc, "ENCRYPTED");
    assert_eq!(
        repo.list().await.unwrap()[0].last_error.as_deref(),
        Some("authority is down")
    );

    // Due 30 days before the expiry, and expired only once that has passed.
    repo.record_issued(c.id, &issued("mx.example.com", 90, "f2"))
        .await
        .unwrap();
    sqlx::query("UPDATE acme_certificates SET expires_at = now() + interval '29 days'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(repo.claim_due(RULE).await.unwrap().is_some());
    assert_eq!(repo.expire().await.unwrap(), 0);
    // A short-lived one is not renewed at once, but at half of its life.
    repo.record_issued(c.id, &issued("mx.example.com", 6, "f3"))
        .await
        .unwrap();
    assert!(repo.claim_due(RULE).await.unwrap().is_none());
    let next = repo.list().await.unwrap()[0].next_attempt_at.unwrap();
    assert_eq!((next - Utc::now()).num_hours(), 71);
    repo.record_issued(c.id, &issued("mx.example.com", -1, "f3"))
        .await
        .unwrap();
    assert_eq!(repo.expire().await.unwrap(), 1);
    assert!(repo.active().await.unwrap().is_empty());
    assert!(repo.claim_due(RULE).await.unwrap().is_some());

    repo.record_simulated(c.id, later).await.unwrap();
    assert_eq!(repo.list().await.unwrap()[0].status, "simulated");
    assert!(repo.claim_due(RULE).await.unwrap().is_none());
    assert_eq!(repo.renew(c.id).await.unwrap().status, "pending");

    repo.delete(c.id).await.unwrap();
    assert_eq!(
        repo.delete(c.id).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        repo.renew(c.id).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
}

#[tokio::test]
async fn account_and_dns_providers() {
    let Some(db) = database().await else { return };
    let repo = PgCertificateRepository::new(db.pool().clone());

    assert!(repo.account().await.unwrap().is_none());
    repo.save_account("a@example.com", "https://one.example/dir")
        .await
        .unwrap();
    repo.save_account_credentials("https://one.example/dir", "ENC")
        .await
        .unwrap();
    let changed_mail = repo
        .save_account("b@example.com", "https://one.example/dir")
        .await
        .unwrap();
    assert_eq!(changed_mail.credentials_enc.as_deref(), Some("ENC"));
    let moved = repo
        .save_account("b@example.com", "https://two.example/dir")
        .await
        .unwrap();
    assert!(moved.credentials_enc.is_none(), "another authority");
    repo.save_account_credentials("https://one.example/dir", "OLD")
        .await
        .unwrap();
    assert_eq!(repo.account().await.unwrap(), Some(moved));

    let p = repo
        .create_dns_provider("main", "cloudflare", "ENC")
        .await
        .unwrap();
    assert_eq!(repo.dns_provider_config(p.id).await.unwrap(), "ENC");
    let c = repo.request("a.example.com", Some(p.id)).await.unwrap();
    let in_use = repo.delete_dns_provider(p.id).await.unwrap_err();
    assert_eq!(in_use.kind(), ErrorKind::Conflict);
    repo.delete(c.id).await.unwrap();
    repo.delete_dns_provider(p.id).await.unwrap();
    assert!(repo.dns_providers().await.unwrap().is_empty());
    let unknown = repo.request("b.example.com", Some(p.id)).await.unwrap_err();
    assert_eq!(unknown.kind(), ErrorKind::Validation);
}

#[tokio::test]
async fn notification_channels() {
    let Some(db) = database().await else { return };
    let repo = PgNotificationRepository::new(db.pool().clone());
    let new = NewNotificationChannel {
        name: "ops".into(),
        kind: "webhook".into(),
        target: "https://hook.example/".into(),
        config: json!({}),
        enabled: true,
        secret_enc: Some("ENC".into()),
    };
    let c = repo.create(&new).await.unwrap();
    assert!(c.has_secret && c.enabled);
    assert_eq!(
        repo.create(&new).await.unwrap_err().kind(),
        ErrorKind::Conflict
    );

    let change = NewNotificationChannel {
        enabled: false,
        secret_enc: None,
        ..new
    };
    let updated = repo.update(c.id, &change).await.unwrap();
    assert!(!updated.enabled && updated.has_secret, "the secret is kept");
    assert_eq!(repo.secret_enc(c.id).await.unwrap().as_deref(), Some("ENC"));
    assert_eq!(repo.get(c.id).await.unwrap(), updated);
    repo.delete(c.id).await.unwrap();
    assert!(repo.list().await.unwrap().is_empty());
    assert_eq!(
        repo.get(c.id).await.unwrap_err().kind(),
        ErrorKind::NotFound
    );
}
