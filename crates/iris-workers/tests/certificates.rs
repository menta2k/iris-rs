//! Certificates from request to files (spec 010 US3).

use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration, Utc};
use iris_acme::{CertificateAuthority, DnsProvider, IssuedCertificate, TxtRecord};
use iris_core::{certificate_paths, Certificate, CertificateRepository, DomainError, DomainResult};
use iris_db::PgCertificateRepository;
use iris_secrets::Cipher;
use iris_testkit::{base_database_url, TestDb};
use iris_workers::{CertificateFiles, CertificateJob, DnsProviders, Job};

const DOMAIN: &str = "mx.example.com";

#[derive(Default)]
struct Authority {
    down: AtomicBool,
    /// Until somebody registers again.
    lost_account: AtomicBool,
    registered: AtomicUsize,
    issued: AtomicUsize,
}

#[async_trait]
impl CertificateAuthority for Authority {
    async fn register(&self, email: &str, _: &str) -> DomainResult<String> {
        self.registered.fetch_add(1, Ordering::SeqCst);
        self.lost_account.store(false, Ordering::SeqCst);
        Ok(format!("credentials of {email}"))
    }
    async fn issue(
        &self,
        credentials: &str,
        domain: &str,
        dns: &dyn DnsProvider,
    ) -> DomainResult<IssuedCertificate> {
        assert_eq!(credentials, "credentials of ops@example.com");
        if self.down.load(Ordering::SeqCst) {
            return Err(DomainError::upstream("authority is down"));
        }
        if self.lost_account.load(Ordering::SeqCst) {
            return Err(DomainError::upstream(iris_acme::UNKNOWN_ACCOUNT));
        }
        dns.set_txt(domain, "v").await?;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let n = self.issued.fetch_add(1, Ordering::SeqCst);
        Ok(IssuedCertificate {
            cert_pem: format!("CERT {n}\n"),
            key_pem: format!("KEY {n}\n"),
            fingerprint: format!("f{n}"),
            expires_at: Utc::now() + Duration::days(90),
        })
    }
}

struct Dns;

#[async_trait]
impl DnsProvider for Dns {
    async fn set_txt(&self, _: &str, _: &str) -> DomainResult<TxtRecord> {
        Ok(TxtRecord {
            zone_id: String::new(),
            zone: String::new(),
            record_id: String::new(),
        })
    }
    async fn remove_txt(&self, _: &TxtRecord) -> DomainResult<()> {
        Ok(())
    }
}

struct Setup {
    db: TestDb,
    repo: Arc<PgCertificateRepository>,
    authority: Arc<Authority>,
}

fn cipher() -> Cipher {
    Cipher::from_bytes(&[5u8; 32]).unwrap()
}

impl Setup {
    fn job(&self, simulated: bool) -> CertificateJob {
        let dns: DnsProviders = Arc::new(|settings: &str| {
            assert_eq!(settings, "token", "decrypted");
            Ok(Box::new(Dns) as Box<dyn DnsProvider>)
        });
        let (repo, authority) = (self.repo.clone(), self.authority.clone());
        CertificateJob::new(repo, authority, dns, cipher(), simulated)
    }

    async fn get(&self) -> Certificate {
        self.repo.list().await.unwrap().remove(0)
    }

    async fn sql(&self, sql: &str) {
        sqlx::query(sql).execute(self.db.pool()).await.unwrap();
    }
}

async fn setup() -> Option<Setup> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return None;
    }
    let db = TestDb::new().await;
    let repo = Arc::new(PgCertificateRepository::new(db.pool().clone()));
    let token = cipher().encrypt_str("token").unwrap();
    let dns = repo.create_dns_provider("cf", "cloudflare", &token).await;
    repo.request(DOMAIN, Some(dns.unwrap().id)).await.unwrap();
    Some(Setup {
        db,
        repo,
        authority: Arc::default(),
    })
}

async fn with_account() -> Option<Setup> {
    let s = setup().await?;
    let account = s.repo.save_account("ops@example.com", "https://ca.test");
    account.await.unwrap();
    Some(s)
}

