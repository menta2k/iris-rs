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

/// Spec 003 (0012): config_state gains snapshot + policy_format; cluster_nodes
/// exists with the status enum + egress-IP ownership; cluster:write is granted.
#[tokio::test]
async fn migration_0012_config_propagation() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = iris_testkit::TestDb::new().await;

    // config_state gained snapshot (jsonb) + policy_format (int, >=1 default 1).
    for col in ["snapshot", "policy_format"] {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM information_schema.columns \
             WHERE table_schema = $1 AND table_name = 'config_state' AND column_name = $2)",
        )
        .bind(db.schema())
        .bind(col)
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert!(exists, "config_state.{col} should exist");
    }
    let pf: i32 = sqlx::query_scalar("SELECT policy_format FROM config_state WHERE id = 1")
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(pf, 1, "policy_format defaults to 1");

    // cluster_nodes table exists.
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.tables \
         WHERE table_schema = $1 AND table_name = 'cluster_nodes')",
    )
    .bind(db.schema())
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert!(exists, "cluster_nodes table should exist");

    // The status CHECK rejects an unknown status.
    let bad = sqlx::query("INSERT INTO cluster_nodes (node_id, status) VALUES ('n1', 'bogus')")
        .execute(db.pool())
        .await;
    assert!(bad.is_err(), "status CHECK should reject an unknown value");

    // cluster:write is granted to operator.
    let granted: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM role_permissions rp JOIN roles r ON r.id = rp.role_id \
         WHERE r.name = 'operator' AND rp.permission = 'cluster:write')",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    assert!(granted, "operator should have cluster:write");
}

/// Spec 009 (0023): the reliability tables exist with their constraints, and
/// applying it to a database that already holds data keeps that data.
#[tokio::test]
async fn migration_0023_runtime_reliability() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();

    // Rebuild the pre-0023 shape, add data, then run the migration text again.
    for sql in [
        "DROP TABLE worker_status, soft_bounce_counters, suppression_import, suppression_cache_sync",
        "DROP SEQUENCE suppression_cache_sync_version_seq",
        "DROP INDEX suppression_address_lower_idx, dsn_stream_id_idx",
        "ALTER TABLE dsn_messages DROP COLUMN stream_id",
        "INSERT INTO suppression_entries (address, reason) VALUES ('Old@Example.com', 'manual')",
        "INSERT INTO dsn_messages (recipient, raw) VALUES ('old@example.com', 'x')",
        include_str!("../migrations/0023_runtime_reliability.sql"),
    ] {
        sqlx::raw_sql(sql).execute(pool).await.unwrap();
    }

    let kept: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM suppression_entries) + (SELECT count(*) FROM dsn_messages WHERE stream_id IS NULL)",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(kept, 2, "existing rows survive");
    let import_open: bool =
        sqlx::query_scalar("SELECT completed_at IS NULL FROM suppression_import WHERE id = 1")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(import_open, "the import starts out incomplete");

    for bad in [
        "INSERT INTO suppression_import (id) VALUES (2)",
        "INSERT INTO soft_bounce_counters (address, count) VALUES ('a@b.c', 0)",
        "INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at) VALUES ('n','w','bogus',now(),now())",
        "INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at, restarts) VALUES ('n','w','running',now(),now(),-1)",
        "INSERT INTO worker_status (node_id, worker, state, heartbeat_at, started_at, last_error) VALUES ('n','w','running',now(),now(),repeat('x',501))",
    ] {
        assert!(
            sqlx::query(bad).execute(pool).await.is_err(),
            "constraint should reject: {bad}"
        );
    }
}

/// Undo 0024, so that a test can apply it to a database that holds data.
const BEFORE_0024: &str = "
    DROP TABLE alert_outbox;
    DROP TABLE retention_state, notification_channels;
    ALTER TABLE acme_certificates
        DROP CONSTRAINT acme_certificates_status_check, DROP CONSTRAINT acme_certificates_active_check,
        DROP COLUMN last_error, DROP COLUMN attempts, DROP COLUMN next_attempt_at,
        DROP COLUMN fingerprint, DROP COLUMN dns_provider_id;
    ALTER TABLE acme_accounts DROP COLUMN credentials_enc;
    ALTER TABLE dns_providers DROP CONSTRAINT dns_providers_name_check, DROP CONSTRAINT dns_providers_driver_check;
    ALTER TABLE monitoring_probes
        DROP CONSTRAINT monitoring_probes_status_check, DROP CONSTRAINT monitoring_probes_placement_check,
        ALTER COLUMN status SET DEFAULT 'sent';
";
const MIGRATION_0024: &str = include_str!("../migrations/0024_live_integrations.sql");

