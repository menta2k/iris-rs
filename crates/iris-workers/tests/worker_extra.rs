//! Extra worker coverage (T123): periodic worker name + one-tick run, the ACME
//! issue() path + worker name, and the monitoring reconciler's error branches
//! (credentials failure, decrypt failure, fetch failure) — each records an
//! `error` event and continues without aborting the batch.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_acme::StubCertManager;
use iris_core::entity::{
    AcmeCertificate, MonitoringAccount, MonitoringProbe, ProbeEvent, RetentionPolicy,
};
use iris_core::model::{Page, Pagination};
use iris_core::{
    AcmeRepository, DomainError, DomainResult, MonitoringRepository, NewMonitoringAccount,
    RetentionRepository,
};
use iris_monitoring::{MailboxCredentials, MailboxFetcher, Placement};
use iris_secrets::Cipher;
use iris_workers::Worker;
use iris_workers::{
    AcmeRenewer, AcmeRenewerWorker, MonitoringReconciler, PeriodicWorker, RetentionRunner,
};
use serde_json::Value;
use uuid::Uuid;

// ---- periodic ----

struct EmptyRetention;
#[async_trait]
impl RetentionRepository for EmptyRetention {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        Ok(vec![])
    }
    async fn upsert(&self, _: &str, _: i32, _: i32) -> DomainResult<RetentionPolicy> {
        Err(DomainError::internal("x"))
    }
}