#[tokio::test]
async fn a_request_waits_for_an_account_and_is_then_issued() {
    let Some(s) = setup().await else { return };
    let job = s.job(false);
    job.tick().await.unwrap();
    assert_eq!(s.get().await.status, "pending");

    let account = s.repo.save_account("ops@example.com", "https://ca.test");
    account.await.unwrap();
    job.tick().await.unwrap();
    assert_eq!(s.get().await.status, "active");
    let stored = s.repo.active().await.unwrap().remove(0);
    assert!(!stored.key_enc.contains("KEY"), "encrypted");
    assert_eq!(cipher().decrypt_str(&stored.key_enc).unwrap(), "KEY 0\n");

    // Nothing to do until shortly before the expiry.
    job.tick().await.unwrap();
    s.sql("UPDATE acme_certificates SET expires_at = now() + interval '29 days'")
        .await;
    job.tick().await.unwrap();
    assert_eq!(s.get().await.fingerprint.as_deref(), Some("f1"));
    assert_eq!(s.authority.registered.load(Ordering::SeqCst), 1);

    // The authority forgot the account.
    s.authority.lost_account.store(true, Ordering::SeqCst);
    s.repo.renew(s.get().await.id).await.unwrap();
    job.tick().await.unwrap();
    assert_eq!(s.get().await.fingerprint.as_deref(), Some("f2"));
    assert_eq!(s.authority.registered.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn failures_are_retried_later_and_keep_the_current_certificate() {
    let Some(s) = with_account().await else {
        return;
    };
    let job = s.job(false);
    s.authority.down.store(true, Ordering::SeqCst);
    for hours in [1, 6, 24, 24] {
        job.tick().await.unwrap();
        let c = s.get().await;
        assert_eq!(c.status, "failed");
        assert_eq!(c.last_error.as_deref(), Some("authority is down"));
        let wait = c.next_attempt_at.unwrap() - Utc::now();
        assert_eq!((wait.num_minutes() + 5) / 60, hours);
        s.sql("UPDATE acme_certificates SET next_attempt_at = now()")
            .await;
    }

    s.authority.down.store(false, Ordering::SeqCst);
    job.tick().await.unwrap();
    s.authority.down.store(true, Ordering::SeqCst);
    s.sql("UPDATE acme_certificates SET expires_at = now() + interval '5 days'")
        .await;
    job.tick().await.unwrap();
    let c = s.get().await;
    assert_eq!((c.status.as_str(), c.attempts), ("active", 1));
    assert_eq!(c.fingerprint.as_deref(), Some("f0"), "still the old one");
    assert!(c.last_error.is_some());
}

#[tokio::test]
async fn two_nodes_order_it_once() {
    let Some(s) = with_account().await else {
        return;
    };
    let (a, b) = (s.job(false), s.job(false));
    let (a, b) = tokio::join!(a.tick(), b.tick());
    a.and(b).unwrap();
    assert_eq!(s.authority.issued.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn simulated_certificates_are_called_so() {
    let Some(s) = setup().await else { return };
    s.job(true).tick().await.unwrap();
    assert_eq!(s.get().await.status, "simulated");
    assert_eq!(s.authority.issued.load(Ordering::SeqCst), 0);
    assert!(s.repo.active().await.unwrap().is_empty(), "not installed");
}

#[tokio::test]
async fn every_node_gets_the_files() {
    let Some(s) = with_account().await else {
        return;
    };
    s.job(false).tick().await.unwrap();
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let node = |i: usize| CertificateFiles::new(s.repo.clone(), cipher(), dirs[i].path());
    let read = |i: usize| {
        let (chain, key) = certificate_paths(dirs[i].path(), DOMAIN);
        let mode = key.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        (
            std::fs::read_to_string(chain).unwrap(),
            std::fs::read_to_string(key).unwrap(),
        )
    };
    assert_eq!(node(0).sync().await.unwrap(), 1);
    assert_eq!(read(0), ("CERT 0\n".into(), "KEY 0\n".into()));
    assert_eq!(node(0).sync().await.unwrap(), 0, "nothing changed");

    // The second node was off until after a renewal.
    s.sql("UPDATE acme_certificates SET next_attempt_at = now()")
        .await;
    s.job(false).tick().await.unwrap();
    for (i, dir) in dirs.iter().enumerate() {
        assert_eq!(node(i).sync().await.unwrap(), 1);
        assert_eq!(read(i), ("CERT 1\n".into(), "KEY 1\n".into()));
        let files = std::fs::read_dir(dir.path().join(DOMAIN)).unwrap();
        assert_eq!(files.count(), 2, "no temporary files");
    }

    // A lost key is restored.
    std::fs::remove_file(certificate_paths(dirs[0].path(), DOMAIN).1).unwrap();
    assert_eq!(node(0).sync().await.unwrap(), 1);
}

#[tokio::test]
async fn one_bad_certificate_does_not_stop_the_others() {
    let Some(s) = with_account().await else {
        return;
    };
    s.job(false).tick().await.unwrap();
    s.sql(
        "INSERT INTO acme_certificates (domain, status, cert_pem, key_pem, fingerprint, expires_at)
         VALUES ('../../etc', 'active', 'x', 'x', 'x', now() + interval '60 days')",
    )
    .await;
    let dir = tempfile::tempdir().unwrap();
    let e = CertificateFiles::new(s.repo.clone(), cipher(), dir.path())
        .sync()
        .await
        .unwrap_err();
    assert!(e.message.contains("invalid domain"), "{e}");
    assert!(certificate_paths(dir.path(), DOMAIN).0.is_file());
}
