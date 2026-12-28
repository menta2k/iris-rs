//! Routes between nodes through kumo-proxy, as each node finds them (spec 021).

use async_trait::async_trait;
use iris_core::proxy_route::{
    ProxyRouteRepository, RouteCheck, RouteReport, RouteState, MAX_DETAIL_CHARS, STALE_AFTER_SECS,
};
use iris_core::DomainResult;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// A node that is gone for so long is forgotten.
const KEPT_DAYS: i32 = 1;

#[derive(Debug, Clone)]
pub struct PgProxyRouteRepository {
    pool: PgPool,
}

impl PgProxyRouteRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn store(&self, node_id: &str, checks: &[RouteCheck]) -> sqlx::Result<()> {
        // Postgres cannot store NUL characters.
        let detail = |c: &RouteCheck| -> String {
            let text = c.detail.chars().filter(|&c| c != '\0');
            text.take(MAX_DETAIL_CHARS).collect()
        };
        let column = |f: fn(&RouteCheck) -> &str| checks.iter().map(f).collect::<Vec<&str>>();
        let owners: Vec<Option<&str>> = checks.iter().map(|c| c.owner_node.as_deref()).collect();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "DELETE FROM proxy_route_checks
             WHERE node_id = $1 OR checked_at < now() - make_interval(days => $2)",
        )
        .bind(node_id)
        .bind(KEPT_DAYS)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO proxy_route_checks (node_id, ip, owner_node, endpoint, state, detail,
                                             in_use)
             SELECT $1, * FROM unnest($2::text[], $3::text[], $4::text[], $5::text[], $6::text[],
                                      $7::boolean[])
             ON CONFLICT DO NOTHING",
        )
        .bind(node_id)
        .bind(column(|c| &c.ip))
        .bind(owners)
        .bind(column(|c| c.endpoint.as_deref().unwrap_or_default()))
        .bind(column(|c| c.state.as_str()))
        .bind(checks.iter().map(detail).collect::<Vec<_>>())
        .bind(checks.iter().map(|c| c.in_use).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }
}

#[async_trait]
impl ProxyRouteRepository for PgProxyRouteRepository {
    async fn report(&self, node_id: &str, checks: &[RouteCheck]) -> DomainResult<()> {
        self.store(node_id, checks).await.map_err(map_sqlx)
    }

    async fn list(&self) -> DomainResult<Vec<RouteReport>> {
        let rows = sqlx::query(
            "SELECT node_id, ip, owner_node, nullif(endpoint, '') AS endpoint, state, detail,
                    in_use, checked_at, checked_at > now() - make_interval(secs => $1::int) AS fresh
             FROM proxy_route_checks ORDER BY node_id, ip, endpoint",
        )
        .bind(STALE_AFTER_SECS)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let report = |r: &sqlx::postgres::PgRow| RouteReport {
            node_id: r.get("node_id"),
            check: RouteCheck {
                ip: r.get("ip"),
                owner_node: r.get("owner_node"),
                endpoint: r.get("endpoint"),
                // A newer version may know more states.
                state: RouteState::parse(r.get("state")).unwrap_or(RouteState::Unknown),
                detail: r.get("detail"),
                in_use: r.get("in_use"),
            },
            checked_at: r.get("checked_at"),
            fresh: r.get("fresh"),
        };
        Ok(rows.iter().map(report).collect())
    }
}
