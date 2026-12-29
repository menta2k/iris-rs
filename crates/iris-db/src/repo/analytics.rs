//! Hourly statistics by provider and source (spec 013).

use std::collections::HashMap;
use std::time::Instant;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iris_core::analytics::{
    count_hour, normalize_response, AnalyticsRepository, Counts, Dimension, EventGroup,
    GroupCounts, HourlyCount, Reason, StatKind, StatsFilter, StatsTable, TimelinePoint,
    STATISTICS_DAYS,
};
use iris_core::{DomainResult, Provider};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};

use super::map_sqlx;

/// A record is seen only after its transaction ended, which can be later than its time.
const OVERLAP_MINUTES: i64 = 5;
/// Records that are later than this are not counted. Without a limit, looking for new
/// ones would read all compressed chunks.
const MAX_LATE_DAYS: i64 = 14;
/// Latest failures that reasons are taken from.
const REASON_SAMPLE: i64 = 20_000;
const REASONS: usize = 20;

#[derive(Debug, Clone)]
pub struct PgAnalyticsRepository {
    pool: PgPool,
}

/// Sums for [`Counts`], over rows of `mail_stats_hourly`. `$1`: start. Attempts count only
/// in hours with message details: elsewhere it is unknown how many failed.
const SUMS: &str = "coalesce(sum(count) FILTER (WHERE kind = 'delivered'), 0)::bigint AS delivered,
    coalesce(sum(count) FILTER (WHERE kind = 'bounced'), 0)::bigint AS bounced,
    coalesce(sum(count) FILTER (WHERE kind = 'expired'), 0)::bigint AS expired,
    coalesce(sum(count) FILTER (WHERE kind = 'deferred'), 0)::bigint AS deferred,
    coalesce(sum(count) FILTER (WHERE kind = 'complained'), 0)::bigint AS complained,
    coalesce(sum(count) FILTER (WHERE kind IN ('delivered', 'bounced')
        AND hour IN (SELECT r.hour FROM mail_stats_hourly r WHERE r.kind IN ('received', 'deferred')
            AND r.hour >= date_trunc('hour', $1, 'UTC'))), 0)::bigint AS attempts_since";

fn counts(r: &PgRow) -> Counts {
    Counts {
        delivered: r.get("delivered"),
        bounced: r.get("bounced"),
        expired: r.get("expired"),
        deferred: r.get("deferred"),
        complained: r.get("complained"),
        attempts_since: r.get("attempts_since"),
    }
}

