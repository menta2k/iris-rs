//! Fakes for tests of the policy service.
#![allow(dead_code)]

use std::sync::Mutex;

use async_trait::async_trait;
use iris_core::entity::{Listener, RoutingRule, Vmta, VmtaGroup, VmtaGroupMember};
use iris_core::{
    AppliedConfig, AppliedVersion, ApplyLock, AuditRecord, AuditRepository, ConfigCatalog,
    ConfigCatalogRepository, ConfigHistoryRepository, ConfigStateRepository, ConfigVersion,
    ConfigVersionInfo, DomainError, DomainResult, NewAuditEntry, Page, Pagination, RenderedPolicy,
    RestoreDecision, Revision, SavedVersion, VersionId,
};
use iris_mta::{ApplyOutcome, MtaAdapter, MtaCommand};
use uuid::Uuid;

// Records whether the MTA was ever asked to install (it must NOT be).
#[derive(Default)]
pub struct RecordingMta {
    pub installs: Mutex<usize>,
}
#[async_trait]
impl MtaAdapter for RecordingMta {
    async fn apply_config(&self, _: &RenderedPolicy, _: bool) -> DomainResult<ApplyOutcome> {
        *self.installs.lock().unwrap() += 1;
        Ok(ApplyOutcome {
            applied_path: "x".into(),
            restarted: false,
            manual_restart_required: false,
            summary: "x".into(),
        })
    }
    async fn execute(&self, _: MtaCommand) -> DomainResult<String> {
        Err(DomainError::internal("unused"))
    }
}

/// Keeps what was audited.
#[derive(Default)]
pub struct FakeAudit(pub Mutex<Vec<NewAuditEntry>>);
#[async_trait]
impl AuditRepository for FakeAudit {
    async fn record(&self, entry: NewAuditEntry) -> DomainResult<()> {
        self.0.lock().unwrap().push(entry);
        Ok(())
    }
    async fn search(&self, _: iris_core::model::Search) -> DomainResult<Page<AuditRecord>> {
        Err(DomainError::internal("unused"))
    }
}

/// A catalog that a test can change. `None` cannot be read.
#[derive(Default)]
pub struct FakeCatalog(pub Mutex<Option<ConfigCatalog>>);
impl FakeCatalog {
    pub fn with(catalog: ConfigCatalog) -> Self {
        Self(Mutex::new(Some(catalog)))
    }
    pub fn change(&self, change: impl FnOnce(&mut ConfigCatalog)) {
        change(self.0.lock().unwrap().as_mut().unwrap());
    }
}
#[async_trait]
impl ConfigCatalogRepository for FakeCatalog {
    async fn read(&self) -> DomainResult<ConfigCatalog> {
        let catalog = self.0.lock().unwrap().clone();
        catalog.ok_or_else(|| DomainError::dependency("database: down"))
    }
    async fn restore(
        &self,
        _: VersionId,
        _: &str,
        _: &dyn RestoreDecision,
    ) -> DomainResult<Revision> {
        Err(DomainError::internal("unused"))
    }
}

/// Keeps what was saved, as versions 1, 2, …
#[derive(Default)]
pub struct FakeState {
    pub saved: Mutex<Vec<AppliedVersion>>,
    pub down: bool,
}
#[async_trait]
impl ConfigStateRepository for FakeState {
    async fn get(&self) -> DomainResult<AppliedConfig> {
        let saved = self.saved.lock().unwrap();
        Ok(saved.last().map_or_else(AppliedConfig::default, |a| {
            let (snapshot, epoch) = a.published.clone().unwrap_or_default();
            AppliedConfig {
                content: a.content.clone(),
                checksum: a.checksum.clone(),
                init_checksum: a.init_checksum.clone(),
                snapshot,
                epoch,
                ..Default::default()
            }
        }))
    }
}
#[async_trait]
impl ConfigHistoryRepository for FakeState {
    async fn lock(&self) -> DomainResult<ApplyLock> {
        Ok(Box::new(()))
    }
    async fn save(&self, applied: &AppliedVersion) -> DomainResult<SavedVersion> {
        if self.down {
            return Err(DomainError::dependency("database: connection refused"));
        }
        let mut saved = self.saved.lock().unwrap();
        saved.push(applied.clone());
        Ok(SavedVersion {
            version: VersionId(saved.len() as i64),
            created: true,
            deployment: None,
        })
    }
    async fn versions(&self, _: Pagination) -> DomainResult<Page<ConfigVersionInfo>> {
        Err(DomainError::internal("unused"))
    }
    async fn version(&self, _: VersionId) -> DomainResult<ConfigVersion> {
        Err(DomainError::internal("unused"))
    }
    async fn active_version(&self) -> DomainResult<Option<ConfigVersion>> {
        let saved = self.saved.lock().unwrap();
        Ok(saved
            .last()
            .map(|a| version(saved.len() as i64, a.stored_snapshot.clone(), &a.revision.0)))
    }
}

pub fn version(id: i64, snapshot: serde_json::Value, revision: &str) -> ConfigVersion {
    ConfigVersion {
        info: ConfigVersionInfo {
            version: VersionId(id),
            created_at: chrono::Utc::now(),
            author: "a@example.com".into(),
            note: None,
            summary: serde_json::json!({}),
            restored_from: None,
            active: true,
        },
        revision: Revision(revision.into()),
        content: String::new(),
        policy_format: 1,
        epoch: 1,
        snapshot,
    }
}

pub fn listener(name: &str, node: Option<&str>) -> Listener {
    Listener {
        id: Uuid::new_v4(),
        name: name.into(),
        kind: "submission".into(),
        bind: "0.0.0.0".into(),
        port: 587,
        hostname: "mx.example.com".into(),
        relay_allowlist: vec![],
        tls_enabled: false,
        tls_cert_path: String::new(),
        tls_key_path: String::new(),
        require_auth: false,
        max_message_size: 0,
        allowed_from_domains: vec![],
        node_id: node.map(str::to_string),
        enabled: true,
    }
}

pub fn vmta(name: &str, ip: &str) -> Vmta {
    Vmta {
        id: Uuid::new_v4(),
        name: name.into(),
        ip_address: ip.into(),
        ehlo_domain: format!("{name}.example.com"),
        tls_mode: "opportunistic".into(),
        egress_identity: None,
        proxy_server: None,
        owner_node: None,
        enabled: true,
    }
}

pub fn group(name: &str, members: &[&Vmta]) -> VmtaGroup {
    VmtaGroup {
        id: Uuid::new_v4(),
        name: name.into(),
        enabled: true,
        members: members
            .iter()
            .map(|v| VmtaGroupMember {
                vmta_id: v.id,
                vmta_name: v.name.clone(),
                weight: 10,
            })
            .collect(),
    }
}

pub fn rule(priority: i32, pool: &str) -> RoutingRule {
    RoutingRule {
        name: String::new(),
        id: Uuid::new_v4(),
        priority,
        match_type: "recipient_domain".into(),
        match_header: None,
        match_conditions: serde_json::json!({}),
        match_recipient: Some("example.com".into()),
        match_sender_ip: None,
        match_sender_domain: None,
        mailclass: "bulk".into(),
        egress_pool: pool.into(),
        enabled: true,
    }
}
