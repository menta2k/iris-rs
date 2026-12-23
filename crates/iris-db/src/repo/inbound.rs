//! Inbound persistence (US5): inbound routes + rspamd filter results.

use async_trait::async_trait;
use iris_core::entity::{InboundRoute, RspamdResult};
use iris_core::model::{Page, Pagination};
use iris_core::repo::{InboundRepository, NewInboundRoute, RspamdRepository};
use iris_core::{DomainError, DomainResult};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgInboundRepository {
    pool: PgPool,
}
impl PgInboundRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
fn row_to_route(r: &sqlx::postgres::PgRow) -> InboundRoute {
    InboundRoute {
        id: r.get("id"),
        domain: r.get("domain"),
        kind: r.get("type"),
        destination: r.get("destination"),
        spam_scan: r.get("spam_scan"),
        match_kind: r.get("match_kind"),
        webhook_sign: r.get("webhook_sign"),
        webhook_secret_enc: r.get("webhook_secret"),
        enabled: r.get("enabled"),
    }
}
fn validate(n: &NewInboundRoute) -> DomainResult<()> {
    n.validate()
}
/// Default an empty match_kind to `domain` before binding.
fn match_kind_or_default(m: &str) -> &str {
    if m.is_empty() {
        "domain"
    } else {
        m
    }
}
#[async_trait]
impl InboundRepository for PgInboundRepository {
    async fn list(&self) -> DomainResult<Vec<InboundRoute>> {
        let rows = sqlx::query("SELECT * FROM inbound_routes ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_route).collect())
    }
    async fn create(&self, n: NewInboundRoute) -> DomainResult<InboundRoute> {
        validate(&n)?;
        let r = sqlx::query(
            "INSERT INTO inbound_routes (domain, type, destination, spam_scan, match_kind, webhook_sign, webhook_secret, enabled)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING *",
        )
        .bind(&n.domain)
        .bind(&n.kind)
        .bind(&n.destination)
        .bind(&n.spam_scan)
        .bind(match_kind_or_default(&n.match_kind))
        .bind(n.webhook_sign)
        .bind(&n.webhook_secret_enc)
        .bind(n.enabled)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_route(&r))
    }
    async fn update(&self, id: Uuid, n: NewInboundRoute) -> DomainResult<InboundRoute> {
        validate(&n)?;
        let r = sqlx::query(
            "UPDATE inbound_routes SET domain=$2, type=$3, destination=$4, spam_scan=$5,
             match_kind=$6, webhook_sign=$7, webhook_secret=$8, enabled=$9, updated_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(&n.domain)
        .bind(&n.kind)
        .bind(&n.destination)
        .bind(&n.spam_scan)
        .bind(match_kind_or_default(&n.match_kind))
        .bind(n.webhook_sign)
        .bind(&n.webhook_secret_enc)
        .bind(n.enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("inbound route not found"))?;
        Ok(row_to_route(&r))
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM inbound_routes WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
    async fn route_for(&self, domain: &str) -> DomainResult<Option<InboundRoute>> {
        let r =
            sqlx::query("SELECT * FROM inbound_routes WHERE domain=$1 AND enabled=true LIMIT 1")
                .bind(domain)
                .fetch_optional(&self.pool)
                .await
                .map_err(map_sqlx)?;
        Ok(r.as_ref().map(row_to_route))
    }
    async fn webhook_signing_material(&self) -> DomainResult<Vec<(String, String)>> {
        let rows = sqlx::query(
            "SELECT domain, webhook_secret FROM inbound_routes
             WHERE type='webhook' AND webhook_sign=true AND enabled=true
               AND webhook_secret <> '' ORDER BY domain",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| {
                let d: String = r.get("domain");
                let s: String = r.get("webhook_secret");
                (d, s)
            })
            .collect())
    }
}

#[derive(Debug, Clone)]
pub struct PgRspamdRepository {
    pool: PgPool,
}
impl PgRspamdRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
#[async_trait]
impl RspamdRepository for PgRspamdRepository {
    async fn record(
        &self,
        message_id: &str,
        score: f64,
        action: &str,
        symbols: Value,
    ) -> DomainResult<()> {
        // Idempotent on message_id (US2 / research D3): a redelivered verdict
        // never creates a second row, so ack-gated retry is exactly-once.
        sqlx::query(
            "INSERT INTO rspamd_filter_results (message_id, score, action, symbols)
             SELECT $1,$2,$3,$4
             WHERE NOT EXISTS (SELECT 1 FROM rspamd_filter_results WHERE message_id = $1)",
        )
        .bind(message_id)
        .bind(score)
        .bind(action)
        .bind(symbols)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
    async fn list(&self, page: Pagination) -> DomainResult<Page<RspamdResult>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM rspamd_filter_results")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");
        let rows = sqlx::query(
            "SELECT * FROM rspamd_filter_results ORDER BY occurred_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(Page {
            items: rows
                .iter()
                .map(|r| RspamdResult {
                    id: r.get("id"),
                    message_id: r.get("message_id"),
                    score: r.get("score"),
                    action: r.get("action"),
                    symbols: r.get("symbols"),
                    occurred_at: r.get("occurred_at"),
                })
                .collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
}