impl PgAnalyticsRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Everything that happened in an hour.
    async fn events(&self, hour: DateTime<Utc>) -> sqlx::Result<Vec<EventGroup>> {
        let rows = sqlx::query(
            "SELECT provider, coalesce(egress_source, '') AS source, coalesce(domain, '') AS domain,
                    type, count(*) AS n
             FROM (SELECT provider, egress_source, domain, type FROM mail_records
                   WHERE occurred_at >= $1 AND occurred_at < $1 + interval '1 hour'
                   UNION ALL
                   SELECT provider, egress_source, domain, type FROM mail_events
                   WHERE occurred_at >= $1 AND occurred_at < $1 + interval '1 hour'
                   UNION ALL
                   SELECT provider, egress_source, rtrim(split_part(original_rcpt, '@', 2), '>'),
                          'complaint'
                   FROM feedback_reports
                   WHERE verified AND coalesce(lower(feedback_type), 'abuse') IN ('abuse', 'fraud')
                     AND occurred_at >= $1 AND occurred_at < $1 + interval '1 hour') events
             GROUP BY 1, 2, 3, 4",
        )
        .bind(hour)
        .fetch_all(&self.pool)
        .await?;
        let group = |r: &PgRow| {
            let record_type: String = r.get("type");
            let kind = if record_type == "complaint" {
                StatKind::Complained
            } else {
                StatKind::of(&record_type)?
            };
            Some(EventGroup {
                provider: r.get("provider"),
                egress_source: r.get("source"),
                domain: r.get("domain"),
                kind,
                count: r.get("n"),
            })
        };
        Ok(rows.iter().filter_map(group).collect())
    }

    /// The same per routing rule, for mail of which it is known.
    async fn count_rules(tx: &mut PgConnection, hour: DateTime<Utc>) -> sqlx::Result<()> {
        // Raw data that was deleted meanwhile must not lower a count.
        sqlx::query(
            "WITH found AS (
                 SELECT routing_rule AS rule, CASE type WHEN 'Delivery' THEN 'delivered'
                            WHEN 'Bounce' THEN 'bounced' WHEN 'Expiration' THEN 'expired'
                            WHEN 'TransientFailure' THEN 'deferred' END AS kind, count(*) AS n
                 FROM (SELECT routing_rule, type, provider FROM mail_records
                       WHERE occurred_at >= $1 AND occurred_at < $1 + interval '1 hour'
                       UNION ALL
                       SELECT routing_rule, type, provider FROM mail_events
                       WHERE occurred_at >= $1 AND occurred_at < $1 + interval '1 hour') events
                 WHERE routing_rule IS NOT NULL AND provider IS DISTINCT FROM 'internal'
                 GROUP BY 1, 2)
             INSERT INTO routing_stats_hourly AS s (hour, rule, kind, count)
             SELECT $1, rule, kind, n FROM found WHERE kind IS NOT NULL
             ON CONFLICT (hour, rule, kind) DO UPDATE SET count = greatest(s.count, EXCLUDED.count)",
        )
        .bind(hour)
        .execute(tx)
        .await
        .map(drop)
    }

    /// Counts an hour again. A kind of which there was more before is kept: then
    /// its raw data has been deleted meanwhile.
    async fn count(&self, hour: DateTime<Utc>) -> sqlx::Result<()> {
        let rows = count_hour(self.events(hour).await?);
        let mut tx = self.pool.begin().await?;
        // Two nodes can both be the leader for a moment.
        sqlx::query("SELECT 1 FROM statistics_state WHERE id = 1 FOR UPDATE")
            .execute(&mut *tx)
            .await?;
        let known: Vec<(String, i64)> = sqlx::query_as(
            "SELECT kind, sum(count)::bigint FROM mail_stats_hourly WHERE hour = $1 GROUP BY kind",
        )
        .bind(hour)
        .fetch_all(&mut *tx)
        .await?;
        let counted = |kind: &str| -> i64 {
            let same = rows.iter().filter(|r| r.kind.as_str() == kind);
            same.map(|r| r.count).sum()
        };
        let kept: Vec<String> = known
            .into_iter()
            .filter(|(kind, before)| *before > counted(kind))
            .map(|(kind, _)| kind)
            .collect();
        let rows: Vec<HourlyCount> = rows
            .iter()
            .filter(|r| !kept.iter().any(|k| k == r.kind.as_str()))
            .cloned()
            .collect();
        sqlx::query("DELETE FROM mail_stats_hourly WHERE hour = $1 AND kind <> ALL($2)")
            .bind(hour)
            .bind(&kept)
            .execute(&mut *tx)
            .await?;
        let column = |f: fn(&HourlyCount) -> &str| -> Vec<&str> { rows.iter().map(f).collect() };
        sqlx::query(
            "INSERT INTO mail_stats_hourly (hour, provider, egress_source, domain, kind, count)
             SELECT $1, * FROM unnest($2::text[], $3::text[], $4::text[], $5::text[], $6::bigint[])",
        )
        .bind(hour)
        .bind(column(|r| &r.provider))
        .bind(column(|r| &r.egress_source))
        .bind(column(|r| &r.domain))
        .bind(column(|r| r.kind.as_str()))
        .bind(rows.iter().map(|r| r.count).collect::<Vec<i64>>())
        .execute(&mut *tx)
        .await?;
        Self::count_rules(&mut tx, hour).await?;
        tx.commit().await
    }

    /// The hours with something that arrived since the last run.
    async fn count_new(&self) -> sqlx::Result<()> {
        let row = sqlx::query("SELECT processed_until, now() AS now FROM statistics_state")
            .fetch_one(&self.pool)
            .await?;
        let since: DateTime<Utc> = row.get("processed_until");
        let hours: Vec<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT DISTINCT date_trunc('hour', occurred_at, 'UTC') AS hour
             FROM (SELECT occurred_at FROM mail_records WHERE ingested_at >= $1 AND occurred_at > $3
                   UNION ALL SELECT occurred_at FROM mail_events WHERE ingested_at >= $1 AND occurred_at > $3
                   UNION ALL SELECT occurred_at FROM feedback_reports WHERE occurred_at >= $1) new
             WHERE occurred_at > now() - make_interval(days => $2)
             ORDER BY hour",
        )
        .bind(since - Duration::minutes(OVERLAP_MINUTES))
        .bind(days(STATISTICS_DAYS))
        .bind(since - Duration::days(MAX_LATE_DAYS))
        .fetch_all(&self.pool)
        .await?;
        for hour in hours {
            self.count(hour).await?;
        }
        sqlx::query("UPDATE statistics_state SET processed_until = $1")
            .bind(row.get::<DateTime<Utc>, _>("now"))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// The latest hour with mail that is not counted yet. `None` when all is.
    async fn count_older(&self) -> sqlx::Result<Option<DateTime<Utc>>> {
        let from: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT backfilled_from FROM statistics_state WHERE NOT backfill_done",
        )
        .fetch_optional(&self.pool)
        .await?;
        let Some(from) = from else { return Ok(None) };
        // Both limits as values: otherwise TimescaleDB looks into every chunk.
        let next: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT date_trunc('hour', max(at), 'UTC') FROM (
                (SELECT occurred_at AS at FROM mail_records
                 WHERE occurred_at < $1 AND occurred_at > $2 ORDER BY occurred_at DESC LIMIT 1)
                UNION ALL
                (SELECT occurred_at FROM mail_events
                 WHERE occurred_at < $1 AND occurred_at > $2 ORDER BY occurred_at DESC LIMIT 1)
                UNION ALL
                (SELECT occurred_at FROM feedback_reports
                 WHERE occurred_at < $1 AND occurred_at > $2 ORDER BY occurred_at DESC LIMIT 1)
             ) latest",
        )
        .bind(from)
        .bind(Utc::now() - Duration::days(STATISTICS_DAYS))
        .fetch_one(&self.pool)
        .await?;
        if let Some(hour) = next {
            self.count(hour).await?;
        }
        sqlx::query(
            "UPDATE statistics_state SET backfilled_from = coalesce($1, backfilled_from),
                    backfill_done = $1 IS NULL",
        )
        .bind(next)
        .execute(&self.pool)
        .await?;
        Ok(next)
    }
}

