//! T034 — bootstrap-owner semantics + the seeded-role / permission-vocabulary
//! sync guard. Requires dev storage; skips gracefully if Postgres is unreachable.

use std::sync::Arc;
use std::time::Duration;

use iris_auth::AuthService;
use iris_core::{builtin_role_permissions, role, Permission, RoleRepository, UserRepository};
use iris_db::{PgAuditRepository, PgRoleRepository, PgUserRepository};
use iris_secrets::Cipher;
use iris_testkit::{base_database_url, TestDb};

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

fn auth_service(db: &TestDb) -> (Arc<PgUserRepository>, AuthService) {
    let pool = db.pool().clone();
    let users = Arc::new(PgUserRepository::new(pool.clone()));
    let roles = Arc::new(PgRoleRepository::new(pool.clone()));
    let audit = Arc::new(PgAuditRepository::new(pool));
    let svc = AuthService::new(
        users.clone(),
        roles,
        audit,
        Cipher::from_bytes(&[3u8; 32]).unwrap(),
        "test-secret".into(),
        Duration::from_secs(60),
    );
    (users, svc)
}

#[tokio::test]
async fn bootstrap_owner_only_when_users_empty() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let (users, svc) = auth_service(&db);

    assert_eq!(users.count().await.unwrap(), 0);

    // First call creates the owner.
    let created = svc
        .ensure_bootstrap_owner("founder@example.com", "founder password!!")
        .await
        .unwrap();
    assert!(created, "owner should be created on empty DB");
    assert_eq!(users.count().await.unwrap(), 1);

    let rec = users
        .find_by_email("founder@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(rec.roles.contains(&role::OWNER.to_string()));

    // Second call must be a no-op (table no longer empty) — never a second owner.
    let created_again = svc
        .ensure_bootstrap_owner("intruder@example.com", "another password!!")
        .await
        .unwrap();
    assert!(!created_again, "bootstrap must not run when users exist");
    assert_eq!(users.count().await.unwrap(), 1);
    assert!(users
        .find_by_email("intruder@example.com")
        .await
        .unwrap()
        .is_none());
}

/// The SQL seed (migration 0002) must match the Rust permission vocabulary, so
/// drift between the two is caught here rather than in production.
#[tokio::test]
async fn seeded_role_permissions_match_vocabulary() {
    if !storage_available().await {
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool().clone();
    let roles = PgRoleRepository::new(pool);

    for name in [
        role::OWNER,
        role::OPERATOR,
        role::SECURITY_ADMIN,
        role::VIEWER,
    ] {
        let expected: std::collections::BTreeSet<String> = builtin_role_permissions(name)
            .unwrap()
            .into_iter()
            .map(|p: Permission| p.as_str().to_string())
            .collect();
        let got: std::collections::BTreeSet<String> = roles
            .permissions_for_roles(&[name.to_string()])
            .await
            .unwrap()
            .into_iter()
            .collect();
        assert_eq!(
            got, expected,
            "seeded permissions for {name} drifted from the vocabulary"
        );
    }
}