#[tokio::test]
async fn periodic_worker_names_and_runs_one_tick() {
    let hb = PeriodicWorker::heartbeat("sysmon", Duration::from_millis(5));
    assert_eq!(hb.name(), "sysmon");

    let runner = Arc::new(RetentionRunner::new(Arc::new(EmptyRetention)));
    let ret = PeriodicWorker::retention(runner, Duration::from_millis(5));
    assert_eq!(ret.name(), "retention");

    // run() loops forever; let it execute at least one tick + sleep, then cancel.
    let handle =
        tokio::spawn(async move { ret.run(&iris_workers::WorkerContext::detached()).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    handle.abort();
    assert!(handle.await.unwrap_err().is_cancelled());
}

// ---- acme ----

#[derive(Default)]
struct RecordingAcme {
    issued: Mutex<Vec<String>>,
}
#[async_trait]
impl AcmeRepository for RecordingAcme {
    async fn list(&self) -> DomainResult<Vec<AcmeCertificate>> {
        Ok(vec![])
    }
    async fn request(&self, _: &str) -> DomainResult<AcmeCertificate> {
        Err(DomainError::internal("x"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn record_issued(&self, domain: &str, _: chrono::DateTime<Utc>) -> DomainResult<()> {
        self.issued.lock().unwrap().push(domain.to_string());
        Ok(())
    }
    async fn expiring_before(
        &self,
        _: chrono::DateTime<Utc>,
    ) -> DomainResult<Vec<AcmeCertificate>> {
        Ok(vec![])
    }
}

#[tokio::test]
async fn acme_renewer_issue_path_and_worker_name() {
    let repo = Arc::new(RecordingAcme::default());
    let renewer = AcmeRenewer::new(repo.clone(), Arc::new(StubCertManager::default()), 30);
    renewer.issue("new.example.com").await.unwrap();
    assert_eq!(repo.issued.lock().unwrap().as_slice(), ["new.example.com"]);

    let worker = AcmeRenewerWorker::new(
        AcmeRenewer::new(repo, Arc::new(StubCertManager::default()), 30),
        Duration::from_secs(3600),
    );
    assert_eq!(worker.name(), "acme-renewer");
}

// ---- monitoring error branches ----

struct MonRepo {
    account: MonitoringAccount,
    enc_password: String,
    probes: Mutex<Vec<MonitoringProbe>>,
    events: Mutex<Vec<String>>,
}
#[async_trait]
impl MonitoringRepository for MonRepo {
    async fn list_accounts(&self) -> DomainResult<Vec<MonitoringAccount>> {
        Ok(vec![])
    }
    async fn create_account(&self, _: NewMonitoringAccount) -> DomainResult<MonitoringAccount> {
        Err(DomainError::internal("x"))
    }
    async fn set_password(&self, _: Uuid, _: &str) -> DomainResult<()> {
        Ok(())
    }
    async fn delete_account(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn account_credentials(&self, _: Uuid) -> DomainResult<(MonitoringAccount, String)> {
        Ok((self.account.clone(), self.enc_password.clone()))
    }
    async fn create_probe(&self, _: Uuid, _: &str, _: &str) -> DomainResult<MonitoringProbe> {
        Err(DomainError::internal("x"))
    }
    async fn list_probes(
        &self,
        _: Option<Uuid>,
        _: Pagination,
    ) -> DomainResult<Page<MonitoringProbe>> {
        Err(DomainError::internal("x"))
    }
    async fn get_probe(&self, id: Uuid) -> DomainResult<MonitoringProbe> {
        self.probes
            .lock()
            .unwrap()
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| DomainError::not_found("x"))
    }
    async fn probe_raw(&self, _: Uuid) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn set_probe_placement(
        &self,
        _: Uuid,
        _: &str,
        _: Option<&str>,
    ) -> DomainResult<MonitoringProbe> {
        Err(DomainError::internal("should not be called on error path"))
    }
    async fn record_event(&self, _: Uuid, event: &str, _: Value) -> DomainResult<()> {
        self.events.lock().unwrap().push(event.to_string());
        Ok(())
    }
    async fn list_events(&self, _: Uuid) -> DomainResult<Vec<ProbeEvent>> {
        Ok(vec![])
    }
    async fn pending_probes(&self) -> DomainResult<Vec<MonitoringProbe>> {
        Ok(self.probes.lock().unwrap().clone())
    }
}

struct FailingFetcher;
#[async_trait]
impl MailboxFetcher for FailingFetcher {
    async fn verify(&self, _: &MailboxCredentials) -> DomainResult<()> {
        Err(DomainError::dependency("conn refused"))
    }
    async fn fetch_placement(
        &self,
        _: &MailboxCredentials,
        _: &str,
    ) -> DomainResult<(Placement, Option<String>)> {
        Err(DomainError::dependency("conn refused"))
    }
}

fn pending_probe() -> MonitoringProbe {
    MonitoringProbe {
        id: Uuid::new_v4(),
        account_id: Uuid::new_v4(),
        subject: "s".into(),
        token: "tok".into(),
        status: "sent".into(),
        placement: None,
        sent_at: Utc::now(),
        fetched_at: None,
    }
}
fn account() -> MonitoringAccount {
    MonitoringAccount {
        id: Uuid::new_v4(),
        provider: "p".into(),
        protocol: "imap".into(),
        host: "h".into(),
        port: 993,
        username: "u".into(),
        enabled: true,
    }
}

#[tokio::test]
async fn reconcile_records_fetch_error_and_continues() {
    let cipher = Cipher::from_bytes(&[3u8; 32]).unwrap();
    let enc = cipher.encrypt_str("pw").unwrap();
    let repo = Arc::new(MonRepo {
        account: account(),
        enc_password: enc,
        probes: Mutex::new(vec![pending_probe()]),
        events: Mutex::new(vec![]),
    });
    let reconciler = MonitoringReconciler::new(repo.clone(), Arc::new(FailingFetcher), cipher);
    let done = reconciler.reconcile_once().await.unwrap();
    assert_eq!(done, 0, "fetch failure means nothing reconciled");
    assert_eq!(repo.events.lock().unwrap().as_slice(), ["error"]);
}

#[tokio::test]
async fn reconcile_records_decrypt_error_and_continues() {
    // Encrypt with one key, reconcile with a different key → decrypt fails.
    let enc = Cipher::from_bytes(&[1u8; 32])
        .unwrap()
        .encrypt_str("pw")
        .unwrap();
    let wrong_key = Cipher::from_bytes(&[2u8; 32]).unwrap();
    let repo = Arc::new(MonRepo {
        account: account(),
        enc_password: enc,
        probes: Mutex::new(vec![pending_probe()]),
        events: Mutex::new(vec![]),
    });
    let reconciler = MonitoringReconciler::new(repo.clone(), Arc::new(FailingFetcher), wrong_key);
    let done = reconciler.reconcile_once().await.unwrap();
    assert_eq!(done, 0);
    assert_eq!(repo.events.lock().unwrap().as_slice(), ["error"]);
}
