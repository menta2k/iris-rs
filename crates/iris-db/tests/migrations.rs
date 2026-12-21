//! T016/T017 — verify migrations apply cleanly and create the core schema,
//! including the TimescaleDB hypertables. Requires dev storage running
//! (docker compose up). Skips gracefully if Postgres is unreachable.

use iris_testkit::{base_database_url, TestDb};
use sqlx::Row;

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

#[tokio::test]
async fn migrations_create_core_tables() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;

    // All core tables exist in the test schema.
    for table in [
        "roles",
        "role_permissions",
        "users",
        "user_roles",
        "config_state",
        "audit_entries",
        "worker_error_logs",
    ] {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM information_schema.tables \
             WHERE table_schema = $1 AND table_name = $2)",
        )
        .bind(db.schema())
        .bind(table)
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert!(exists, "table {table} should exist");
    }

    // config_state is seeded as a singleton.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM config_state")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(count, 1, "config_state singleton row present");

    // audit_entries is a hypertable.
    let is_hypertable: Option<String> = sqlx::query(
        "SELECT hypertable_name FROM timescaledb_information.hypertables \
         WHERE hypertable_schema = $1 AND hypertable_name = 'audit_entries'",
    )
    .bind(db.schema())
    .fetch_optional(db.pool())
    .await
    .unwrap()
    .map(|r| r.get("hypertable_name"));
    assert_eq!(is_hypertable.as_deref(), Some("audit_entries"));
}