fn days(n: i64) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn dimension(by: Dimension) -> &'static str {
    match by {
        Dimension::Provider => "provider",
        Dimension::Source => "egress_source",
    }
}

/// `$2`: since; `$3`, `$4`: provider and source or null.
const SELECTED: &str = "hour >= date_trunc('hour', $2, 'UTC') AND provider <> 'internal'
    AND ($3::text IS NULL OR provider = $3) AND ($4::text IS NULL OR egress_source = $4)";

#[async_trait]
impl AnalyticsRepository for PgAnalyticsRepository {
    async fn refresh(&self, budget: std::time::Duration) -> DomainResult<bool> {
        let started = Instant::now();
        self.count_new().await.map_err(map_sqlx)?;
        for table in ["mail_stats_hourly", "routing_stats_hourly"] {
            sqlx::query(&format!(
                "DELETE FROM {table} WHERE hour < now() - make_interval(days => $1)"
            ))
            .bind(days(STATISTICS_DAYS))
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        }
        while started.elapsed() < budget {
            if self.count_older().await.map_err(map_sqlx)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn table(
        &self,
        by: Dimension,
        since: DateTime<Utc>,
        filter: &StatsFilter,
    ) -> DomainResult<StatsTable> {
        let state = sqlx::query(
            "SELECT processed_until, backfilled_from, backfill_done,
                    (SELECT min(hour) FROM mail_stats_hourly
                     WHERE hour >= date_trunc('hour', $1, 'UTC')
                       AND kind IN ('received', 'deferred')) AS deferrals_since
             FROM statistics_state",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let deferrals_since: Option<DateTime<Utc>> = state.get("deferrals_since");
        let by = dimension(by);
        let rows = sqlx::query(&format!(
            "SELECT {by} AS key, {SUMS},
                    EXISTS (SELECT 1 FROM mail_stats_hourly c WHERE c.kind = 'complained'
                            AND c.{by} = s.{by}
                            AND ($3::text IS NULL OR c.provider = $3)) AS complaints_known
             FROM mail_stats_hourly s WHERE {SELECTED} AND kind NOT IN ('received', 'other')
             GROUP BY {by}
             ORDER BY sum(count) FILTER (WHERE kind IN ('delivered', 'bounced', 'expired'))
                 DESC NULLS LAST, {by}"
        ))
        .bind(since)
        .bind(since)
        .bind(&filter.provider)
        .bind(&filter.source)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let done: bool = state.get("backfill_done");
        let from: DateTime<Utc> = state.get("backfilled_from");
        Ok(StatsTable {
            groups: rows
                .iter()
                .map(|r| GroupCounts {
                    key: r.get("key"),
                    counts: counts(r),
                    complaints_known: r.get("complaints_known"),
                })
                .collect(),
            deferrals_since,
            updated_at: state.get("processed_until"),
            counted_from: (!done && from > since).then_some(from),
        })
    }

    async fn rules(&self, since: DateTime<Utc>) -> DomainResult<StatsTable> {
        let state = sqlx::query(
            "SELECT processed_until,
                    (SELECT min(hour) FROM mail_stats_hourly
                     WHERE hour >= date_trunc('hour', $1, 'UTC')
                       AND kind IN ('received', 'deferred')) AS deferrals_since
             FROM statistics_state",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let rows = sqlx::query(&format!(
            "SELECT rule AS key, {SUMS} FROM routing_stats_hourly
             WHERE hour >= date_trunc('hour', $1, 'UTC') GROUP BY rule
             ORDER BY sum(count) FILTER (WHERE kind <> 'deferred') DESC NULLS LAST, rule"
        ))
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let group = |r: &PgRow| GroupCounts {
            key: r.get("key"),
            counts: counts(r),
            complaints_known: false,
        };
        Ok(StatsTable {
            groups: rows.iter().map(group).collect(),
            deferrals_since: state.get("deferrals_since"),
            updated_at: state.get("processed_until"),
            // Mail from before has no rule, so there is nothing to wait for.
            counted_from: None,
        })
    }

    async fn timeline(
        &self,
        since: DateTime<Utc>,
        by_hour: bool,
        filter: &StatsFilter,
    ) -> DomainResult<Vec<TimelinePoint>> {
        let unit = if by_hour { "hour" } else { "day" };
        let rows = sqlx::query(&format!(
            "SELECT date_trunc('{unit}', hour, 'UTC') AS at, {SUMS}
             FROM mail_stats_hourly WHERE {SELECTED} GROUP BY at ORDER BY at"
        ))
        .bind(since)
        .bind(since)
        .bind(&filter.provider)
        .bind(&filter.source)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| TimelinePoint {
                at: r.get("at"),
                counts: counts(r),
            })
            .collect())
    }

