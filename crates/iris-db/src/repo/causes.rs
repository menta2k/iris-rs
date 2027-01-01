//! The policy per cause of failed deliveries, and what the policies did (spec 037).

use async_trait::async_trait;
use iris_core::cause::Cause;
use iris_core::cause_policy::{CauseEvent, CauseNumbers, CausePolicy, CausePolicyRepository, Mode};
use iris_core::{DomainError, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgCausePolicyRepository {
    pool: PgPool,
}

impl PgCausePolicyRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn whole(n: i32) -> u32 {
    u32::try_from(n).unwrap_or(0)
}

/// `None` for a row that this version does not understand.
fn policy(r: &PgRow) -> Option<CausePolicy> {
    Some(CausePolicy {
        cause: Cause::parse(r.get("cause"))?,
        mode: Mode::parse(r.get("mode"))?,
        threshold: whole(r.get("threshold")),
        period_secs: r.get::<Option<i32>, _>("period_secs").map(whole),
        durations: r
            .get::<Vec<i32>, _>("durations")
            .into_iter()
            .map(whole)
            .collect(),
    })
}

#[async_trait]
impl CausePolicyRepository for PgCausePolicyRepository {
    async fn list(&self) -> DomainResult<Vec<CausePolicy>> {
        let rows = sqlx::query("SELECT * FROM cause_policies ORDER BY cause")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().filter_map(policy).collect())
    }

    async fn set(&self, new: CausePolicy) -> DomainResult<CausePolicy> {
        let number = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        let row = sqlx::query(
            "INSERT INTO cause_policies (cause, mode, threshold, period_secs, durations)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (cause) DO UPDATE SET mode = EXCLUDED.mode,
                 threshold = EXCLUDED.threshold, period_secs = EXCLUDED.period_secs,
                 durations = EXCLUDED.durations, updated_at = now()
             RETURNING *",
        )
        .bind(new.cause.as_str())
        .bind(new.mode.as_str())
        .bind(number(new.threshold))
        .bind(new.period_secs.map(number))
        .bind(
            new.durations
                .iter()
                .copied()
                .map(number)
                .collect::<Vec<_>>(),
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        policy(&row).ok_or_else(|| DomainError::dependency("the stored policy is not readable"))
    }

    async fn numbers(&self, days: u32) -> DomainResult<Vec<(Cause, CauseNumbers)>> {
        let rows = sqlx::query(
            "SELECT cause, sum(failures)::bigint AS failures, sum(suppressed)::bigint AS suppressed,
                    sum(would)::bigint AS would
             FROM (SELECT cause, count(*) AS failures, 0 AS suppressed, 0 AS would
                   FROM mail_records
                   WHERE occurred_at > now() - make_interval(days => $1) AND cause IS NOT NULL
                   GROUP BY cause
                   UNION ALL
                   SELECT cause, count(*), 0, 0 FROM mail_events
                   WHERE occurred_at > now() - make_interval(days => $1) AND cause IS NOT NULL
                   GROUP BY cause
                   UNION ALL
                   SELECT cause, 0, count(*) FILTER (WHERE kind = 'suppressed'),
                          count(*) FILTER (WHERE kind = 'would')
                   FROM cause_events WHERE at > now() - make_interval(days => $1)
                   GROUP BY cause) AS all_of
             GROUP BY cause",
        )
        .bind(i32::try_from(days).unwrap_or(i32::MAX))
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let number = |r: &PgRow, column| u64::try_from(r.get::<i64, _>(column)).unwrap_or(0);
        Ok(rows
            .iter()
            .filter_map(|r| {
                let numbers = CauseNumbers {
                    failures: number(r, "failures"),
                    suppressed: number(r, "suppressed"),
                    would: number(r, "would"),
                };
                Some((Cause::parse(r.get("cause"))?, numbers))
            })
            .collect())
    }

    async fn events_for_address(
        &self,
        limit: u32,
        address: Option<&str>,
    ) -> DomainResult<Vec<CauseEvent>> {
        let address = address.map(str::to_ascii_lowercase);
        let domain = address
            .as_deref()
            .and_then(|a| a.rsplit_once('@'))
            .map(|(_, d)| format!("@{d}"));
        let rows = sqlx::query(
            "SELECT * FROM cause_events WHERE $2::text IS NULL OR lower(target) = $2 OR lower(target) = $3
             ORDER BY at DESC, cause, target, kind LIMIT $1",
        )
            .bind(i64::from(limit))
            .bind(address)
            .bind(domain)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .filter_map(|r| {
                Some(CauseEvent {
                    at: r.get("at"),
                    cause: Cause::parse(r.get("cause"))?,
                    target: r.get("target"),
                    suppressed: r.get::<&str, _>("kind") == "suppressed",
                    failures: whole(r.get("failures")),
                    step: whole(r.get("step")),
                })
            })
            .collect())
    }
}
