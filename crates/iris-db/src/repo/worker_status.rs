//! `worker_status` persistence (spec 009 US4).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::{DomainResult, WorkerStatus, WorkerStatusRepository, MAX_WORKER_ERROR_CHARS};
use sqlx::{PgPool, Row};

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgWorkerStatusRepository {
    pool: PgPool,
}

impl PgWorkerStatusRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Postgres cannot store NUL characters.
fn storable(error: &str) -> String {
    error
        .chars()
        .filter(|&c| c != '\0')
        .take(MAX_WORKER_ERROR_CHARS)
        .collect()
}

#[async_trait]
impl WorkerStatusRepository for PgWorkerStatusRepository {
    async fn publish(
        &self,
        node_id: &str,
        clock: DateTime<Utc>,
        workers: &[WorkerStatus],
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let names: Vec<&str> = workers.iter().map(|w| w.worker.as_str()).collect();
        sqlx::query("DELETE FROM worker_status WHERE node_id = $1 AND worker <> ALL($2)")
            .bind(node_id)
            .bind(&names)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        for w in workers {
            // Times are shifted from the node's clock to the database's.
            sqlx::query(
                "INSERT INTO worker_status AS s (node_id, worker, state, heartbeat_at,
                     last_success_at, restarts, last_error, started_at)
                 VALUES ($1, $2, $3, now() + ($4 - $9), now() + ($5 - $9), $6, $7,
                         now() + ($8 - $9))
                 ON CONFLICT (node_id, worker) DO UPDATE SET
                     state = EXCLUDED.state, heartbeat_at = EXCLUDED.heartbeat_at,
                     last_success_at = EXCLUDED.last_success_at, restarts = EXCLUDED.restarts,
                     last_error = EXCLUDED.last_error, started_at = EXCLUDED.started_at",
            )
            .bind(node_id)
            .bind(&w.worker)
            .bind(&w.state)
            .bind(w.heartbeat_at)
            .bind(w.last_success_at)
            .bind(w.restarts)
            .bind(w.last_error.as_deref().map(storable))
            .bind(w.started_at)
            .bind(clock)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)
    }

    async fn list(&self) -> DomainResult<Vec<WorkerStatus>> {
        // A node that has been silent for a week was removed.
        let rows = sqlx::query(
            "SELECT *, state <> 'stopped' AND heartbeat_at < now() - interval '60 seconds'
                 AS stalled
             FROM worker_status
             WHERE heartbeat_at > now() - interval '7 days'
             ORDER BY node_id, worker",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| WorkerStatus {
                node_id: r.get("node_id"),
                worker: r.get("worker"),
                state: r.get("state"),
                heartbeat_at: r.get("heartbeat_at"),
                last_success_at: r.get("last_success_at"),
                restarts: r.get("restarts"),
                last_error: r.get("last_error"),
                started_at: r.get("started_at"),
                stalled: r.get("stalled"),
            })
            .collect())
    }

    async fn pending_suppression_syncs(&self) -> DomainResult<i64> {
        sqlx::query_scalar("SELECT count(*) FROM suppression_cache_sync")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)
    }
}
