//! T091 — probe fetch → placement + events, with a stubbed mailbox + in-memory
//! repo. Verifies the reconciler decrypts creds, resolves placement, persists
//! it, and records a `placement` event; an unknown token lands as missing.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::{MonitoringAccount, MonitoringProbe, ProbeEvent};
use iris_core::model::{Page, Pagination};
use iris_core::{DomainError, DomainResult, MonitoringRepository, NewMonitoringAccount};
use iris_monitoring::StubFetcher;
use iris_secrets::Cipher;
use iris_workers::MonitoringReconciler;
use serde_json::Value;
use uuid::Uuid;

struct FakeRepo {
    account: MonitoringAccount,
    enc_password: String,
    probes: Mutex<Vec<MonitoringProbe>>,
    events: Mutex<Vec<(Uuid, String)>>,
}

#[async_trait]
impl MonitoringRepository for FakeRepo {
    async fn list_accounts(&self) -> DomainResult<Vec<MonitoringAccount>> {
        Ok(vec![self.account.clone()])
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
            .ok_or_else(|| DomainError::not_found("no probe"))
    }
    async fn probe_raw(&self, _: Uuid) -> DomainResult<Option<String>> {
        Ok(None)
    }
    async fn set_probe_placement(
        &self,
        id: Uuid,
        placement: &str,
        _raw: Option<&str>,
    ) -> DomainResult<MonitoringProbe> {
        let mut probes = self.probes.lock().unwrap();
        let p = probes
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| DomainError::not_found("no probe"))?;
        p.placement = Some(placement.to_string());
        p.status = "fetched".to_string();
        Ok(p.clone())
    }
    async fn record_event(&self, probe_id: Uuid, event: &str, _detail: Value) -> DomainResult<()> {
        self.events
            .lock()
            .unwrap()
            .push((probe_id, event.to_string()));
        Ok(())
    }
    async fn list_events(&self, _: Uuid) -> DomainResult<Vec<ProbeEvent>> {
        Ok(vec![])
    }
    async fn pending_probes(&self) -> DomainResult<Vec<MonitoringProbe>> {
        Ok(self
            .probes
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.status == "sent")
            .cloned()
            .collect())
    }
}

fn probe(token: &str) -> MonitoringProbe {
    MonitoringProbe {
        id: Uuid::new_v4(),
        account_id: Uuid::new_v4(),
        subject: format!("iris probe {token}"),
        token: token.into(),
        status: "sent".into(),
        placement: None,
        sent_at: chrono::Utc::now(),
        fetched_at: None,
    }
}

#[tokio::test]
async fn reconcile_sets_placement_and_events() {
    let cipher = Cipher::from_bytes(&[9u8; 32]).unwrap();
    let enc = cipher.encrypt_str("secret-pass").unwrap();
    let account = MonitoringAccount {
        id: Uuid::new_v4(),
        provider: "gmail".into(),
        protocol: "imap".into(),
        host: "imap.example".into(),
        port: 993,
        username: "probe@example".into(),
        enabled: true,
    };
    let inbox = probe("ping-inbox");
    let spam = probe("ping-spam");
    let gone = probe("ping-missing");
    let (inbox_id, spam_id, gone_id) = (inbox.id, spam.id, gone.id);
    let repo = Arc::new(FakeRepo {
        account,
        enc_password: enc,
        probes: Mutex::new(vec![inbox, spam, gone]),
        events: Mutex::new(vec![]),
    });

    let reconciler = MonitoringReconciler::new(repo.clone(), Arc::new(StubFetcher::new()), cipher);
    let done = reconciler.reconcile_once().await.unwrap();
    assert_eq!(done, 3);

    assert_eq!(
        repo.get_probe(inbox_id).await.unwrap().placement.as_deref(),
        Some("inbox")
    );
    assert_eq!(
        repo.get_probe(spam_id).await.unwrap().placement.as_deref(),
        Some("spam")
    );
    assert_eq!(
        repo.get_probe(gone_id).await.unwrap().placement.as_deref(),
        Some("missing")
    );

    let events = repo.events.lock().unwrap();
    assert_eq!(events.iter().filter(|(_, e)| e == "placement").count(), 3);
}
