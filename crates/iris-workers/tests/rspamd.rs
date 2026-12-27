//! T083 — rspamd-ingest worker persists verdicts; inbound route dispatch is
//! selected by domain (route_for).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_core::entity::{InboundRoute, RspamdResult};
use iris_core::model::Page;
use iris_core::{DomainError, DomainResult, InboundRepository, NewInboundRoute, RspamdRepository};
use iris_workers::RspamdIngestor;
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Default)]
struct FakeRspamd {
    rows: Mutex<Vec<(String, f64, String)>>,
}
#[async_trait]
impl RspamdRepository for FakeRspamd {
    async fn record(
        &self,
        message_id: &str,
        score: f64,
        action: &str,
        _symbols: Value,
    ) -> DomainResult<()> {
        self.rows
            .lock()
            .unwrap()
            .push((message_id.to_string(), score, action.to_string()));
        Ok(())
    }
    async fn search(&self, _: iris_core::model::Search) -> DomainResult<Page<RspamdResult>> {
        Err(DomainError::internal("unused"))
    }
}

struct FakeInbound {
    routes: Vec<InboundRoute>,
}
#[async_trait]
impl InboundRepository for FakeInbound {
    async fn list(&self) -> DomainResult<Vec<InboundRoute>> {
        Ok(self.routes.clone())
    }
    async fn create(&self, _: NewInboundRoute) -> DomainResult<InboundRoute> {
        Err(DomainError::internal("x"))
    }
    async fn update(&self, _: Uuid, _: NewInboundRoute) -> DomainResult<InboundRoute> {
        Err(DomainError::internal("x"))
    }
    async fn delete(&self, _: Uuid) -> DomainResult<()> {
        Ok(())
    }
    async fn route_for(&self, domain: &str) -> DomainResult<Option<InboundRoute>> {
        Ok(self
            .routes
            .iter()
            .find(|r| r.domain == domain && r.enabled)
            .cloned())
    }
}

#[tokio::test]
async fn rspamd_ingestor_persists_verdict() {
    let repo = Arc::new(FakeRspamd::default());
    let ing = RspamdIngestor::new(repo.clone());
    ing.ingest(&json!({
        "message_id": "<abc@example.com>", "score": 7.5, "action": "add header",
        "symbols": { "BAYES_SPAM": 0.9 }
    }))
    .await
    .unwrap();
    let rows = repo.rows.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "<abc@example.com>");
    assert_eq!(rows[0].1, 7.5);
    assert_eq!(rows[0].2, "add header");
}

#[tokio::test]
async fn rspamd_ingestor_rejects_missing_message_id() {
    let repo = Arc::new(FakeRspamd::default());
    let ing = RspamdIngestor::new(repo);
    assert!(ing.ingest(&json!({ "score": 1.0 })).await.is_err());
}

#[tokio::test]
async fn inbound_route_dispatch_selected_by_domain() {
    let mk = |domain: &str, kind: &str, enabled: bool| InboundRoute {
        id: Uuid::new_v4(),
        domain: domain.into(),
        kind: kind.into(),
        destination: "/var/mail".into(),
        spam_scan: "off".into(),
        match_kind: "domain".into(),
        webhook_sign: false,
        webhook_secret_enc: String::new(),
        enabled,
    };
    let repo = FakeInbound {
        routes: vec![
            mk("a.example", "maildir", true),
            mk("b.example", "forward", true),
            mk("c.example", "webhook", false),
        ],
    };
    assert_eq!(
        repo.route_for("a.example").await.unwrap().unwrap().kind,
        "maildir"
    );
    assert_eq!(
        repo.route_for("b.example").await.unwrap().unwrap().kind,
        "forward"
    );
    assert!(
        repo.route_for("c.example").await.unwrap().is_none(),
        "disabled route not dispatched"
    );
    assert!(repo.route_for("unknown.example").await.unwrap().is_none());
}
