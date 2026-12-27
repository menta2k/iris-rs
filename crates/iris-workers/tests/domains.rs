//! Spec 018 US4/US5 — the jobs that check domains and end key rotations.

use std::sync::Arc;

use chrono::{Duration, Utc};
use iris_core::repo::NewDkimDomain;
use iris_core::{
    ConfigStateRepository, DkimRepository, DkimRotationRepository, DomainHealthRepository,
};
use iris_db::{
    PgConfigStateRepository, PgDkimRepository, PgDkimRotationRepository, PgDomainHealthRepository,
    PgOutboundRepository,
};
use iris_testkit::{FakeDns, TestDb};
use iris_workers::{DomainChecker, DomainHealthJob, Job, KeyFilesJob, RetireKeysJob};
use uuid::Uuid;

async fn add(db: &TestDb, domain: &str) -> Uuid {
    let new = NewDkimDomain {
        domain: domain.into(),
        selector: "old".into(),
        private_key_enc: "OLD".into(),
        public_key: "oldpub".into(),
    };
    let repo = PgDkimRepository::new(db.pool().clone());
    repo.create(new).await.unwrap().id
}

async fn exec(db: &TestDb, sql: &str) {
    sqlx::query(sql).execute(db.pool()).await.unwrap();
}

#[tokio::test]
async fn due_domains_are_checked_and_gone_ones_forgotten() {
    let db = TestDb::new().await;
    let health = Arc::new(PgDomainHealthRepository::new(db.pool().clone()));
    for domain in ["A.test", "b.test", "off.test"] {
        add(&db, domain).await;
    }
    exec(
        &db,
        "UPDATE dkim_domains SET enabled = false WHERE domain = 'off.test'",
    )
    .await;
    exec(
        &db,
        "INSERT INTO domain_health VALUES ('gone.test', 'ok', '[]', now(), now())",
    )
    .await;
    let dns = Arc::new(FakeDns::default());
    let job = DomainHealthJob::new(Arc::new(DomainChecker::new(
        Arc::new(PgDkimRepository::new(db.pool().clone())),
        Arc::new(PgOutboundRepository::new(db.pool().clone())),
        health.clone(),
        dns.clone(),
    )));
    job.tick().await.unwrap();
    let names = |all: Vec<iris_core::domain_health::DomainHealth>| {
        all.into_iter().map(|h| h.domain).collect::<Vec<_>>()
    };
    assert_eq!(names(health.list().await.unwrap()), ["a.test", "b.test"]);

    // Not again before it is due.
    exec(&db, "UPDATE domain_health SET checked_at = now() - interval '5 hours 40 minutes' WHERE domain = 'a.test'").await;
    let before = health.get("b.test").await.unwrap().unwrap().checked_at;
    dns.set_mx("a.test", &["mx.test"]);
    dns.set_mx("b.test", &["mx.test"]);
    job.tick().await.unwrap();
    assert_eq!(
        health.get("b.test").await.unwrap().unwrap().checked_at,
        before
    );
    assert_eq!(health.changes("a.test", 9).await.unwrap().len(), 1);

    let cutoff = Utc::now() + Duration::minutes(1);
    health.prune(cutoff).await.unwrap();
    assert!(health.changes("a.test", 9).await.unwrap().is_empty());
}

/// Both keys are deployed until the old one is not needed; then it is deleted everywhere.
#[tokio::test]
async fn the_old_key_is_kept_for_a_week_and_then_deleted() {
    let db = TestDb::new().await;
    let dir = std::env::temp_dir().join(iris_testkit::unique("keys"));
    std::fs::create_dir_all(&dir).unwrap();
    // Read when a path is made; no other test of this file uses it.
    std::env::set_var("IRIS_DKIM_KEY_DIR", &dir);

    let dkim = PgDkimRepository::new(db.pool().clone());
    let rotations = Arc::new(PgDkimRotationRepository::new(db.pool().clone()));
    let state: Arc<dyn ConfigStateRepository> =
        Arc::new(PgConfigStateRepository::new(db.pool().clone()));
    let id = add(&db, "r.test").await;
    let keys = || async {
        let mut all: Vec<_> = dkim
            .signing_material()
            .await
            .unwrap()
            .into_iter()
            .map(|(_, selector, key)| (selector, key))
            .collect();
        all.sort();
        all
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());

    rotations.start(id, "new", "NEW", "newpub").await.unwrap();
    assert_eq!(keys().await, [pair("old", "OLD")], "not before the switch");
    assert!(rotations.switch(id, "new", "another").await.is_err());
    rotations.switch(id, "new", "newpub").await.unwrap();
    assert_eq!(keys().await, [pair("new", "NEW"), pair("old", "OLD")]);

    assert_eq!(rotations.list().await.unwrap()[0].public_key, "oldpub");
    let old_file = iris_policy::snapshot::dkim_key_path("old", "r.test");
    std::fs::create_dir_all(std::path::Path::new(&old_file).parent().unwrap()).unwrap();
    std::fs::write(&old_file, "old").unwrap();
    let policy = dir.join("policy.lua");
    let retire = RetireKeysJob::new(rotations.clone(), state);
    let files = KeyFilesJob::new(rotations.clone(), policy.clone());

    retire.tick().await.unwrap();
    assert_eq!(keys().await.len(), 2, "too early");
    exec(
        &db,
        "UPDATE dkim_rotations SET switched_at = now() - interval '8 days'",
    )
    .await;
    sqlx::query("UPDATE config_state SET content = $1")
        .bind(format!("key = '{old_file}'"))
        .execute(db.pool())
        .await
        .unwrap();
    retire.tick().await.unwrap();
    assert_eq!(keys().await.len(), 2, "the switch was never applied");
    exec(&db, "UPDATE config_state SET content = ''").await;
    // A node that was left out signs with it.
    exec(&db, r#"INSERT INTO cluster_nodes (node_id, hostname, last_seen, adopted_snapshot)
        VALUES ('n1', 'n1', now(), '{"dkim_signers": [{"domain": "r.test", "selector": "old", "key_path": "x"}]}')"#).await;
    exec(&db, "INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at) VALUES ('n1', 'w', 'running', now(), now())").await;
    files.tick().await.unwrap();
    retire.tick().await.unwrap();
    assert_eq!(keys().await.len(), 2, "n1 has not taken the new key");
    assert!(std::path::Path::new(&old_file).exists(), "not retired yet");
    exec(
        &db,
        r#"UPDATE cluster_nodes SET adopted_snapshot = '{"dkim_signers": []}'"#,
    )
    .await;
    retire.tick().await.unwrap();
    // The operator hides the finished rotation; the file is still deleted.
    rotations.remove(id).await.unwrap();
    assert_eq!(keys().await, [pair("new", "NEW")]);

    std::fs::write(&policy, format!("key = '{old_file}'")).unwrap();
    files.tick().await.unwrap();
    assert!(
        std::path::Path::new(&old_file).exists(),
        "this node still uses it"
    );
    std::fs::write(&policy, "").unwrap();
    files.tick().await.unwrap();
    assert!(!std::path::Path::new(&old_file).exists());
    files.tick().await.unwrap();

    rotations
        .start(id, "next", "NEXT", "nextpub")
        .await
        .unwrap();
    rotations.remove(id).await.unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