/// Spec 010 (0024) on an empty database: nothing to protect, so deleting old
/// data needs no confirmation, and the constraints hold.
#[tokio::test]
async fn migration_0024_on_an_empty_database() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();
    let confirmed: bool =
        sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM retention_state WHERE id = 1")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(confirmed, "a new installation is confirmed");

    for bad in [
        "INSERT INTO retention_state (id) VALUES (2)",
        "INSERT INTO acme_certificates (domain, status) VALUES ('a.example', 'bogus')",
        "INSERT INTO acme_certificates (domain, status) VALUES ('a.example', 'active')",
        "INSERT INTO acme_certificates (domain, attempts) VALUES ('a.example', -1)",
        "INSERT INTO acme_certificates (domain, last_error) VALUES ('a.example', repeat('x', 501))",
        "INSERT INTO acme_certificates (domain, dns_provider_id) VALUES ('a.example', gen_random_uuid())",
        "INSERT INTO dns_providers (name, driver) VALUES ('x', 'route53')",
        "INSERT INTO dns_providers (name, driver) VALUES ('', 'cloudflare')",
        "INSERT INTO notification_channels (name, kind, target) VALUES ('x', 'sms', 'y')",
        "INSERT INTO notification_channels (name, kind, target) VALUES (repeat('x', 65), 'email', 'y')",
    ] {
        assert!(
            sqlx::query(bad).execute(pool).await.is_err(),
            "constraint should reject: {bad}"
        );
    }
}

/// Spec 010 (0024) on a database in use: what was never real is relabelled, and
/// deleting old data waits for a confirmation.
#[tokio::test]
async fn migration_0024_on_a_populated_database() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();
    for sql in [
        BEFORE_0024,
        "INSERT INTO acme_certificates (domain, status, expires_at) VALUES
            ('stub.example', 'active', now()), ('waiting.example', 'pending', NULL)",
        "INSERT INTO monitoring_accounts (provider, host, username, password)
            VALUES ('p', 'h', 'u', 'x')",
        "INSERT INTO monitoring_probes (account_id, subject, token, status, placement)
            SELECT id, 's', t, st, pl FROM monitoring_accounts,
            (VALUES ('t1', 'sent', NULL), ('t2', 'fetched', 'inbox')) AS v (t, st, pl)",
        "INSERT INTO mail_records (kumo_id, type, occurred_at) VALUES ('k1', 'Delivery', now())",
        MIGRATION_0024,
    ] {
        sqlx::raw_sql(sql).execute(pool).await.unwrap();
    }

    let statuses: Vec<(String, String)> = sqlx::query_as(
        "SELECT domain, status FROM acme_certificates
         UNION ALL SELECT token, status FROM monitoring_probes ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let expected = [
        ("stub.example", "simulated"),
        ("t1", "failed"),
        ("t2", "fetched"),
        ("waiting.example", "pending"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()));
    assert_eq!(statuses, expected);

    let confirmed: bool =
        sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM retention_state WHERE id = 1")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(!confirmed, "existing data is not deleted unasked");
}

/// Spec 010 (0025): any old data that a policy could delete needs a confirmation.
#[tokio::test]
async fn migration_0025_asks_again_if_there_is_other_data() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let again = format!(
        "DROP FUNCTION mail_record_is_new(text, timestamptz); {}",
        include_str!("../migrations/0025_retention.sql")
    );
    for (sql, expected) in [
        ("SELECT 1", true),
        (
            "INSERT INTO audit_entries (action, success) VALUES ('x', true)",
            false,
        ),
    ] {
        sqlx::raw_sql(sql).execute(db.pool()).await.unwrap();
        sqlx::raw_sql(&again).execute(db.pool()).await.unwrap();
        let confirmed: bool =
            sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM retention_state")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(confirmed, expected);
    }
}

/// Undo 0026.
const BEFORE_0026: &str = "
    DROP TABLE config_restore_pending, config_versions;
    DROP FUNCTION config_versions_are_immutable();
    ALTER TABLE config_state DROP COLUMN version;
";
const MIGRATION_0026: &str = include_str!("../migrations/0026_config_history.sql");

