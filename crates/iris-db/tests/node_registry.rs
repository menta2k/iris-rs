//! T010 — PgNodeRegistryRepository (spec 003 plane ②). Requires dev storage;
//! skips gracefully if Postgres is unreachable.

use chrono::Utc;
use iris_core::entity::{Listener, NodeRegistration};
use iris_core::NodeRegistryRepository;
use iris_db::PgNodeRegistryRepository;
use iris_testkit::{base_database_url, TestDb};
use uuid::Uuid;

async fn storage_available() -> bool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&base_database_url())
        .await
        .map(|p| {
            drop(p);
            true
        })
        .unwrap_or(false)
}

fn listener(bind: &str) -> Listener {
    Listener {
        id: Uuid::new_v4(),
        name: "mx".into(),
        kind: "inbound-mx".into(),
        bind: bind.into(),
        port: 2525,
        hostname: "mx.example.com".into(),
        relay_allowlist: vec![],
        tls_enabled: false,
        tls_cert_path: String::new(),
        tls_key_path: String::new(),
        require_auth: false,
        max_message_size: 0,
        allowed_from_domains: vec![],
        enabled: true,
    }
}

fn reg(node_id: &str, ips: &[&str], bind: &str) -> NodeRegistration {
    NodeRegistration {
        node_id: node_id.into(),
        listeners: vec![listener(bind)],
        hostname: format!("{node_id}.example.com"),
        spool_data_path: "/var/spool/kumomta/data".into(),
        spool_meta_path: "/var/spool/kumomta/meta".into(),
        owned_egress_ips: ips.iter().map(|s| (*s).to_string()).collect(),
        proxy_endpoint: Some(format!("{bind}:5000")),
        policy_format_supported: 1,
    }
}

#[tokio::test]
async fn upsert_get_list_and_adopted_roundtrip() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgNodeRegistryRepository::new(db.pool().clone());

    repo.upsert_identity(&reg("iris-1", &["203.0.113.5"], "10.70.0.31"))
        .await
        .unwrap();

    let got = repo.get("iris-1").await.unwrap().expect("node present");
    assert_eq!(got.node_id, "iris-1");
    assert_eq!(got.status, "catching_up", "new node starts catching_up");
    assert_eq!(got.owned_egress_ips, vec!["203.0.113.5".to_string()]);
    assert_eq!(got.hostname, "iris-1.example.com");
    assert_eq!(got.listeners.len(), 1);
    assert_eq!(got.listeners[0].bind, "10.70.0.31");
    assert_eq!(got.adopted_epoch, 0, "no epoch adopted yet");
    assert!(got.last_seen <= Utc::now());

    // Record a reconcile result.
    repo.set_adopted("iris-1", 7, "abc123", "active")
        .await
        .unwrap();
    let got = repo.get("iris-1").await.unwrap().unwrap();
    assert_eq!(got.adopted_epoch, 7);
    assert_eq!(got.adopted_checksum, "abc123");
    assert_eq!(got.status, "active");

    // Re-registration MUST NOT reset adopted state (FR-016) and, per spec 008
    // (seed-once), MUST NOT overwrite the authoritative identity fields
    // (listeners/owned_egress_ips/proxy_endpoint) — only config-owned fields
    // (hostname/spool) and liveness refresh.
    let mut rereg = reg("iris-1", &["203.0.113.5", "203.0.113.9"], "10.70.0.99");
    rereg.hostname = "iris-1-renamed.example.com".into();
    repo.upsert_identity(&rereg).await.unwrap();
    let got = repo.get("iris-1").await.unwrap().unwrap();
    assert_eq!(got.adopted_epoch, 7, "re-registration keeps adopted epoch");
    assert_eq!(
        got.owned_egress_ips,
        vec!["203.0.113.5".to_string()],
        "seed-once: identity preserved across re-registration"
    );
    assert_eq!(
        got.listeners[0].bind, "10.70.0.31",
        "seed-once: listeners preserved across re-registration"
    );
    assert_eq!(
        got.hostname, "iris-1-renamed.example.com",
        "config-owned hostname still refreshes on re-registration"
    );

    let all = repo.list().await.unwrap();
    assert_eq!(all.len(), 1);
}

/// Spec 008 (T009/T022/T025): operator writes overwrite the authoritative
/// identity, and those edits survive a subsequent node re-registration.
#[tokio::test]
async fn operator_writes_overwrite_and_survive_reregistration() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgNodeRegistryRepository::new(db.pool().clone());

    // First boot seeds identity from config.
    repo.upsert_identity(&reg("iris-2", &["203.0.113.20"], "10.70.0.40"))
        .await
        .unwrap();

    // Operator replaces the listener set and egress identity.
    let mut submit = listener("10.70.0.41");
    submit.name = "submit".into();
    submit.kind = "submission".into();
    submit.port = 587;
    repo.set_listeners("iris-2", std::slice::from_ref(&submit))
        .await
        .unwrap();
    repo.set_egress("iris-2", &["203.0.113.21".into()], Some("10.70.0.41:5000"))
        .await
        .unwrap();

    let got = repo.get("iris-2").await.unwrap().unwrap();
    assert_eq!(got.listeners.len(), 1);
    assert_eq!(got.listeners[0].name, "submit");
    assert_eq!(got.listeners[0].port, 587);
    assert_eq!(got.owned_egress_ips, vec!["203.0.113.21".to_string()]);
    assert_eq!(got.proxy_endpoint.as_deref(), Some("10.70.0.41:5000"));

    // A node restart re-registers its config identity; the operator edits win.
    repo.upsert_identity(&reg("iris-2", &["203.0.113.20"], "10.70.0.40"))
        .await
        .unwrap();
    let got = repo.get("iris-2").await.unwrap().unwrap();
    assert_eq!(
        got.listeners[0].name, "submit",
        "operator listener edit survives restart"
    );
    assert_eq!(
        got.owned_egress_ips,
        vec!["203.0.113.21".to_string()],
        "operator egress edit survives restart"
    );
    assert_eq!(got.proxy_endpoint.as_deref(), Some("10.70.0.41:5000"));
}

#[tokio::test]
async fn owner_of_ip_detects_conflict_and_excludes_self() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgNodeRegistryRepository::new(db.pool().clone());

    repo.upsert_identity(&reg("iris-1", &["203.0.113.5"], "10.70.0.31"))
        .await
        .unwrap();

    // Another node claiming the same IP is detected as owned by iris-1.
    let owner = repo.owner_of_ip("203.0.113.5", "iris-2").await.unwrap();
    assert_eq!(owner.as_deref(), Some("iris-1"), "conflict detected");

    // iris-1 re-registering its own IP is not a self-conflict (excluded).
    let owner = repo.owner_of_ip("203.0.113.5", "iris-1").await.unwrap();
    assert_eq!(owner, None, "a node does not conflict with itself");

    // An unclaimed IP has no owner.
    let owner = repo.owner_of_ip("203.0.113.99", "iris-2").await.unwrap();
    assert_eq!(owner, None);
}
