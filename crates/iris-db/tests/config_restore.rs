//! Spec 011 US3: a restore changes everything or nothing, and gives the same policy.

use std::collections::BTreeSet;
use std::sync::Arc;

use iris_core::{DomainError, DomainResult, VersionId};
use iris_db::{PgAuditRepository, PgConfigCatalogRepository, PgConfigStateRepository};
use iris_mta::StubMta;
use iris_policy::{ApplyRequest, Entity, PolicyService};
use iris_testkit::{base_database_url, TestDb};

struct Setup {
    db: TestDb,
    service: PolicyService,
}

async fn setup() -> Option<Setup> {
    if sqlx::PgPool::connect(&base_database_url()).await.is_err() {
        eprintln!("skipping: Postgres not reachable (run docker compose up)");
        return None;
    }
    let db = TestDb::new().await;
    let pool = db.pool().clone();
    let service = PolicyService::new(
        Arc::new(PgConfigCatalogRepository::new(pool.clone())),
        Arc::new(PgConfigStateRepository::new(pool.clone())),
        Arc::new(PgAuditRepository::new(pool)),
        Arc::new(StubMta::new("/tmp/unused.lua", true)),
    );
    Some(Setup { db, service })
}

fn anything(_: &BTreeSet<Entity>) -> DomainResult<()> {
    Ok(())
}

impl Setup {
    async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql)
            .execute(self.db.pool())
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    async fn apply(&self) -> VersionId {
        let request = ApplyRequest::by("op@example.com");
        self.service.apply(&request).await.unwrap().1.version
    }

    async fn policy(&self) -> String {
        self.service.pending().await.unwrap().policy.content
    }

    async fn restore(&self, id: VersionId) -> DomainResult<()> {
        let base = self.service.restore_plan(id).await?.base_revision.0;
        self.service
            .restore(id, &base, "op@example.com", &anything)
            .await
            .map(drop)
    }

    /// Everything a restore can write, to show that nothing changed.
    async fn dump(&self) -> String {
        let mut all = String::new();
        for table in [
            "listeners",
            "vmtas",
            "vmta_groups",
            "vmta_group_members",
            "routing_rules",
            "dkim_domains",
            "tls_policies",
            "inbound_routes",
            "config_restore_pending",
        ] {
            let rows: Option<String> = sqlx::query_scalar(&format!(
                "SELECT json_agg(t ORDER BY t::text)::text FROM {table} t"
            ))
            .fetch_one(self.db.pool())
            .await
            .unwrap();
            all.push_str(&format!("{table}: {rows:?}\n"));
        }
        all
    }
}

const CONFIG: &str = "
    INSERT INTO listeners (name, kind, port, hostname) VALUES
        ('mx', 'inbound-mx', 25, 'mx.example.com'), ('sub', 'submission', 587, 'mx.example.com');
    INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES
        ('a', '10.0.0.1', 'a.example.com'), ('b', '10.0.0.2', 'b.example.com');
    INSERT INTO vmta_groups (name) VALUES ('pool'), ('spare');
    INSERT INTO vmta_group_members (group_id, vmta_id, weight)
        SELECT g.id, v.id, 10 FROM vmta_groups g, vmtas v;
    INSERT INTO routing_rules (priority, match_type, match_recipient, mailclass, egress_pool)
        VALUES (1, 'recipient_domain', 'example.com', 'bulk', 'pool'),
               (2, 'recipient_domain', 'example.org', 'news', 'spare');
    INSERT INTO dkim_domains (domain, selector, public_key, private_key)
        VALUES ('example.com', 's', 'pub', 'enc'), ('example.org', 's', 'pub', 'enc');
    INSERT INTO tls_policies (domain, mode) VALUES ('example.com', 'require');
    INSERT INTO inbound_routes (domain, type, destination, webhook_sign, webhook_secret)
        VALUES ('example.com', 'webhook', 'https://hook.example/x', true, 'enc'),
               ('example.org', 'maildir', '/mail', false, '');
