//! What blocklists and DNS say about the sending addresses (specs 015 and 016).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::ip_health::{IpHealth, ReverseDns, StoredListing};
use iris_core::{DomainResult, IpHealthRepository, IpListing};
use sqlx::types::Json;
use sqlx::{PgPool, Row};

use super::map_sqlx;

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
fn next(before: &[StoredListing], answers: &[IpListing], now: DateTime<Utc>) -> Vec<StoredListing> {
    answers
        .iter()
        .filter_map(|a| {
            let old = before.iter().find(|s| s.zone == a.list);
            match a.listed {
                Some(false) => None,
                // It was listed, and nothing says that it is not any more.
                None => old.cloned(),
                Some(true) => Some(StoredListing {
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

    async fn save(
        &self,
        ip: &str,
        answers: &[IpListing],
        reverse_dns: &ReverseDns,
    ) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let before: Option<Json<Vec<StoredListing>>> =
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
            "INSERT INTO ip_health (ip, listed_on, unknown_lists, reverse_dns, checked_at)
             VALUES ($1, $2, $3, $4, now())
             ON CONFLICT (ip) DO UPDATE SET listed_on = EXCLUDED.listed_on,
                 unknown_lists = EXCLUDED.unknown_lists, reverse_dns = EXCLUDED.reverse_dns,
                 checked_at = now()",
        )
        .bind(ip)
        .bind(Json(listed))
        .bind(&unknown)
        .bind(Json(reverse_dns))
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn list(&self) -> DomainResult<Vec<IpHealth>> {
        let rows = sqlx::query("SELECT * FROM ip_health ORDER BY ip")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| IpHealth {
                ip: r.get("ip"),
                listed_on: r.get::<Json<Vec<StoredListing>>, _>("listed_on").0,
                unknown_lists: r.get("unknown_lists"),
                reverse_dns: r
                    .get::<Option<Json<ReverseDns>>, _>("reverse_dns")
                    .map(|dns| dns.0),
                checked_at: r.get("checked_at"),
            })
            .collect())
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
