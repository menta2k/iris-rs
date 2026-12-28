//! KumoMTA and rspamd on each node, as the node finds them (spec 022).

use async_trait::async_trait;
use iris_core::node_services::{
    MtaState, NodeReport, NodeServices, NodeServicesRepository, RspamdState, STALE_AFTER_SECS,
};
use iris_core::{DomainError, DomainResult};
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// A node that is gone for so long is forgotten.
const KEPT_DAYS: i32 = 1;

#[derive(Debug, Clone)]
pub struct PgNodeServicesRepository {
    pool: PgPool,
}

impl PgNodeServicesRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Postgres cannot store NUL characters.
fn storable(state: &NodeServices) -> NodeServices {
    let clean = |t: &Option<String>| t.as_ref().map(|t| t.replace('\0', ""));
    NodeServices {
        mta: MtaState {
            problem: clean(&state.mta.problem),
            loads: clean(&state.mta.loads),
            write_problem: clean(&state.mta.write_problem),
            ..state.mta.clone()
        },
        rspamd: RspamdState {
            problem: clean(&state.rspamd.problem),
            ..state.rspamd.clone()
        },
    }
}

#[async_trait]
impl NodeServicesRepository for PgNodeServicesRepository {
    async fn report(&self, node_id: &str, state: &NodeServices) -> DomainResult<()> {
        let state = serde_json::to_value(storable(state))
            .map_err(|e| DomainError::internal(format!("services of a node: {e}")))?;
        sqlx::query(
            "DELETE FROM node_services WHERE checked_at < now() - make_interval(days => $1)",
        )
        .bind(KEPT_DAYS)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        sqlx::query(
            "INSERT INTO node_services (node_id, state) VALUES ($1, $2)
             ON CONFLICT (node_id) DO UPDATE SET state = $2, checked_at = now()",
        )
        .bind(node_id)
        .bind(state)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn list(&self) -> DomainResult<Vec<NodeReport>> {
        let rows = sqlx::query(
            "SELECT node_id, state, checked_at,
                    checked_at > now() - make_interval(secs => $1::int) AS fresh
             FROM node_services ORDER BY node_id",
        )
        .bind(STALE_AFTER_SECS)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        rows.iter()
            .map(|r| {
                let state = serde_json::from_value(r.get("state"))
                    .map_err(|e| DomainError::internal(format!("services of a node: {e}")))?;
                Ok(NodeReport {
                    node_id: r.get("node_id"),
                    state,
                    checked_at: r.get("checked_at"),
                    fresh: r.get("fresh"),
                })
            })
            .collect()
    }
}
