//! `iris-testkit` — shared test harness. [`TestDb`] gives each test an isolated
//! Postgres schema with all migrations applied, cleaned up on drop. Redis helpers
//! hand out unique stream names so stream tests don't collide.
//!
//! Base connections come from env (`IRIS_TEST_DATABASE_URL`, `IRIS_TEST_REDIS_URL`)
//! and fall back to the dev docker-compose defaults.

mod dns;
mod proxy;
mod settings;

pub use dns::FakeDns;
pub use proxy::RedisProxy;
pub use settings::FakeSettings;

use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use uuid::Uuid;

/// Base Postgres DSN for tests.
#[must_use]
pub fn base_database_url() -> String {
    std::env::var("IRIS_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://iris:iris@localhost:5432/iris?sslmode=disable".into())
}

/// Local tests may skip storage when no database is configured.
/// An explicit test URL (including CI) makes connectivity mandatory.
pub async fn postgres_available() -> bool {
    if std::env::var_os("IRIS_TEST_DATABASE_URL").is_some() {
        return true; // TestDb::new fails loudly on a connection or migration error.
    }
    PgPoolOptions::new()
        .max_connections(1)
        .connect(&base_database_url())
        .await
        .is_ok()
}

/// Base Redis URL for tests.
#[must_use]
pub fn test_redis_url() -> String {
    std::env::var("IRIS_TEST_REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379".into())
}

/// A short unique identifier (hex) for naming schemas, streams, groups.
#[must_use]
pub fn unique(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4().simple())
}

/// An isolated test database: a dedicated Postgres schema with migrations applied.
#[derive(Debug)]
pub struct TestDb {
    pool: PgPool,
    schema: String,
    base_dsn: String,
}

impl TestDb {
    /// Create a fresh isolated schema, apply migrations, and return the handle.
    ///
    /// # Panics
    /// Panics if the base Postgres is unreachable or migrations fail — tests
    /// require the dev storage (docker compose) to be running.
    pub async fn new() -> Self {
        let base_dsn = base_database_url();
        let schema = unique("t");

        // Create the schema via a short admin connection.
        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect(&base_dsn)
            .await
            .expect("connect to base Postgres (is docker compose up?)");
        admin
            .execute(format!("CREATE SCHEMA \"{schema}\"").as_str())
            .await
            .expect("create test schema");
        admin.close().await;

        // Pool whose every connection runs inside the test schema.
        let schema_for_hook = schema.clone();
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .after_connect(move |conn, _meta| {
                let schema = schema_for_hook.clone();
                Box::pin(async move {
                    conn.execute(format!("SET search_path TO \"{schema}\", public").as_str())
                        .await?;
                    // Tells the cleanup which connections belong to this test.
                    conn.execute(format!("SET application_name TO '{schema}'").as_str())
                        .await?;
                    Ok(())
                })
            })
            .connect(&base_dsn)
            .await
            .expect("connect test pool");

        iris_db::run_migrations(&pool)
            .await
            .expect("apply migrations in test schema");

        Self {
            pool,
            schema,
            base_dsn,
        }
    }

    /// The migrated pool (scoped to the test schema).
    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// The test schema name.
    #[must_use]
    pub fn schema(&self) -> &str {
        &self.schema
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        // Best-effort cleanup: drop the schema from a dedicated runtime so we do
        // not require an async Drop.
        let schema = self.schema.clone();
        let dsn = self.base_dsn.clone();
        let _ = std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => return,
            };
            rt.block_on(async move {
                if let Ok(admin) = PgPoolOptions::new().max_connections(1).connect(&dsn).await {
                    // A transaction that failed last may still be open: its rollback is
                    // queued on the runtime of the test, which waits for this thread.
                    // Without this, dropping the schema would wait for its locks forever.
                    let _ = sqlx::query(
                        "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity
                         WHERE application_name = $1",
                    )
                    .bind(&schema)
                    .execute(&admin)
                    .await;
                    let _ = admin
                        .execute(format!("DROP SCHEMA IF EXISTS \"{schema}\" CASCADE").as_str())
                        .await;
                    admin.close().await;
                }
            });
        })
        .join();
    }
}
