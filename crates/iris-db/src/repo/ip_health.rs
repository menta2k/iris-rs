//! What blocklists say about the sending addresses (spec 015).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::{DomainResult, IpHealthRepository, IpListing};
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::PgPool;

use super::map_sqlx;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    zone: String,
    since: DateTime<Utc>,
    detail: String,
}

#[derive(Debug, Clone)]
pub struct PgIpHealthRepository {
    pool: PgPool,
}

impl PgIpHealthRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// What is stored after these answers.
fn next(before: &[Stored], answers: &[IpListing], now: DateTime<Utc>) -> Vec<Stored> {
    answers
        .iter()
        .filter_map(|a| {
            let old = before.iter().find(|s| s.zone == a.list);
            match a.listed {
                Some(false) => None,
                // It was listed, and nothing says that it is not any more.
                None => old.cloned(),
                Some(true) => Some(Stored {
                    zone: a.list.clone(),
                    since: old.map_or(now, |s| s.since),
                    detail: a.detail.clone(),
                }),
            }
        })
        .collect()
}

#[async_trait]
impl IpHealthRepository for PgIpHealthRepository {
    async fn due(&self, before: DateTime<Utc>, limit: i64) -> DomainResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT v.ip_address FROM vmtas v LEFT JOIN ip_health h ON h.ip = v.ip_address
             WHERE v.enabled AND (h.checked_at IS NULL OR h.checked_at < $1)
             GROUP BY v.ip_address, h.checked_at
             ORDER BY h.checked_at NULLS FIRST, v.ip_address LIMIT $2",
        )
        .bind(before)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn save(&self, ip: &str, answers: &[IpListing]) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let before: Option<Json<Vec<Stored>>> =
            sqlx::query_scalar("SELECT listed_on FROM ip_health WHERE ip = $1 FOR UPDATE")
                .bind(ip)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        let listed = next(
            &before.map(|b| b.0).unwrap_or_default(),
            answers,
            Utc::now(),
        );
        let unknown: Vec<&str> = answers
            .iter()
            .filter(|a| a.listed.is_none())
            .map(|a| a.list.as_str())
            .collect();
        sqlx::query(
            "INSERT INTO ip_health (ip, listed_on, unknown_lists, checked_at)
             VALUES ($1, $2, $3, now())
             ON CONFLICT (ip) DO UPDATE SET listed_on = EXCLUDED.listed_on,
                 unknown_lists = EXCLUDED.unknown_lists, checked_at = now()",
        )
        .bind(ip)
        .bind(Json(listed))
        .bind(&unknown)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn clean_up(&self) -> DomainResult<()> {
        sqlx::query(
            "DELETE FROM ip_health h WHERE NOT EXISTS
                 (SELECT 1 FROM vmtas v WHERE v.enabled AND v.ip_address = h.ip)",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
}
