//! Inbox probes from request to placement (spec 010 US2).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::repo::{
    InjectionRepository, NewDkimDomain, NewInjectionCredential, NewMonitoringAccount,
};
use iris_core::{DomainError, DomainResult, MonitoringProbe, MonitoringRepository};
use iris_db::{PgDkimRepository, PgInjectionRepository, PgMonitoringRepository};
use iris_monitoring::{Arrival, MailboxCredentials, MailboxFetcher, StubFetcher};
use iris_mta::{Receipt, Rejection, StubSubmitter, Submission, Submitter};
use iris_secrets::Cipher;
use iris_testkit::{base_database_url, TestDb};
use iris_workers::{Job, ProbeJob, ProbeServices};
use uuid::Uuid;

/// Keeps what is submitted. Refuses a recipient called `gone`, and is down for `later`.
#[derive(Default)]
struct Mta(Mutex<Vec<Submission>>);

#[async_trait]
impl Submitter for Mta {
    async fn submit(&self, s: &Submission) -> DomainResult<Receipt> {
        let to = &s.recipients[0];
        if to.starts_with("later@") {
            return Err(DomainError::dependency("mail server down"));
        }
        self.0.lock().unwrap().push(s.clone());
        let rejected = to.starts_with("gone@").then(|| Rejection {
            address: to.clone(),
            reason: "550 no such user".into(),
            permanent: true,
        });
        Ok(Receipt {
            uncertain: false,
            accepted: usize::from(rejected.is_none()),
            rejected: rejected.into_iter().collect(),
            simulated: false,
        })
    }
}

/// The host `broken` refuses everybody; other mailboxes are the simulated ones.
struct Mailboxes;

#[async_trait]
impl MailboxFetcher for Mailboxes {
    async fn verify(&self, _: &MailboxCredentials) -> DomainResult<()> {
        Ok(())
    }
    async fn find(&self, c: &MailboxCredentials, tokens: &[String]) -> DomainResult<Vec<Arrival>> {
        assert_eq!(c.password, "pw", "decrypted");
        if c.host == "broken" {
            return Err(DomainError::upstream("refused the user name or password"));
        }
        StubFetcher::new().find(c, tokens).await
    }
}

struct Setup {
    db: TestDb,
    repo: Arc<PgMonitoringRepository>,
    services: ProbeServices,
    mta: Arc<Mta>,
}

async fn setup() -> Option<Setup> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return None;
    }
    let db = TestDb::new().await;
    let repo = Arc::new(PgMonitoringRepository::new(db.pool().clone()));
    let mta = Arc::new(Mta::default());
    let services = ProbeServices {
        repo: repo.clone(),
        fetcher: Arc::new(Mailboxes),
        submitter: mta.clone(),
        dkim: Arc::new(PgDkimRepository::new(db.pool().clone())),
        cipher: Cipher::from_bytes(&[9u8; 32]).unwrap(),
        injection: None,
        sender: "probe@sender.example".into(),
        simulated: false,
    };
    Some(Setup {
        db,
        repo,
        services,
        mta,
    })
}

impl Setup {
    async fn probe(&self, user: &str, host: &str, token: &str) -> Uuid {
        let account = NewMonitoringAccount {
            provider: "test".into(),
            protocol: "imap".into(),
            host: host.into(),
            port: 993,
            username: user.into(),
            password_enc: self.services.cipher.encrypt_str("pw").unwrap(),
            enabled: true,
        };
        let account = self.repo.create_account(account).await.unwrap();
        let subject = format!("probe {token}");
        let probe = self.repo.create_probe(account.id, &subject, token);
        probe.await.unwrap().id
    }

    async fn get(&self, id: Uuid) -> MonitoringProbe {
        let page = iris_core::Pagination {
            page: 1,
            page_size: 50,
        };
        let all = self.repo.list_probes(None, page).await.unwrap().items;
        all.into_iter().find(|p| p.id == id).unwrap()
    }

    async fn age(&self, id: Uuid, hours: i32) {
        sqlx::query("UPDATE monitoring_probes SET sent_at = now() - make_interval(hours => $2) WHERE id = $1")
            .bind(id)
            .bind(hours)
            .execute(self.db.pool())
            .await
            .unwrap();
    }
}

fn state(p: &MonitoringProbe) -> (&str, Option<&str>) {
    (p.status.as_str(), p.placement.as_deref())
}

#[tokio::test]
async fn a_probe_is_mailed_and_then_found() {
    let Some(s) = setup().await else { return };
    let inbox = s.probe("a@seed.example", "mail", "t-inbox").await;
    let spam = s.probe("b@seed.example", "mail", "t-spam").await;
    let job = ProbeJob::new(s.services.clone());

    job.tick().await.unwrap();
    assert_eq!(state(&s.get(inbox).await), ("sent", None));
    {
        let sent = s.mta.0.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].sender, "probe@sender.example");
        assert!(sent[0].message.contains("t-inbox"));
    }

    job.tick().await.unwrap();
    assert_eq!(state(&s.get(inbox).await), ("fetched", Some("inbox")));
    assert_eq!(state(&s.get(spam).await), ("fetched", Some("spam")));
    assert!(s.repo.probe_raw(spam).await.unwrap().is_some());
    job.tick().await.unwrap();
    assert_eq!(s.mta.0.lock().unwrap().len(), 2, "sent once");
}