    async fn reasons(
        &self,
        since: DateTime<Utc>,
        filter: &StatsFilter,
    ) -> DomainResult<Vec<Reason>> {
        const FAILURES: &str = "occurred_at >= $1
            AND ($2::text IS NULL OR provider = $2 OR provider IS NULL)
            AND ($3::text IS NULL OR egress_source = $3)
            AND provider IS DISTINCT FROM 'internal' AND response IS NOT NULL
            ORDER BY occurred_at DESC LIMIT $4";
        let rows = sqlx::query(&format!(
            "SELECT type, provider, domain, response, count(*) AS n FROM (
                (SELECT type, provider, domain, response FROM mail_records
                 WHERE type IN ('Bounce', 'Expiration') AND {FAILURES})
                UNION ALL
                (SELECT type, provider, domain, response FROM mail_events
                 WHERE type = 'TransientFailure' AND {FAILURES})) failed
             GROUP BY 1, 2, 3, 4"
        ))
        .bind(since)
        .bind(&filter.provider)
        .bind(&filter.source)
        .bind(REASON_SAMPLE)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let mut found: HashMap<(StatKind, String), i64> = HashMap::new();
        for r in &rows {
            let provider: Option<String> = r.get("provider");
            let domain: Option<String> = r.get("domain");
            let provider = provider.unwrap_or_else(|| {
                let domain = domain.unwrap_or_default();
                Provider::of_domain(&domain).key().into()
            });
            let Some(kind) = StatKind::of(r.get("type")) else {
                continue;
            };
            if filter.provider.as_ref().is_none_or(|p| *p == provider) {
                let response = normalize_response(r.get("response"));
                *found.entry((kind, response)).or_default() += r.get::<i64, _>("n");
            }
        }
        let mut reasons: Vec<Reason> = found
            .into_iter()
            .map(|((kind, response), count)| Reason {
                response,
                kind: kind.as_str(),
                count,
            })
            .collect();
        reasons.sort_by(|a, b| b.count.cmp(&a.count).then(a.response.cmp(&b.response)));
        reasons.truncate(REASONS);
        Ok(reasons)
    }
}
