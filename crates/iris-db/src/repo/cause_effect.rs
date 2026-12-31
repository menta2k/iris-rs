//! Counts a failure towards the threshold of its cause and, when that is reached,
//! suppresses for the next of the durations (spec 037). Runs in the transaction that
//! stores the event, so no event is counted twice.

use chrono::{DateTime, Utc};
use iris_core::cause_policy::CauseCount;
use iris_core::entity::SuppressionEntry;
use iris_core::{DomainResult, NewSuppression};
use sqlx::PgConnection;

use super::map_sqlx;
use super::suppression::store;

/// After so long without a suppression the durations start from the first again.
const STEP_FORGOTTEN_AFTER: &str = "1 year";

/// Count one failure. The new entry, if this put a suppression in force.
pub(super) async fn count_failure(
    conn: &mut PgConnection,
    count: &CauseCount,
    at: DateTime<Utc>,
) -> DomainResult<Option<SuppressionEntry>> {
    let cause = count.cause.as_str();
    // Two nodes counting for the same address must see each other's failures.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('cause:' || lower($1), 0))")
        .bind(&count.target)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    let failures = match count.period_secs {
        Some(period) if count.threshold > 1 => within(conn, count, at, period).await?,
        _ => 1,
    };
    if failures < count.threshold {
        return Ok(None);
    }
    // The count starts over, whatever happens now.
    sqlx::query("DELETE FROM cause_failures WHERE target = lower($1) AND cause = $2")
        .bind(&count.target)
        .bind(cause)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    if count.watch {
        record(conn, count, "would", failures, 0).await?;
        return Ok(None);
    }
    // An entry in force is left as it is, whoever made it: mail that was still waiting
    // may fail again and must not make the suppression longer.
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM suppression_entries
                        WHERE lower(address) = lower($1) AND mailclass = ''
                          AND (expires_at IS NULL OR expires_at > now()))",
    )
    .bind(&count.target)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    if active {
        return Ok(None);
    }
    let step = next_step(conn, count).await?;
    let secs = count.durations.get(step).copied().unwrap_or(0);
    let entry = store(
        conn,
        &NewSuppression {
            address: count.target.clone(),
            mailclass: String::new(),
            reason: reason(count, failures, step),
            source: count.source.clone(),
            ttl_secs: (secs > 0).then(|| u64::from(secs)),
        },
    )
    .await?;
    record(conn, count, "suppressed", failures, step + 1).await?;
    Ok(Some(entry))
}

/// Add this failure and say how many there are within the period.
async fn within(
    conn: &mut PgConnection,
    count: &CauseCount,
    at: DateTime<Utc>,
    period_secs: u32,
) -> DomainResult<u32> {
    let failures: i64 = sqlx::query_scalar(
        "WITH added AS (
             INSERT INTO cause_failures (target, cause, at) VALUES (lower($1), $2, $3)),
         old AS (
             DELETE FROM cause_failures
             WHERE target = lower($1) AND cause = $2 AND at <= $3 - make_interval(secs => $4))
         SELECT count(*) + 1 FROM cause_failures
         WHERE target = lower($1) AND cause = $2 AND at > $3 - make_interval(secs => $4)",
    )
    .bind(&count.target)
    .bind(count.cause.as_str())
    .bind(at)
    .bind(f64::from(period_secs))
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(u32::try_from(failures).unwrap_or(u32::MAX))
}

/// Which of the durations is next, from 0, and remember it.
async fn next_step(conn: &mut PgConnection, count: &CauseCount) -> DomainResult<usize> {
    let last = i32::try_from(count.durations.len().saturating_sub(1)).unwrap_or(0);
    let step: i32 = sqlx::query_scalar(&format!(
        "INSERT INTO cause_history AS h (target, cause, step, last_at)
         VALUES (lower($1), $2, 0, now())
         ON CONFLICT (target, cause) DO UPDATE SET last_at = now(),
             step = CASE WHEN h.last_at < now() - interval '{STEP_FORGOTTEN_AFTER}' THEN 0
                         ELSE least(h.step + 1, $3) END
         RETURNING step"
    ))
    .bind(&count.target)
    .bind(count.cause.as_str())
    .bind(last)
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(usize::try_from(step).unwrap_or(0))
}

/// `mailbox full (3 failures, step 1 of 2)`: what the Suppressions page shows.
fn reason(count: &CauseCount, failures: u32, step: usize) -> String {
    let mut details = Vec::new();
    if count.threshold > 1 {
        details.push(format!("{failures} failures"));
    }
    if count.durations.len() > 1 {
        details.push(format!("step {} of {}", step + 1, count.durations.len()));
    }
    let cause = count.cause.label().to_lowercase();
    if details.is_empty() {
        cause
    } else {
        format!("{cause} ({})", details.join(", "))
    }
}

async fn record(
    conn: &mut PgConnection,
    count: &CauseCount,
    kind: &str,
    failures: u32,
    step: usize,
) -> DomainResult<()> {
    sqlx::query(
        "INSERT INTO cause_events (cause, target, kind, failures, step)
         VALUES ($1, lower($2), $3, $4, $5)",
    )
    .bind(count.cause.as_str())
    .bind(&count.target)
    .bind(kind)
    .bind(i32::try_from(failures).unwrap_or(i32::MAX))
    .bind(i32::try_from(step).unwrap_or(0))
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}
