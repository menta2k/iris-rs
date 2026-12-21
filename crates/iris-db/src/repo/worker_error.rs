//! `worker_error_logs` persistence (US3): the supervisor's error sink writes
//! here; the Worker Errors view reads it.

use async_trait::async_trait;
use iris_core::entity::WorkerError;
use iris_core::model::{Page, Pagination};
use iris_core::repo::WorkerErrorRepository;
use iris_core::DomainResult;
use serde_json::Value;
use sqlx::{PgPool, Row};

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgWorkerErrorRepository {
    pool: PgPool,
}

impl PgWorkerErrorRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl WorkerErrorRepository for PgWorkerErrorRepository {
    async fn record(&self, worker: &str, error: &str, context: Value) -> DomainResult<()> {
        sqlx::query("INSERT INTO worker_error_logs (worker, error, context) VALUES ($1,$2,$3)")
            .bind(worker)
            .bind(error)
            .bind(context)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }

    async fn list(&self, page: Pagination) -> DomainResult<Page<WorkerError>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM worker_error_logs")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");

        let rows = sqlx::query(
            "SELECT occurred_at, id, worker, error, context
             FROM worker_error_logs ORDER BY occurred_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(Page {
            items: rows
                .iter()
                .map(|r| WorkerError {
                    id: r.get("id"),
                    worker: r.get("worker"),
                    error: r.get("error"),
                    context: r.get("context"),
                    occurred_at: r.get("occurred_at"),
                })
                .collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
}
