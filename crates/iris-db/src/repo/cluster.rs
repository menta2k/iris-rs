//! sqlx implementation of the cluster node registry (`cluster_nodes`, spec 003
//! plane ②). Facts are upserted via leader-validated registration; convergence
//! state (adopted epoch/checksum/status) is written by the node itself.

use async_trait::async_trait;
use iris_core::deployment::Maintenance;
use iris_core::entity::{ClusterNode, NodeRegistration};
use iris_core::repo::{AppliedConfig, NodeRegistryRepository};
use iris_core::DomainResult;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// Postgres-backed [`NodeRegistryRepository`].
#[derive(Debug, Clone)]
pub struct PgNodeRegistryRepository {
    pool: PgPool,
}

impl PgNodeRegistryRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn row_to_node(r: &sqlx::postgres::PgRow) -> DomainResult<ClusterNode> {
    let listeners: String = r.get("listeners");
    let owned: String = r.get("owned_egress_ips");
    Ok(ClusterNode {
        node_id: r.get("node_id"),
        status: r.get("status"),
        listeners: serde_json::from_str(&listeners).unwrap_or_default(),
        hostname: r.get("hostname"),
        spool_data_path: r.get("spool_data_path"),
        spool_meta_path: r.get("spool_meta_path"),
        owned_egress_ips: serde_json::from_str(&owned).unwrap_or_default(),
        proxy_endpoint: r.get("proxy_endpoint"),
        adopted_epoch: r.get("adopted_epoch"),
        adopted_checksum: r.get("adopted_checksum"),
        policy_format_supported: r.get("policy_format_supported"),
        last_seen: r.get("last_seen"),
        maintenance: r
            .get::<Option<_>, _>("maintenance_since")
            .map(|since| Maintenance {
                since,
                by: r.get::<Option<_>, _>("maintenance_by").unwrap_or_default(),
                reason: r
                    .get::<Option<_>, _>("maintenance_reason")
                    .unwrap_or_default(),
                refuses_since: r.get("maintenance_refuses_since"),
            }),
    })
}

const SELECT_COLS: &str = "node_id, status, listeners::text AS listeners, hostname,
    spool_paths->>'data' AS spool_data_path, spool_paths->>'meta' AS spool_meta_path,
    owned_egress_ips::text AS owned_egress_ips, proxy_endpoint,
    adopted_epoch, adopted_checksum, policy_format_supported, last_seen,
    maintenance_since, maintenance_by, maintenance_reason, maintenance_refuses_since";

#[async_trait]
impl NodeRegistryRepository for PgNodeRegistryRepository {
    async fn upsert_identity(&self, reg: &NodeRegistration) -> DomainResult<()> {
        let listeners = serde_json::to_string(&reg.listeners).unwrap_or_else(|_| "[]".into());
        let owned = serde_json::to_string(&reg.owned_egress_ips).unwrap_or_else(|_| "[]".into());
        let spool = serde_json::json!({ "data": reg.spool_data_path, "meta": reg.spool_meta_path })
            .to_string();
        // Facts only: never touch adopted_* or operator intent (FR-012/016). On a
        // first insert the node starts `catching_up`; a re-registration keeps the
        // node's current status (its reconcile owns that).
        //
        // Spec 008 (seed-once): the registry is authoritative for per-node
        // *identity* (listeners, owned_egress_ips, proxy_endpoint). Config seeds
        // those fields on the FIRST registration (INSERT); a re-registration
        // PRESERVES them (so operator edits survive restarts) and refreshes only
        // the config-owned fields (hostname, spool_paths), liveness (last_seen),
        // and the supported policy format.
        //
        // A first registration also seeds the shared catalog (listeners scoped to
        // this node, VMTA owners) from the declared identity, in the same
        // transaction so a node is never registered without its seed.
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted: bool = sqlx::query_scalar(
            "INSERT INTO cluster_nodes
               (node_id, status, listeners, hostname, spool_paths, owned_egress_ips,
                proxy_endpoint, policy_format_supported, last_seen)
             VALUES ($1, 'catching_up', $2::jsonb, $3, $4::jsonb, $5::jsonb, $6, $7, now())
             ON CONFLICT (node_id) DO UPDATE SET
               hostname = EXCLUDED.hostname, spool_paths = EXCLUDED.spool_paths,
               policy_format_supported = EXCLUDED.policy_format_supported, last_seen = now()
             RETURNING (xmax = 0)",
        )
        .bind(&reg.node_id)
        .bind(&listeners)
        .bind(&reg.hostname)
        .bind(&spool)
        .bind(&owned)
        .bind(&reg.proxy_endpoint)
        .bind(reg.policy_format_supported)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if inserted {
            sqlx::query("SELECT seed_node_scope($1)")
                .bind(&reg.node_id)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)
    }

