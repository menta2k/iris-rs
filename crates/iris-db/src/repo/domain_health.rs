//! Results of the domain checks (spec 018).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::domain_health::{DomainChange, DomainCheck, DomainHealth, HealthStatus};
use iris_core::{DomainError, DomainHealthRepository, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgPool, Row};

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgDomainHealthRepository {
    pool: PgPool,
}

impl PgDomainHealthRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn status(text: &str) -> HealthStatus {
    match text {
        "ok" => HealthStatus::Ok,
        "warning" => HealthStatus::Warning,
        "failing" => HealthStatus::Failing,
        _ => HealthStatus::Unknown,
    }
}

fn health(r: &PgRow) -> DomainResult<DomainHealth> {
    let results: Json<Vec<DomainCheck>> = r
        .try_get("results")
        .map_err(|e| DomainError::internal(format!("domain_health.results: {e}")))?;
    Ok(DomainHealth {
        domain: r.get("domain"),
        status: status(r.get("status")),
        results: results.0,
        checked_at: r.get("checked_at"),
        changed_at: r.get("changed_at"),
    })
}

#[async_trait]
impl DomainHealthRepository for PgDomainHealthRepository {
    async fn list(&self) -> DomainResult<Vec<DomainHealth>> {
        let rows = sqlx::query("SELECT * FROM domain_health ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        rows.iter().map(health).collect()
    }

    async fn get(&self, domain: &str) -> DomainResult<Option<DomainHealth>> {
        let row = sqlx::query("SELECT * FROM domain_health WHERE domain = $1")
            .bind(domain)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        row.as_ref().map(health).transpose()
    }

    async fn save(&self, h: &DomainHealth, change: Option<&DomainChange>) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query(
            "INSERT INTO domain_health (domain, status, results, checked_at, changed_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (domain) DO UPDATE SET status = EXCLUDED.status,
                 results = EXCLUDED.results, checked_at = EXCLUDED.checked_at,
                 changed_at = EXCLUDED.changed_at",
        )
        .bind(&h.domain)
        .bind(h.status.as_str())
        .bind(Json(&h.results))
        .bind(h.checked_at)
        .bind(h.changed_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if let Some(c) = change {
            sqlx::query(
                "INSERT INTO domain_health_changes (domain, at, from_status, to_status, detail)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&h.domain)
            .bind(c.at)
            .bind(c.from_status.as_str())
            .bind(c.to_status.as_str())
            .bind(&c.detail)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)
    }

    async fn changes(&self, domain: &str, limit: i64) -> DomainResult<Vec<DomainChange>> {
        let rows = sqlx::query(
            "SELECT * FROM domain_health_changes WHERE domain = $1 ORDER BY at DESC, id DESC LIMIT $2",
        )
        .bind(domain)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| DomainChange {
                at: r.get("at"),
                from_status: status(r.get("from_status")),
                to_status: status(r.get("to_status")),
                detail: r.get("detail"),
            })
            .collect())
    }

    async fn due(&self, before: DateTime<Utc>, limit: i64) -> DomainResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT lower(d.domain) FROM dkim_domains d
             LEFT JOIN domain_health h ON h.domain = lower(d.domain)
             WHERE d.enabled AND (h.checked_at IS NULL OR h.checked_at < $1)
             ORDER BY h.checked_at NULLS FIRST LIMIT $2",
        )
        .bind(before)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn prune(&self, before: DateTime<Utc>) -> DomainResult<()> {
        sqlx::query(
            "DELETE FROM domain_health h WHERE NOT EXISTS
                 (SELECT 1 FROM dkim_domains d WHERE d.enabled AND lower(d.domain) = h.domain)",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        sqlx::query("DELETE FROM domain_health_changes WHERE at < $1")
            .bind(before)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
}