#[tokio::test]
async fn a_probe_that_does_not_arrive_is_missing_after_a_day() {
    let Some(s) = setup().await else { return };
    let id = s.probe("a@seed.example", "mail", "t-missing").await;
    let job = ProbeJob::new(s.services.clone());
    job.tick().await.unwrap();
    s.age(id, 23).await;
    job.tick().await.unwrap();
    assert_eq!(state(&s.get(id).await), ("sent", None));
    s.age(id, 25).await;
    job.tick().await.unwrap();
    assert_eq!(state(&s.get(id).await), ("expired", Some("missing")));
}

#[tokio::test]
async fn a_failing_mailbox_does_not_block_the_others() {
    let Some(s) = setup().await else { return };
    let broken = s.probe("a@seed.example", "broken", "t-1").await;
    let good = s.probe("b@seed.example", "mail", "t-2").await;
    let job = ProbeJob::new(s.services.clone());
    for _ in 0..4 {
        job.tick().await.unwrap();
    }
    assert_eq!(state(&s.get(good).await), ("fetched", Some("inbox")));
    let waiting = s.get(broken).await;
    assert_eq!(waiting.status, "sent");
    assert!(waiting.reason.unwrap().contains("refused"));
    let events = s.repo.list_events(broken).await.unwrap();
    let errors = events.iter().filter(|e| e.event == "error").count();
    assert_eq!(errors, 1, "the same error is recorded once");

    s.age(broken, 25).await;
    job.tick().await.unwrap();
    assert_eq!(s.get(broken).await.status, "expired", "not tried for ever");
}

#[tokio::test]
async fn a_probe_that_cannot_be_mailed_says_why() {
    let Some(s) = setup().await else { return };
    let gone = s.probe("gone@seed.example", "mail", "t-1").await;
    let login = s.probe("login-name", "mail", "t-2").await;
    let later = s.probe("later@seed.example", "mail", "t-3").await;
    let job = ProbeJob::new(s.services.clone());
    job.tick().await.unwrap();
    for (id, status, reason) in [
        (gone, "failed", "no such user"),
        (login, "failed", "not an email address"),
        (later, "queued", "mail server down"),
    ] {
        let p = s.get(id).await;
        assert_eq!(p.status, status);
        assert!(p.reason.unwrap().contains(reason), "{reason}");
    }
    s.age(later, 25).await;
    job.tick().await.unwrap();
    assert_eq!(s.get(later).await.status, "failed");
}

#[tokio::test]
async fn the_sender_is_a_signed_domain_unless_configured() {
    let Some(mut s) = setup().await else { return };
    s.services.sender = String::new();
    let first = s.probe("a@seed.example", "mail", "t-1").await;
    ProbeJob::new(s.services.clone()).tick().await.unwrap();
    let reason = s.get(first).await.reason.unwrap();
    assert!(reason.contains("add a DKIM domain"), "{reason}");

    let domain = NewDkimDomain {
        domain: "signed.example".into(),
        selector: "s1".into(),
        public_key: "p".into(),
        private_key_enc: "k".into(),
    };
    s.services.dkim.create(domain).await.unwrap();
    s.probe("b@seed.example", "mail", "t-2").await;
    ProbeJob::new(s.services.clone()).tick().await.unwrap();
    let sent = s.mta.0.lock().unwrap();
    assert_eq!(sent[0].sender, "probe@signed.example");
}

#[tokio::test]
async fn a_simulated_mail_server_does_not_count_as_sent() {
    let Some(mut s) = setup().await else { return };
    s.services.submitter = Arc::new(StubSubmitter);
    let real = s.probe("a@seed.example", "mail", "t-1").await;
    ProbeJob::new(s.services.clone()).tick().await.unwrap();
    assert_eq!(s.get(real).await.status, "failed");

    s.services.simulated = true;
    let simulated = s.probe("b@seed.example", "mail", "t-2").await;
    ProbeJob::new(s.services.clone()).tick().await.unwrap();
    assert_eq!(s.get(simulated).await.status, "sent");
}

#[tokio::test]
async fn probes_sign_in_if_the_mail_server_asks_for_it() {
    let Some(mut s) = setup().await else { return };
    let injection = Arc::new(PgInjectionRepository::new(s.db.pool().clone()));
    s.services.injection = Some(injection.clone());
    let early = s.probe("a@seed.example", "mail", "t-1").await;
    let job = ProbeJob::new(s.services.clone());
    job.tick().await.unwrap();
    let probe = s.get(early).await;
    assert_eq!(probe.status, "failed");
    assert!(probe.reason.unwrap().contains("credential"));

    for name in ["off", "on"] {
        let created = injection.create(NewInjectionCredential {
            name: name.into(),
            username: name.into(),
            password_enc: s.services.cipher.encrypt_str("pw").unwrap(),
            max_recipients: 10,
        });
        let id = created.await.unwrap().id;
        injection.set_enabled(id, name == "on").await.unwrap();
    }
    s.probe("b@seed.example", "mail", "t-2").await;
    job.tick().await.unwrap();
    let sent = s.mta.0.lock().unwrap()[0].credentials.clone();
    assert_eq!(sent, Some(("on".into(), "pw".into())));
}
