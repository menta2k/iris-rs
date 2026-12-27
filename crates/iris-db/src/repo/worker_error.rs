//! `worker_error_logs` persistence (US3): the supervisor's error sink writes
//! here; the Worker Errors view reads it.

use async_trait::async_trait;
use iris_core::entity::WorkerError;
use iris_core::model::{Page, Search};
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

    async fn search(&self, search: Search) -> DomainResult<Page<WorkerError>> {
        let p = search.page();
        let (total, rows) = super::admin_search::rows(
            &self.pool,
            &search,
            "SELECT * FROM worker_error_logs",
            &["worker", "error"],
            Some("occurred_at"),
            |_| {},
        )
        .await?;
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
            total,
            page: p.page,
            page_size: p.page_size,
        })
    }
}
