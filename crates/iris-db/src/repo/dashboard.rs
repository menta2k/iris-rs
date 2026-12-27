//! Numbers of the dashboard. Counts come from the hourly statistics (spec 013), the
//! rest from the latest records, so nothing reads all mail ever recorded.

use async_trait::async_trait;
use iris_core::repo::{
    DashboardRepository, DashboardStats, DashboardSummary, LabeledCount, OutcomeBreakdown, SizeBin,
    VolumeBucket,
};
use iris_core::DomainResult;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// Messages whose size is looked at.
const SIZE_SAMPLE: i64 = 100_000;

#[derive(Debug, Clone)]
pub struct PgDashboardRepository {
    pool: PgPool,
}

fn labeled(r: &PgRow) -> LabeledCount {
    LabeledCount {
        label: r.get("label"),
        count: r.get("n"),
    }
}

impl PgDashboardRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn by_type(&self) -> DomainResult<Vec<LabeledCount>> {
        let rows = sqlx::query(
            "SELECT CASE kind WHEN 'delivered' THEN 'Delivery' WHEN 'bounced' THEN 'Bounce'
                        WHEN 'expired' THEN 'Expiration' WHEN 'deferred' THEN 'TransientFailure'
                        ELSE 'Other' END AS label,
                    sum(count)::bigint AS n
             FROM mail_stats_hourly WHERE kind NOT IN ('received', 'complained')
               AND provider <> 'internal'
             GROUP BY 1 ORDER BY n DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(labeled).collect())
    }

    /// The largest by `column`, which is not user input.
    async fn outcomes(&self, column: &'static str) -> DomainResult<Vec<OutcomeBreakdown>> {
        let rows = sqlx::query(&format!(
            "SELECT {column} AS label, sum(count)::bigint AS total,
                    coalesce(sum(count) FILTER (WHERE kind = 'delivered'), 0)::bigint AS delivered,
                    coalesce(sum(count) FILTER (WHERE kind = 'bounced'), 0)::bigint AS bounced,
                    coalesce(sum(count) FILTER (WHERE kind = 'deferred'), 0)::bigint AS deferred
             FROM mail_stats_hourly
             WHERE {column} <> '' AND kind NOT IN ('received', 'complained')
               AND provider <> 'internal'
             GROUP BY 1 ORDER BY total DESC, label LIMIT 8"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| OutcomeBreakdown {
                label: r.get("label"),
                delivered: r.get("delivered"),
                bounced: r.get("bounced"),
                deferred: r.get("deferred"),
                total: r.get("total"),
            })
            .collect())
    }

    /// Why mail failed in the last 30 days. Delivered mail has no reason.
    async fn by_classification(&self) -> DomainResult<Vec<LabeledCount>> {
        let rows = sqlx::query(
            "SELECT classification AS label, count(*) AS n FROM mail_records
             WHERE type IN ('Bounce', 'Expiration', 'Rejection', 'AdminBounce')
               AND occurred_at > now() - interval '30 days' AND classification <> ''
             GROUP BY 1 ORDER BY n DESC LIMIT 10",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(labeled).collect())
    }

    async fn volume(&self) -> DomainResult<Vec<VolumeBucket>> {
        let rows = sqlx::query(
            "SELECT hour,
                    coalesce(sum(count) FILTER (WHERE kind = 'delivered'), 0)::bigint AS delivered,
                    coalesce(sum(count) FILTER (WHERE kind = 'bounced'), 0)::bigint AS bounced,
                    coalesce(sum(count) FILTER (WHERE kind NOT IN ('delivered', 'bounced')), 0)
                        ::bigint AS other
             FROM mail_stats_hourly WHERE kind NOT IN ('received', 'complained')
               AND provider <> 'internal'
             GROUP BY hour ORDER BY hour DESC LIMIT 48",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        // Oldest first for the chart.
        Ok(rows
            .iter()
            .rev()
            .map(|r| VolumeBucket {
                bucket: r.get("hour"),
                delivered: r.get("delivered"),
                bounced: r.get("bounced"),
                other: r.get("other"),
            })
            .collect())
    }

    async fn sizes(&self) -> DomainResult<(Vec<SizeBin>, i64)> {
        let rows = sqlx::query(
            "SELECT bins.label, bins.max_bytes, count(*) AS n, sum(size_bytes)::bigint AS bytes
             FROM (SELECT size_bytes FROM mail_records WHERE size_bytes IS NOT NULL
                     AND occurred_at > now() - interval '30 days'
                   ORDER BY occurred_at DESC LIMIT $1) latest
             JOIN (VALUES ('< 1 KB', 0::bigint, 1024::bigint), ('1–10 KB', 1024, 10240),
                          ('10–50 KB', 10240, 51200), ('50–100 KB', 51200, 102400),
                          ('100–500 KB', 102400, 512000), ('500 KB–1 MB', 512000, 1048576),
                          ('> 1 MB', 1048576, NULL)) bins (label, min_bytes, max_bytes)
               ON size_bytes >= min_bytes AND (max_bytes IS NULL OR size_bytes < max_bytes)
             GROUP BY 1, 2 ORDER BY max_bytes NULLS LAST",
        )
        .bind(SIZE_SAMPLE)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let bins: Vec<SizeBin> = rows
            .iter()
            .map(|r| SizeBin {
                label: r.get("label"),
                max_bytes: r.get("max_bytes"),
                count: r.get("n"),
            })
            .collect();
        let bytes: i64 = rows.iter().map(|r| r.get::<i64, _>("bytes")).sum();
        let messages: i64 = bins.iter().map(|b| b.count).sum();
        Ok((bins, bytes / messages.max(1)))
    }
}

#[async_trait]
impl DashboardRepository for PgDashboardRepository {
    async fn summary(&self) -> DomainResult<DashboardSummary> {
        let r = sqlx::query(
            "SELECT coalesce(sum(count) FILTER (WHERE kind IN
                        ('delivered', 'bounced', 'expired', 'other')), 0)::bigint AS messages,
                    coalesce(sum(count) FILTER (WHERE kind = 'bounced'), 0)::bigint AS bounces,
                    (SELECT count(*) FROM suppression_entries) AS suppressions,
                    (SELECT count(*) FROM monitoring_probes) AS probes,
                    (SELECT backfilled_from FROM statistics_state WHERE NOT backfill_done)
                        AS counted_from
             FROM mail_stats_hourly WHERE provider <> 'internal'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(DashboardSummary {
            total_messages: r.get("messages"),
            bounces: r.get("bounces"),
            suppressions: r.get("suppressions"),
            probes: r.get("probes"),
            counted_from: r.get("counted_from"),
        })
    }

    async fn stats(&self) -> DomainResult<DashboardStats> {
        let (by_type, top_domains, by_vmta, by_classification, volume, sizes) = tokio::try_join!(
            self.by_type(),
            self.outcomes("domain"),
            self.outcomes("egress_source"),
            self.by_classification(),
            self.volume(),
            self.sizes(),
        )?;
        let (size_histogram, avg_size_bytes) = sizes;
        Ok(DashboardStats {
            by_type,
            top_domains,
            by_vmta,
            by_classification,
            volume,
            size_histogram,
            avg_size_bytes,
        })
    }
}