";

/// Edits of every kind. Each test run uses a different subset and order.
const EDITS: [&str; 17] = [
    "UPDATE listeners SET port = 2525, allowed_from_domains = '{x.example}' WHERE name = 'sub'",
    "UPDATE listeners SET enabled = false WHERE name = 'mx'",
    "INSERT INTO listeners (name, kind, port, hostname) VALUES ('new', 'submission', 465, 'n.example')",
    "UPDATE vmtas SET name = 'swap' WHERE name = 'a'; UPDATE vmtas SET name = 'a' WHERE name = 'b';
     UPDATE vmtas SET name = 'b' WHERE name = 'swap'",
    "UPDATE vmtas SET ip_address = '10.9.9.9', enabled = false WHERE ip_address = '10.0.0.1'",
    "INSERT INTO vmtas (name, ip_address, ehlo_domain) VALUES ('new', '10.0.0.3', 'n.example')",
    "UPDATE vmta_group_members SET weight = weight + 1",
    "DELETE FROM vmta_group_members WHERE group_id = (SELECT id FROM vmta_groups WHERE name = 'pool')",
    "INSERT INTO vmta_groups (name) VALUES ('new')",
    "DELETE FROM vmta_groups WHERE name = 'spare'",
    "UPDATE routing_rules SET priority = 3 - priority",
    "DELETE FROM routing_rules WHERE priority = 1",
    "INSERT INTO routing_rules (priority, match_type, match_recipient, mailclass, egress_pool)
        VALUES (0, 'recipient_domain', 'new.example', 'bulk', 'pool')",
    "UPDATE dkim_domains SET enabled = NOT enabled WHERE domain = 'example.com'",
    "INSERT INTO tls_policies (domain, mode) VALUES ('new.example', 'relax')",
    "UPDATE tls_policies SET mode = 'disable' WHERE domain = 'example.com'",
    "UPDATE inbound_routes SET enabled = false, destination = '/other', type = 'maildir', webhook_sign = false",
];

/// SC-004.
#[tokio::test]
async fn a_restored_version_gives_the_same_policy() {
    for seed in 0..12_usize {
        let Some(s) = setup().await else { return };
        s.sql(CONFIG).await;
        let original = s.policy().await;
        let first = s.apply().await;
        let mut edits: Vec<_> = (0..EDITS.len())
            .filter(|i| seed == 0 || (i * 7 + seed * 5) % 3 != 0)
            .collect();
        edits.rotate_left(seed % 5);
        for i in &edits {
            s.sql(EDITS[*i]).await;
        }
        assert_ne!(s.policy().await, original, "seed {seed}");
        let second = s.apply().await;
        let edited = s.policy().await;

        s.restore(first)
            .await
            .unwrap_or_else(|e| panic!("seed {seed}: {e} {:?}", e.details));
        assert_eq!(s.policy().await, original, "seed {seed}: {edits:?}");
        let third = s.apply().await;
        let info = s.service.version(third).await.unwrap().info;
        assert_eq!((info.restored_from, info.active), (Some(first), true));

        // And forward again.
        s.restore(second)
            .await
            .unwrap_or_else(|e| panic!("seed {seed}: {e} {:?}", e.details));
        assert_eq!(s.policy().await, edited, "seed {seed}");
    }
}

