//! Deployments that go through the cluster node by node, and maintenance (spec 017).

use async_trait::async_trait;
use iris_core::config_history::AppliedVersion;
use iris_core::deployment::{
    Deployment, DeploymentRepository, DeploymentState, MaintenanceChange, MaintenanceRepository,
    NodePresence, Resolution, Rollout, Step, Turn, TurnState, NODE_SILENT_SECS,
};
use iris_core::{DomainError, DomainResult, ErrorKind};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};

use super::map_sqlx;

const MAX_ERROR_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct PgDeploymentRepository {
    pool: PgPool,
}

impl PgDeploymentRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn find(&self, filter: &str, limit: i64) -> DomainResult<Vec<Deployment>> {
        let rows = sqlx::query(&format!(
            "SELECT * FROM deployments WHERE {filter} ORDER BY id DESC LIMIT $1"
        ))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let ids: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
        let turns = sqlx::query(
            "SELECT * FROM deployment_nodes WHERE deployment_id = ANY($1) ORDER BY position",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        rows.iter()
            .map(|r| {
                let id: i64 = r.get("id");
                let nodes = turns
                    .iter()
                    .filter(|t| t.get::<i64, _>("deployment_id") == id);
                deployment(r, nodes.map(turn).collect::<DomainResult<_>>()?)
            })
            .collect()
    }

    /// Changes the turn of a node that is in one of the states `from`.
    async fn set_turn(
        &self,
        (id, node_id): (i64, &str),
        from: &[&str],
        set: &str,
        text: Option<&str>,
    ) -> DomainResult<()> {
        let text: Option<String> = text.map(|t| t.chars().take(MAX_ERROR_CHARS).collect());
        sqlx::query(&format!(
            "UPDATE deployment_nodes SET {set}, error = $4
             WHERE deployment_id = $1 AND node_id = $2 AND state = ANY($3)"
        ))
        .bind(id)
        .bind(node_id)
        .bind(from)
        .bind(text)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
}

fn unknown_state(text: &str) -> DomainError {
    DomainError::internal(format!("unknown state {text}"))
}

fn turn(r: &PgRow) -> DomainResult<Turn> {
    let state: String = r.get("state");
    Ok(Turn {
        node_id: r.get("node_id"),
        state: TurnState::parse(&state).ok_or_else(|| unknown_state(&state))?,
        started_at: r.get("started_at"),
        installed_at: r.get("installed_at"),
        healthy_since: r.get("healthy_since"),
        checked_at: r.get("checked_at"),
        finished_at: r.get("finished_at"),
        error: r.get("error"),
    })
}

fn deployment(r: &PgRow, nodes: Vec<Turn>) -> DomainResult<Deployment> {
    let state: String = r.get("state");
    Ok(Deployment {
        id: r.get("id"),
        version: r.get("version"),
        previous_version: r.get("previous_version"),
        state: DeploymentState::parse(&state).ok_or_else(|| unknown_state(&state))?,
        soak_secs: r.get("soak_secs"),
        reason: r.get("reason"),
        created_by: r.get("created_by"),
        created_at: r.get("created_at"),
        finished_at: r.get("finished_at"),
        nodes,
    })
}

/// Refuses while a deployment is running or stopped: its nodes would skip the rest of it.
pub(super) async fn refuse_if_active(tx: &mut PgConnection) -> DomainResult<()> {
    let active: Option<i64> =
        sqlx::query_scalar("SELECT version FROM deployments WHERE state IN ('running', 'stopped')")
            .fetch_optional(tx)
            .await
            .map_err(map_sqlx)?;
    match active {
        Some(version) => Err(DomainError::new(
            ErrorKind::Conflict,
            "DEPLOYMENT_ACTIVE",
            format!("v{version} is still being deployed node by node; finish or cancel that first"),
        )),
        None => Ok(()),
    }
}

/// Ties the published configuration to a new deployment, or to none.
pub(super) async fn start(
    tx: &mut PgConnection,
    a: &AppliedVersion,
    (version, previous): (i64, Option<i64>),
) -> DomainResult<Option<i64>> {
    let id = match &a.rollout {
        Some(rollout) => Some(insert(tx, a, rollout, (version, previous)).await?),
        None => None,
    };
    sqlx::query("UPDATE config_state SET deployment_id = $1 WHERE id = 1")
        .bind(id)
        .execute(tx)
        .await
        .map_err(map_sqlx)?;
    Ok(id)
}

async fn insert(
    tx: &mut PgConnection,
    a: &AppliedVersion,
    rollout: &Rollout,
    (version, previous): (i64, Option<i64>),
) -> DomainResult<i64> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO deployments (version, previous_version, revision, soak_secs, created_by)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(version)
    .bind(previous)
    .bind(&a.revision.0)
    .bind(rollout.soak_secs)
    .bind(&a.author)
    .fetch_one(&mut *tx)
    .await
    .map_err(map_sqlx)?;
    sqlx::query(
        "INSERT INTO deployment_nodes (deployment_id, node_id, position)
         SELECT $1, node, n FROM unnest($2::text[]) WITH ORDINALITY AS t(node, n)",
    )
    .bind(id)
    .bind(&rollout.order)
    .execute(tx)
    .await
    .map_err(map_sqlx)?;
    Ok(id)
}

