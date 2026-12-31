//! Reads the whole configuration at one moment, and restores it (spec 011).

use async_trait::async_trait;
use iris_core::{
    CatalogCredential, CatalogDkim, CatalogInbound, ConfigCatalog, ConfigCatalogRepository,
    DomainError, DomainResult, InboundRouteEntry, RestoreDecision, Revision, TlsPolicyEntry,
    VersionId, VmtaGroup, VmtaGroupMember, WarmupSource,
};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::config_restore::write;
use super::map_sqlx;
use super::outbound::{row_to_listener, row_to_routing, row_to_vmta};

#[derive(Debug, Clone)]
pub struct PgConfigCatalogRepository {
    pool: PgPool,
}

impl PgConfigCatalogRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

async fn rows(tx: &mut PgConnection, sql: &str) -> DomainResult<Vec<PgRow>> {
    sqlx::query(sql).fetch_all(tx).await.map_err(map_sqlx)
}

async fn groups(tx: &mut PgConnection) -> DomainResult<Vec<VmtaGroup>> {
    let members = rows(
        tx,
        "SELECT m.group_id, m.vmta_id, m.weight, v.name AS vmta_name
         FROM vmta_group_members m JOIN vmtas v ON v.id = m.vmta_id ORDER BY v.name",
    )
    .await?;
    let of_group = |id: Uuid| {
        members
            .iter()
            .filter(|m| m.get::<Uuid, _>("group_id") == id)
            .map(|m| VmtaGroupMember {
                vmta_id: m.get("vmta_id"),
                vmta_name: m.get("vmta_name"),
                weight: m.get("weight"),
            })
            .collect()
    };
    let groups = rows(tx, "SELECT * FROM vmta_groups ORDER BY name").await?;
    Ok(groups
        .iter()
        .map(|g| VmtaGroup {
            id: g.get("id"),
            name: g.get("name"),
            enabled: g.get("enabled"),
            members: of_group(g.get("id")),
        })
        .collect())
}

fn inbound(r: &PgRow) -> CatalogInbound {
    CatalogInbound {
        route: InboundRouteEntry {
            domain: r.get("domain"),
            kind: r.get("type"),
            destination: r.get("destination"),
            spam_scan: r.get("spam_scan"),
            webhook_sign: r.get("webhook_sign"),
            match_kind: r.get("match_kind"),
        },
        enabled: r.get("enabled"),
        has_secret: r.get("has_secret"),
    }
}

