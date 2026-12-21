//! `audit_entries` persistence (US1, spec FR-010).

use async_trait::async_trait;
use iris_core::model::{Page, Pagination};
use iris_core::repo::{AuditRecord, AuditRepository, NewAuditEntry};
use iris_core::DomainResult;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// Postgres/TimescaleDB-backed [`AuditRepository`].
#[derive(Debug, Clone)]
pub struct PgAuditRepository {
    pool: PgPool,
}

impl PgAuditRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl AuditRepository for PgAuditRepository {
    async fn record(&self, entry: NewAuditEntry) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO audit_entries
                (actor_user_id, actor_email, action, target_type, target_id, success, detail, request_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(entry.actor_user_id)
        .bind(&entry.actor_email)
        .bind(&entry.action)
        .bind(&entry.target_type)
        .bind(&entry.target_id)
        .bind(entry.success)
        .bind(&entry.detail)
        .bind(&entry.request_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn list(&self, page: Pagination) -> DomainResult<Page<AuditRecord>> {
        let p = page.clamped();
        let total_row = sqlx::query("SELECT count(*) AS n FROM audit_entries")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let total = total_row.get::<i64, _>("n") as u64;

        let rows = sqlx::query(
            "SELECT occurred_at, id, actor_email, action, target_type, target_id, success, detail
             FROM audit_entries
             ORDER BY occurred_at DESC
             LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(Page {
            items: rows
                .iter()
                .map(|row| AuditRecord {
                    id: row.get("id"),
                    occurred_at: row.get("occurred_at"),
                    actor_email: row.get("actor_email"),
                    action: row.get("action"),
                    target_type: row.get("target_type"),
                    target_id: row.get("target_id"),
                    success: row.get("success"),
                    detail: row.get("detail"),
                })
                .collect(),
            total,
            page: p.page,
            page_size: p.page_size,
        })
    }
}