#[async_trait]
impl DeploymentRepository for PgDeploymentRepository {
    async fn current(&self) -> DomainResult<Option<Deployment>> {
        let found = self.find("state IN ('running', 'stopped')", 1).await?;
        Ok(found.into_iter().next())
    }

    async fn list(&self, limit: i64) -> DomainResult<Vec<Deployment>> {
        self.find("true", limit).await
    }

    async fn presence(&self) -> DomainResult<Vec<NodePresence>> {
        let rows = sqlx::query(
            "SELECT n.node_id, n.maintenance_since IS NOT NULL AS maintenance,
                    coalesce(q.tried_at > now() - make_interval(secs => $1), false) AS answers
             FROM cluster_nodes n LEFT JOIN node_queue_state q USING (node_id) ORDER BY 1",
        )
        .bind(NODE_SILENT_SECS as f64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| NodePresence {
                node_id: r.get("node_id"),
                maintenance: r.get("maintenance"),
                answers: r.get("answers"),
            })
            .collect())
    }

    async fn take(&self, id: i64, step: &Step) -> DomainResult<bool> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // Another leader or an operator can have been faster.
        let running: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM deployments WHERE id = $1 AND state = 'running' FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if running.is_none() {
            return Ok(false);
        }
        let (node, text, sql): (&str, Option<&str>, &str) = match step {
            Step::Wait => return Ok(false),
            Step::Start(node) => (
                node,
                None,
                "UPDATE deployment_nodes SET state = 'installing', started_at = now(), error = $3
                 WHERE deployment_id = $1 AND node_id = $2 AND state = 'waiting'",
            ),
            Step::Finish(node) => (
                node,
                None,
                "UPDATE deployment_nodes SET state = 'done', finished_at = now(), error = $3
                 WHERE deployment_id = $1 AND node_id = $2 AND state = 'checking'",
            ),
            Step::Skip { node, note } => (
                node,
                Some(note),
                "UPDATE deployment_nodes SET state = 'skipped', finished_at = now(), error = $3
                 WHERE deployment_id = $1 AND node_id = $2 AND state = 'waiting'",
            ),
            Step::Stop { node, reason, .. } => (
                node,
                Some(reason),
                "WITH failed AS (
                     UPDATE deployment_nodes SET state = 'failed', error = coalesce(error, $3)
                     WHERE deployment_id = $1 AND node_id = $2 AND state = $4 RETURNING 1)
                 UPDATE deployments SET state = 'stopped', reason = $3
                 WHERE id = $1 AND EXISTS (SELECT 1 FROM failed)",
            ),
            Step::Done => (
                "",
                None,
                "UPDATE deployments SET state = 'done', finished_at = now(), reason = $3
                 WHERE id = $1 AND $2 = ''",
            ),
        };
        let text: Option<String> = text.map(|t| t.chars().take(MAX_ERROR_CHARS).collect());
        let mut query = sqlx::query(sql).bind(id).bind(node).bind(text);
        if let Step::Stop { from, .. } = step {
            query = query.bind(from.as_str());
        }
        let done = query.execute(&mut *tx).await.map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(done.rows_affected() > 0)
    }

    async fn resolve(&self, id: i64, resolution: Resolution) -> DomainResult<bool> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let (from, deployment, turns) = match resolution {
            Resolution::Retry => (
                &["stopped"][..],
                "state = 'running', reason = NULL",
                "state = 'installing', started_at = now(), installed_at = NULL,
                 healthy_since = NULL, checked_at = NULL, error = NULL WHERE state = 'failed'",
            ),
            Resolution::Skip => (
                &["stopped"][..],
                "state = 'running', reason = NULL",
                "state = 'excluded', finished_at = now() WHERE state = 'failed'",
            ),
            // A node that already has it keeps it.
            Resolution::Cancel => (
                &["running", "stopped"][..],
                "state = 'cancelled', finished_at = now()",
                "state = CASE state WHEN 'checking' THEN 'done' ELSE 'waiting' END
                 WHERE state IN ('installing', 'checking')",
            ),
        };
        let done = sqlx::query(&format!(
            "UPDATE deployments SET {deployment} WHERE id = $1 AND state = ANY($2)"
        ))
        .bind(id)
        .bind(from)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
        sqlx::query(&format!(
            "UPDATE deployment_nodes SET {turns} AND deployment_id = $1"
        ))
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(true)
    }

    async fn turn(&self, id: i64, node_id: &str) -> DomainResult<Option<Turn>> {
        sqlx::query("SELECT * FROM deployment_nodes WHERE deployment_id = $1 AND node_id = $2")
            .bind(id)
            .bind(node_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .as_ref()
            .map(turn)
            .transpose()
    }

    async fn installed(&self, id: i64, node_id: &str) -> DomainResult<()> {
        let set = "state = 'checking', installed_at = now(), healthy_since = NULL,
                   checked_at = NULL";
        self.set_turn((id, node_id), &["installing", "checking"], set, None)
            .await?;
        // It was cancelled while the node installed it.
        sqlx::query(
            "UPDATE deployment_nodes SET state = 'done', installed_at = now(), finished_at = now()
             WHERE deployment_id = $1 AND node_id = $2 AND state = 'waiting'
               AND EXISTS (SELECT 1 FROM deployments WHERE id = $1 AND state = 'cancelled')",
        )
        .bind(id)
        .bind(node_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn healthy(&self, id: i64, node_id: &str) -> DomainResult<()> {
        let set = "healthy_since = coalesce(healthy_since, now()), checked_at = now()";
        self.set_turn((id, node_id), &["checking"], set, None).await
    }

    async fn failed(&self, id: i64, node_id: &str, error: &str) -> DomainResult<()> {
        let from = ["installing", "checking"];
        self.set_turn((id, node_id), &from, "state = 'failed'", Some(error))
            .await
    }
}

#[async_trait]
impl MaintenanceRepository for PgDeploymentRepository {
    async fn start(
        &self,
        node_id: &str,
        by: &str,
        reason: &str,
        even_if_last: bool,
    ) -> DomainResult<MaintenanceChange> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // Locks all nodes, so that the last two cannot leave at the same moment.
        let nodes: Vec<(String, bool)> = sqlx::query_as(
            "SELECT n.node_id, n.maintenance_since IS NULL
                    AND coalesce((SELECT q.tried_at > now() - make_interval(secs => $1)
                                  FROM node_queue_state q WHERE q.node_id = n.node_id), false)
             FROM cluster_nodes n ORDER BY n.node_id FOR UPDATE",
        )
        .bind(NODE_SILENT_SECS as f64)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if !nodes.iter().any(|(id, _)| id == node_id) {
            return Ok(MaintenanceChange::NoSuchNode);
        }
        let others = nodes.iter().any(|(id, serves)| id != node_id && *serves);
        if !others && !even_if_last {
            return Ok(MaintenanceChange::LastNode);
        }
        sqlx::query(
            "UPDATE cluster_nodes SET maintenance_since = coalesce(maintenance_since, now()),
                    maintenance_by = $2, maintenance_reason = $3 WHERE node_id = $1",
        )
        .bind(node_id)
        .bind(by)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(MaintenanceChange::Done)
    }

    async fn end(&self, node_id: &str) -> DomainResult<MaintenanceChange> {
        let done = sqlx::query(
            "UPDATE cluster_nodes SET maintenance_since = NULL, maintenance_by = NULL,
                    maintenance_reason = NULL WHERE node_id = $1",
        )
        .bind(node_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(if done.rows_affected() == 0 {
            MaintenanceChange::NoSuchNode
        } else {
            MaintenanceChange::Done
        })
    }
}