    async fn list(&self) -> DomainResult<Vec<ClusterNode>> {
        let q = format!("SELECT {SELECT_COLS} FROM cluster_nodes ORDER BY node_id");
        let rows = sqlx::query(&q)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        rows.iter().map(row_to_node).collect()
    }

    async fn get(&self, node_id: &str) -> DomainResult<Option<ClusterNode>> {
        let q = format!("SELECT {SELECT_COLS} FROM cluster_nodes WHERE node_id = $1");
        let row = sqlx::query(&q)
            .bind(node_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        row.as_ref().map(row_to_node).transpose()
    }

    async fn set_adopted(
        &self,
        node_id: &str,
        config: &AppliedConfig,
        status: &str,
        refuses_mail: bool,
    ) -> DomainResult<()> {
        sqlx::query(
            "UPDATE cluster_nodes
             SET adopted_epoch = $2, adopted_checksum = $3, status = $4, last_seen = now(),
                 adopted_snapshot = $5::jsonb, adopted_format = $6,
                 maintenance_refuses_since =
                     CASE WHEN $7 THEN coalesce(maintenance_refuses_since, now()) END
             WHERE node_id = $1",
        )
        .bind(node_id)
        .bind(config.epoch)
        .bind(&config.checksum)
        .bind(status)
        .bind(&config.snapshot)
        .bind(config.policy_format)
        .bind(refuses_mail)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn adopted(&self, node_id: &str) -> DomainResult<Option<AppliedConfig>> {
        let row = sqlx::query(
            "SELECT adopted_snapshot::text AS snapshot, adopted_epoch, adopted_checksum,
                    adopted_format FROM cluster_nodes
             WHERE node_id = $1 AND adopted_snapshot IS NOT NULL AND adopted_format IS NOT NULL",
        )
        .bind(node_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row.map(|r| AppliedConfig {
            snapshot: r.get("snapshot"),
            epoch: r.get("adopted_epoch"),
            checksum: r.get("adopted_checksum"),
            policy_format: r.get("adopted_format"),
            ..AppliedConfig::default()
        }))
    }

    async fn list_with_adopted(
        &self,
    ) -> DomainResult<Vec<(ClusterNode, Option<serde_json::Value>)>> {
        let q = format!(
            "SELECT {SELECT_COLS}, CASE WHEN adopted_format IS NOT NULL THEN adopted_snapshot END AS snapshot
             FROM cluster_nodes ORDER BY node_id"
        );
        let rows = sqlx::query(&q)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        rows.iter()
            .map(|r| Ok((row_to_node(r)?, r.get("snapshot"))))
            .collect()
    }

    async fn set_status(&self, node_id: &str, status: &str) -> DomainResult<()> {
        sqlx::query("UPDATE cluster_nodes SET status = $2, last_seen = now() WHERE node_id = $1")
            .bind(node_id)
            .bind(status)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }

    async fn set_proxy_endpoint(
        &self,
        node_id: &str,
        proxy_endpoint: Option<&str>,
    ) -> DomainResult<()> {
        // Operator intent (spec 008): the node's kumo-proxy address. Never touches
        // liveness/adopted.
        sqlx::query("UPDATE cluster_nodes SET proxy_endpoint = $2 WHERE node_id = $1")
            .bind(node_id)
            .bind(proxy_endpoint)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }

    async fn owner_of_ip(&self, ip: &str, exclude: &str) -> DomainResult<Option<String>> {
        // A node owns `ip` if it appears in its owned_egress_ips array. Exclude the
        // node re-registering its own IPs so re-registration isn't a self-conflict.
        let row = sqlx::query(
            "SELECT node_id FROM cluster_nodes
             WHERE node_id <> $2 AND owned_egress_ips ? $1
             LIMIT 1",
        )
        .bind(ip)
        .bind(exclude)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row.map(|r| r.get::<String, _>("node_id")))
    }
}
