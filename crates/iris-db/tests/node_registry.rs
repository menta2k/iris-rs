//! T010 — PgNodeRegistryRepository (spec 003 plane ②). Requires dev storage;
//! skips gracefully if Postgres is unreachable.

use chrono::Utc;
use iris_core::entity::{Listener, NodeRegistration};
use iris_core::{AppliedConfig, NodeRegistryRepository};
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
        node_id: None,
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
    assert!(repo.adopted("iris-1").await.unwrap().is_none());
    let config = AppliedConfig {
        snapshot: r#"{"a": 1}"#.into(),
        epoch: 7,
        checksum: "abc123".into(),
        policy_format: 1,
        ..AppliedConfig::default()
    };
    repo.set_adopted("iris-1", &config, "active", false)
        .await
        .unwrap();
    let own = repo.adopted("iris-1").await.unwrap().unwrap();
    assert_eq!((own.snapshot, own.epoch), (config.snapshot, 7));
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

/// Spec 008 (consolidation): the operator-settable per-node fact is now just the
/// kumo-proxy endpoint (listeners live in the shared catalog scoped by node_id;
/// egress IP ownership lives on VMTAs). A proxy edit overwrites the seeded value
/// and survives a subsequent node re-registration.
#[tokio::test]
async fn operator_proxy_write_overwrites_and_survives_reregistration() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let repo = PgNodeRegistryRepository::new(db.pool().clone());

    // First boot seeds identity (incl. proxy endpoint) from config.
    repo.upsert_identity(&reg("iris-2", &["203.0.113.20"], "10.70.0.40"))
        .await
        .unwrap();

    // Operator points the node at a new kumo-proxy endpoint.
    repo.set_proxy_endpoint("iris-2", Some("10.70.0.41:5000"))
        .await
        .unwrap();
    let got = repo.get("iris-2").await.unwrap().unwrap();
    assert_eq!(got.proxy_endpoint.as_deref(), Some("10.70.0.41:5000"));

    // A node restart re-registers its config identity; the operator edit wins.
    repo.upsert_identity(&reg("iris-2", &["203.0.113.20"], "10.70.0.40"))
        .await
        .unwrap();
    let got = repo.get("iris-2").await.unwrap().unwrap();
    assert_eq!(
        got.proxy_endpoint.as_deref(),
        Some("10.70.0.41:5000"),
        "operator proxy edit survives restart"
    );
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

/// Spec 008 upgrade path: identity stored on registry rows by <= v0.3.0 is carried
/// into the catalog, idempotently and without overriding operator choices.
#[tokio::test]
async fn registry_identity_seeds_catalog_scope() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();
    for (name, ip) in [
        ("v1", "203.0.113.5"),
        ("v2", "203.0.113.6"),
        ("v3", "203.0.113.7"),
    ] {
        sqlx::query("INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ($1, $2, 'x.test')")
            .bind(name)
            .bind(ip)
            .execute(pool)
            .await
            .unwrap();
    }
    // The operator already gave v3 to another node; the seed must not take it.
    sqlx::query("UPDATE vmtas SET owner_node = 'iris-9' WHERE name = 'v3'")
        .execute(pool)
        .await
        .unwrap();

    // Two nodes that, as is typical, both call their listener "mx".
    let repo = PgNodeRegistryRepository::new(pool.clone());
    let mut first = reg("iris-1", &["203.0.113.5", "203.0.113.7"], "10.70.0.31");
    first.listeners[0].relay_allowlist = vec!["10.0.0.0/8".into()];
    first.listeners[0].max_message_size = 1024;
    repo.upsert_identity(&first).await.unwrap();
    repo.upsert_identity(&reg("iris-2", &["203.0.113.6"], "10.70.0.32"))
        .await
        .unwrap();
    // Recreate the pre-upgrade state: registry rows exist, the catalog knows nothing
    // of them. Then run what migration 0022 runs, twice, to prove it is idempotent.
    sqlx::query("DELETE FROM listeners")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE vmtas SET owner_node = NULL WHERE name <> 'v3'")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("SELECT seed_node_scope(node_id) FROM cluster_nodes")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("SELECT seed_node_scope(node_id) FROM cluster_nodes")
        .execute(pool)
        .await
        .unwrap();

    use iris_core::repo::OutboundRepository;
    let outbound = iris_db::PgOutboundRepository::new(pool.clone());
    let listeners = outbound.list_listeners().await.unwrap();
    let got: Vec<_> = listeners
        .iter()
        .map(|l| (l.name.as_str(), l.bind.as_str(), l.node_id.as_deref()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("mx@iris-1", "10.70.0.31", Some("iris-1")),
            ("mx@iris-2", "10.70.0.32", Some("iris-2")),
        ]
    );
    assert_eq!(listeners[0].relay_allowlist, vec!["10.0.0.0/8".to_string()]);
    assert_eq!(listeners[0].max_message_size, 1024);
    assert_eq!(listeners[0].hostname, "mx.example.com");

    let vmtas = outbound.list_vmtas().await.unwrap();
    let owners: Vec<_> = vmtas.iter().map(|v| v.owner_node.as_deref()).collect();
    assert_eq!(owners, vec![Some("iris-1"), Some("iris-2"), Some("iris-9")]);
}