/// Everything, as the transaction of `tx` sees it.
async fn read(tx: &mut PgConnection) -> DomainResult<ConfigCatalog> {
    let listeners = rows(tx, "SELECT * FROM listeners ORDER BY name").await?;
    let vmtas = rows(tx, "SELECT * FROM vmtas ORDER BY name").await?;
    let vmta_groups = groups(tx).await?;
    let rules = rows(tx, "SELECT * FROM routing_rules ORDER BY priority, id").await?;
    // Only while a domain is being set up, and only to a group that can send.
    let tests = rows(
        tx,
        "SELECT o.domain, o.pool, o.test_token FROM domain_onboardings o
         JOIN vmta_groups g ON g.name = o.pool AND g.enabled
         WHERE o.state = 'in_progress' ORDER BY o.domain",
    )
    .await?;
    let dkim = rows(
        tx,
        "SELECT domain, selector, enabled FROM dkim_domains ORDER BY domain",
    )
    .await?;
    let tls = rows(tx, "SELECT domain, mode FROM tls_policies ORDER BY domain").await?;
    let routes = rows(
        tx,
        "SELECT *, webhook_secret <> '' AS has_secret FROM inbound_routes ORDER BY domain",
    )
    .await?;
    let credentials = rows(
        tx,
        "SELECT username, enabled FROM injection_credentials ORDER BY username",
    )
    .await?;
    let nodes = rows(tx, "SELECT node_id FROM cluster_nodes ORDER BY node_id").await?;
    let warmups = rows(
        tx,
        "SELECT v.id, v.name, v.ip_address, w.plan[1] AS first_day
         FROM warmup_schedules w JOIN vmtas v ON v.id = w.vmta_id
         WHERE w.status IN ('active', 'paused') AND v.enabled ORDER BY v.name",
    )
    .await?;
    let global = sqlx::query(
        "SELECT bounce_domain, signed_return_addresses, record_message_events,
                cluster_throttles, add_message_id, max_retry_secs, record_message_facts,
                COALESCE(g.name, v.name, '') AS default_route
         FROM global_settings s
         LEFT JOIN vmtas v ON v.id = s.default_vmta_id
         LEFT JOIN vmta_groups g ON g.id = s.default_vmta_group_id
         WHERE s.id = 1",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    let modes = rows(tx, "SELECT cause, mode FROM cause_policies ORDER BY cause").await?;
    let on = |cause: Option<&str>, mode: &str| {
        modes.iter().any(|r| {
            r.get::<&str, _>("mode") == mode && cause.is_none_or(|c| r.get::<&str, _>("cause") == c)
        })
    };
    let causes = iris_core::snapshot::CauseSwitches {
        count_attempts: on(None, "on") || on(None, "watch"),
        end_waiting: on(None, "on"),
        refuse_missing_domains: on(Some("domain_missing"), "on"),
    };
    Ok(ConfigCatalog {
        causes,
        max_retry_secs: global
            .as_ref()
            .and_then(|r| r.get::<Option<i32>, _>("max_retry_secs"))
            .and_then(|secs| u32::try_from(secs).ok()),
        listeners: listeners.iter().map(row_to_listener).collect(),
        vmtas: vmtas.iter().map(row_to_vmta).collect(),
        vmta_groups,
        routing_rules: rules.iter().map(row_to_routing).collect(),
        onboarding_tests: tests
            .iter()
            .map(|r| iris_core::snapshot::OnboardingRoute {
                token_hash: iris_core::onboarding::token_hash(r.get("test_token")),
                pool: r.get("pool"),
                domain: r.get("domain"),
            })
            .collect(),
        dkim: dkim
            .iter()
            .map(|r| CatalogDkim {
                domain: r.get("domain"),
                selector: r.get("selector"),
                enabled: r.get("enabled"),
            })
            .collect(),
        tls_policies: tls
            .iter()
            .map(|r| TlsPolicyEntry {
                domain: r.get("domain"),
                mode: r.get("mode"),
            })
            .collect(),
        inbound_routes: routes.iter().map(inbound).collect(),
        credentials: credentials
            .iter()
            .map(|r| CatalogCredential {
                username: r.get("username"),
                enabled: r.get("enabled"),
            })
            .collect(),
        bounce_domain: global
            .as_ref()
            .map_or_else(String::new, |r| r.get("bounce_domain")),
        signed_return_addresses: global
            .as_ref()
            .is_some_and(|r| r.get("signed_return_addresses")),
        default_route: global
            .as_ref()
            .map_or_else(String::new, |r| r.get("default_route")),
        cluster_throttles: global.as_ref().is_some_and(|r| r.get("cluster_throttles")),
        add_message_id: global.as_ref().is_some_and(|r| r.get("add_message_id")),
        record_message_facts: global
            .as_ref()
            .is_some_and(|r| r.get("record_message_facts")),
        record_message_events: global.is_some_and(|r| r.get("record_message_events")),
        warmups: warmups
            .iter()
            .map(|r| WarmupSource {
                id: r.get("id"),
                name: r.get("name"),
                ip: r.get("ip_address"),
                first_day: r.get("first_day"),
            })
            .collect(),
        nodes: nodes.iter().map(|r| r.get("node_id")).collect(),
    })
}

/// Nobody can change these while a restore decides and writes; reading goes on.
const LOCK_CATALOG: &str =
    "LOCK TABLE listeners, vmtas, vmta_groups, vmta_group_members, routing_rules, dkim_domains,
         tls_policies, inbound_routes, injection_credentials, global_settings, cluster_nodes
     IN SHARE ROW EXCLUSIVE MODE";

#[async_trait]
impl ConfigCatalogRepository for PgConfigCatalogRepository {
    async fn read(&self) -> DomainResult<ConfigCatalog> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let catalog = read(&mut tx).await?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(catalog)
    }

    async fn restore(
        &self,
        from: VersionId,
        restored_by: &str,
        decision: &dyn RestoreDecision,
    ) -> DomainResult<Revision> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        for sql in ["SET LOCAL lock_timeout = '10s'", LOCK_CATALOG] {
            sqlx::query(sql).execute(&mut *tx).await.map_err(|e| {
                let locked = matches!(&e, sqlx::Error::Database(db)
                    if matches!(db.code().as_deref(), Some("55P03" | "40P01")));
                if locked {
                    DomainError::conflict("the configuration is being changed; try again")
                } else {
                    map_sqlx(e)
                }
            })?;
        }
        let change = decision.decide(&read(&mut tx).await?)?;
        write(&mut tx, &change).await?;
        let revision = decision.revision(&read(&mut tx).await?)?;
        sqlx::query(
            "INSERT INTO config_restore_pending (id, from_version, revision, restored_by)
             VALUES (1, $1, $2, $3)
             ON CONFLICT (id) DO UPDATE SET from_version = EXCLUDED.from_version,
                 revision = EXCLUDED.revision, restored_by = EXCLUDED.restored_by",
        )
        .bind(from.0)
        .bind(&revision.0)
        .bind(restored_by)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(revision)
    }
}