#[tokio::test]
async fn a_failed_restore_changes_nothing() {
    let Some(s) = setup().await else { return };
    s.sql(CONFIG).await;
    let first = s.apply().await;
    s.sql(EDITS[0]).await;
    s.sql(EDITS[5]).await;
    s.sql(EDITS[11]).await;

    s.sql(
        "INSERT INTO vmtas (name, ip_address, ehlo_domain, enabled)
           VALUES ('z', '10.0.0.8', 'z', false)",
    )
    .await;

    // Another change after the plan was made. It is in a disabled entry, so that what
    // Apply would do stays the same.
    let base = s.service.restore_plan(first).await.unwrap().base_revision.0;
    let applies = s.service.pending().await.unwrap().revision;
    s.sql("UPDATE vmtas SET ip_address = '10.0.0.7' WHERE name = 'z'")
        .await;
    assert_eq!(s.service.pending().await.unwrap().revision, applies);
    let before = s.dump().await;
    let stale = s.service.restore(first, &base, "op", &anything).await;
    assert_eq!(stale.unwrap_err().code, "REVISION_CHANGED");
    assert_eq!(s.dump().await, before);

    // Not permitted.
    let base = s.service.restore_plan(first).await.unwrap().base_revision.0;
    let deny = |e: &BTreeSet<Entity>| match e.contains(&Entity::RoutingRule) {
        true => Err(DomainError::conflict("no")),
        false => Ok(()),
    };
    assert!(s.service.restore(first, &base, "op", &deny).await.is_err());
    assert_eq!(s.dump().await, before);

    // The last statement fails, after everything else was written.
    s.sql("ALTER TABLE config_restore_pending ADD CONSTRAINT broken CHECK (from_version < 0)")
        .await;
    assert!(s
        .service
        .restore(first, &base, "op", &anything)
        .await
        .is_err());
    assert_eq!(s.dump().await, before);
    s.sql("ALTER TABLE config_restore_pending DROP CONSTRAINT broken")
        .await;

    // Something is in the way.
    s.sql("DELETE FROM dkim_domains WHERE domain = 'example.org'")
        .await;
    let before = s.dump().await;
    let error = s.restore(first).await.unwrap_err();
    assert_eq!(error.code, "RESTORE_BLOCKED");
    let obstacles = error.details.unwrap()["obstacles"].to_string();
    assert!(obstacles.contains("example.org"), "{obstacles}");
    assert_eq!(s.dump().await, before);

    let failed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_entries WHERE action = 'kumo_config.restore' AND NOT success",
    )
    .fetch_one(s.db.pool())
    .await
    .unwrap();
    assert_eq!(failed, 4, "refusals are audited");
}

/// Newer entries and secrets survive; ids come back, so references stay valid.
#[tokio::test]
async fn newer_entries_are_disabled_and_secrets_stay() {
    let Some(s) = setup().await else { return };
    s.sql(CONFIG).await;
    let ids = "SELECT string_agg(id::text, ',' ORDER BY id) FROM routing_rules";
    let id_list = || async {
        sqlx::query_scalar::<_, String>(ids)
            .fetch_one(s.db.pool())
            .await
            .unwrap()
    };
    let before = id_list().await;
    s.sql("UPDATE inbound_routes SET destination = 'https://u:p@hook.example/?k=v' WHERE domain = 'example.com'")
        .await;
    let first = s.apply().await;
    for edit in [5, 11, 14, 16] {
        s.sql(EDITS[edit]).await;
    }
    s.sql("UPDATE inbound_routes SET destination = 'https://u:p@hook.example/?k=v', webhook_sign = true
           WHERE domain = 'example.com'").await;
    s.restore(first).await.unwrap();
    assert_eq!(id_list().await, before, "the deleted rule has its old id");
    for (sql, expected) in [
        (
            "SELECT enabled::text FROM vmtas WHERE name = 'new'",
            "false",
        ),
        (
            "SELECT webhook_secret FROM inbound_routes WHERE domain = 'example.com'",
            "enc",
        ),
        (
            "SELECT destination FROM inbound_routes WHERE domain = 'example.com'",
            "https://u:p@hook.example/?k=v",
        ),
        ("SELECT count(*)::text FROM tls_policies", "1"),
        (
            "SELECT restored_by FROM config_restore_pending",
            "op@example.com",
        ),
    ] {
        let got: String = sqlx::query_scalar(sql)
            .fetch_one(s.db.pool())
            .await
            .unwrap();
        assert_eq!(got, expected, "{sql}");
    }
}