/// Spec 011 (0026): what a cluster has published becomes the first version, without
/// passwords. A standalone server has no snapshot stored, so its history starts with
/// the next apply.
#[tokio::test]
async fn migration_0026_keeps_the_active_configuration() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let redis = "redis://:LEAK@h:6379/0?password=LEAK";
    let hooks = [
        "https://h/?key=LEAK",
        r#"http://h/?a="LEAK""#,
        "https://u:LEA'LEAK@h/x",
        r"https://u:LE\'LEAK@h/x",
        "https://u:LEAK/LEAK@h/x",
        "https://h/x#LEAK",
        "http://[::1]:80/a",
        "/mail",
    ];
    let lua = |s: &str| s.replace('\\', r"\\").replace('\'', r"\'");
    let policy = |url: &dyn Fn(&str) -> String| {
        let mut all = vec![format!("node = '{}' }}", lua(&url(redis)))];
        all.extend(hooks.iter().map(|h| format!("'{}'", lua(&url(h)))));
        all.join("\n")
    };
    let content = policy(&|u| u.to_string());
    let snapshot = serde_json::json!({
        "global": { "suppression_redis_url": redis, "verp": { "enabled": false } },
        "inbound_routes": hooks.map(|h| serde_json::json!({ "destination": h })),
    });
    for (snapshot, versions) in [(serde_json::json!({}), 0), (snapshot, 1)] {
        let db = TestDb::new().await;
        sqlx::raw_sql(BEFORE_0026).execute(db.pool()).await.unwrap();
        sqlx::query(
            "UPDATE config_state SET content = $1, checksum = 'c', init_checksum = 'i',
                 snapshot = $2, epoch = 3, applied_by = 'op'",
        )
        .bind(&content)
        .bind(&snapshot)
        .execute(db.pool())
        .await
        .unwrap();
        sqlx::raw_sql(MIGRATION_0026)
            .execute(db.pool())
            .await
            .unwrap();
        let rows = sqlx::query("SELECT * FROM config_versions")
            .fetch_all(db.pool())
            .await
            .unwrap();
        assert_eq!(rows.len(), versions);
        let active: Option<i64> = sqlx::query_scalar("SELECT version FROM config_state")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(active, (versions == 1).then_some(1));
        for r in rows {
            // SQL and Rust mask the same way.
            let mut expected = snapshot.clone();
            iris_core::mask_strings(&mut expected);
            assert_eq!(r.get::<serde_json::Value, _>("snapshot"), expected);
            let masked: String = r.get("content");
            assert_eq!(masked, policy(&iris_core::mask_credentials));
            assert!(!masked.contains("LEAK") && !expected.to_string().contains("LEAK"));
            let (author, revision): (String, String) = (r.get("author"), r.get("revision"));
            assert_eq!((author.as_str(), revision.as_str()), ("op", "c"));
            assert_eq!(r.get::<i64, _>("epoch"), 3);
        }
        // The active configuration itself still has its password.
        let kept: String = sqlx::query_scalar("SELECT content FROM config_state")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(kept, content);
    }
}

const BEFORE_0033: &str = "
    DROP TABLE warmup_events;
    DROP TABLE warmup_schedules;
    ALTER TABLE ip_health DROP COLUMN reverse_dns;
    CREATE TABLE warmup_schedules (
        id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
        vmta_id    uuid REFERENCES vmtas(id) ON DELETE CASCADE,
        ip         text,
        curve      jsonb NOT NULL DEFAULT '{}'::jsonb,
        status     text NOT NULL DEFAULT 'active',
        stage      integer NOT NULL DEFAULT 0,
        started_at timestamptz,
        created_at timestamptz NOT NULL DEFAULT now(),
        updated_at timestamptz NOT NULL DEFAULT now()
    );
";
const MIGRATION_0033: &str = include_str!("../migrations/0033_ip_reputation.sql");

/// Spec 016 FR-008: an upgrade does not make old warm-ups limit mail.
#[tokio::test]
async fn migration_0033_turns_old_warm_ups_into_drafts() {
    if !storage_available().await {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return;
    }
    let db = TestDb::new().await;
    let pool = db.pool();
    sqlx::raw_sql(BEFORE_0033).execute(pool).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES
             ('a', '192.0.2.1', 'a.example'), ('b', '192.0.2.2', 'b.example'),
             ('c', '192.0.2.2', 'c.example');
         INSERT INTO warmup_schedules (ip, status, stage) VALUES
             ('192.0.2.1', 'active', 3), ('192.0.2.2', 'whatever', 1), ('192.0.2.9', 'completed', 9);
         INSERT INTO warmup_schedules (vmta_id, status) SELECT id, 'active' FROM vmtas
             WHERE name = 'a';",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::raw_sql(MIGRATION_0033).execute(pool).await.unwrap();

    let found: Vec<(Option<String>, Option<String>, String, i32)> = sqlx::query_as(
        "SELECT w.ip, v.name, w.status, w.stage FROM warmup_schedules w
         LEFT JOIN vmtas v ON v.id = w.vmta_id ORDER BY w.ip",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let row = |ip: Option<&str>, name: Option<&str>, status: &str| {
        (
            ip.map(String::from),
            name.map(String::from),
            status.to_string(),
            0,
        )
    };
    assert_eq!(
        found,
        [
            row(Some("192.0.2.1"), Some("a"), "draft"),
            row(Some("192.0.2.2"), None, "draft"),
            row(Some("192.0.2.9"), None, "completed"),
            row(None, Some("a"), "draft"),
        ]
    );
    for bad in [
        "UPDATE warmup_schedules SET status = 'active'",
        "UPDATE warmup_schedules SET stage = 1",
        "UPDATE warmup_schedules SET plan = '{0}'",
        "UPDATE warmup_schedules SET plan = '{50}', status = 'active' WHERE vmta_id IS NOT NULL",
        "UPDATE warmup_schedules SET max_bounce_rate = 0",
    ] {
        assert!(sqlx::query(bad).execute(pool).await.is_err(), "{bad}");
    }
}
