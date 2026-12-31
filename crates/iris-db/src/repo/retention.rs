//! Retention policies, and carrying them out (spec 010 US5).

use async_trait::async_trait;
use iris_core::entity::RetentionPolicy;
use iris_core::{
    check_retention, DomainError, DomainResult, RetentionRepository, RetentionResult,
    RetentionState, MIN_AUDIT_DAYS, RETENTION_TABLES,
};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgRetentionRepository {
    pool: PgPool,
}

impl PgRetentionRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn policy(r: &PgRow) -> RetentionPolicy {
    RetentionPolicy {
        id: r.get("id"),
        table_name: r.get("table_name"),
        compress_after_days: r.get("compress_after_days"),
        drop_after_days: r.get("drop_after_days"),
    }
}

/// Delete chunks that hold only data older than `days`.
async fn drop_old(conn: &mut PgConnection, table: &'static str, days: i32) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!(
        "SELECT count(*) FROM drop_chunks('{table}', older_than => now() - make_interval(days => $1))"
    ))
    .bind(days)
    .fetch_one(conn)
    .await
}

/// Compress chunks that hold only data older than `days`, one at a time, so that
/// what is done stays done. Counts in `done`.
async fn compress_old(
    conn: &mut PgConnection,
    table: &'static str,
    days: i32,
    done: &mut i64,
) -> sqlx::Result<()> {
    let chunks: Vec<String> = sqlx::query_scalar(
        "SELECT format('%I.%I', chunk_schema, chunk_name) FROM timescaledb_information.chunks
         WHERE hypertable_schema = current_schema() AND hypertable_name = $1
           AND NOT is_compressed AND range_end <= now() - make_interval(days => $2)
         ORDER BY range_end",
    )
    .bind(table)
    .bind(days)
    .fetch_all(&mut *conn)
    .await?;
    if chunks.is_empty() {
        return Ok(());
    }
    let ready: bool = sqlx::query_scalar(
        "SELECT compression_enabled FROM timescaledb_information.hypertables
         WHERE hypertable_schema = current_schema() AND hypertable_name = $1",
    )
    .bind(table)
    .fetch_one(&mut *conn)
    .await?;
    if !ready {
        sqlx::query(&format!(
            "ALTER TABLE {table} SET (timescaledb.compress,
                 timescaledb.compress_orderby = 'occurred_at DESC')"
        ))
        .execute(&mut *conn)
        .await?;
    }
    for chunk in chunks {
        sqlx::query("SELECT compress_chunk($1::text::regclass, if_not_compressed => true)")
            .bind(chunk)
            .execute(&mut *conn)
            .await?;
        *done += 1;
    }
    Ok(())
}

async fn size(conn: &mut PgConnection, table: &'static str) -> sqlx::Result<i64> {
    sqlx::query_scalar(&format!("SELECT hypertable_size('{table}')"))
        .fetch_one(conn)
        .await
}

/// Policies saved by old versions can have 0, which their page explained as never.
async fn apply(
    conn: &mut PgConnection,
    table: &'static str,
    p: &RetentionPolicy,
    result: &mut RetentionResult,
) -> sqlx::Result<()> {
    let before = size(conn, table).await?;
    if p.drop_after_days > 0 {
        // Old versions accepted less.
        let least = if table == "audit_entries" {
            MIN_AUDIT_DAYS
        } else {
            1
        };
        result.dropped = drop_old(conn, table, p.drop_after_days.max(least)).await?;
    }
    if p.compress_after_days > 0 {
        compress_old(conn, table, p.compress_after_days, &mut result.compressed).await?;
    }
    result.freed_bytes = (before - size(conn, table).await?).max(0);
    Ok(())
}

#[async_trait]
impl RetentionRepository for PgRetentionRepository {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        let rows = sqlx::query("SELECT * FROM retention_policies ORDER BY table_name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(policy).collect())
    }

    async fn upsert(
        &self,
        table: &str,
        compress_days: i32,
        drop_days: i32,
    ) -> DomainResult<RetentionPolicy> {
        check_retention(table, compress_days, drop_days)?;
        let row = sqlx::query(
            "INSERT INTO retention_policies (table_name, compress_after_days, drop_after_days)
             VALUES ($1, $2, $3)
             ON CONFLICT (table_name) DO UPDATE SET compress_after_days = $2,
                 drop_after_days = $3, updated_at = now()
             RETURNING *",
        )
        .bind(table)
        .bind(compress_days)
        .bind(drop_days)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(policy(&row))
    }

    async fn state(&self) -> DomainResult<RetentionState> {
        let row = sqlx::query("SELECT * FROM retention_state WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(RetentionState {
            confirmed_at: row.get("confirmed_at"),
            last_run_at: row.get("last_run_at"),
            last_result: row.get("last_result"),
        })
    }

    async fn confirm(&self) -> DomainResult<()> {
        sqlx::query(
            "UPDATE retention_state SET confirmed_at = COALESCE(confirmed_at, now()) WHERE id = 1",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn tidy(&self) -> DomainResult<()> {
        // Spec 037. A failure counts for 30 days at most; the pages show 7 days of
        // decisions; after a year the durations start from the first again.
        for statement in [
            "DELETE FROM cause_failures WHERE at < now() - interval '31 days'",
            "DELETE FROM cause_events WHERE at < now() - interval '90 days'",
            "DELETE FROM cause_history WHERE last_at < now() - interval '1 year'",
        ] {
            sqlx::query(statement)
                .execute(&self.pool)
                .await
                .map_err(map_sqlx)?;
        }
        Ok(())
    }

    async fn run(&self) -> DomainResult<Vec<RetentionResult>> {
        if self.state().await?.confirmed_at.is_none() {
            return Err(DomainError::conflict(
                "confirm first that old data may be deleted",
            ));
        }
        // Not returned to the pool: closing it releases the lock, however this ends.
        let mut conn = self.pool.acquire().await.map_err(map_sqlx)?.detach();
        let locked: bool = sqlx::query_scalar(
            "SELECT pg_try_advisory_lock(hashtextextended(current_schema() || ':retention', 0))",
        )
        .fetch_one(&mut conn)
        .await
        .map_err(map_sqlx)?;
        if !locked {
            return Err(DomainError::conflict("retention is already running"));
        }
        // Waiting for a lock on a table makes new inserts wait too.
        sqlx::query("SET lock_timeout = '10s'")
            .execute(&mut conn)
            .await
            .map_err(map_sqlx)?;

        let mut results = Vec::new();
        for p in self.list().await? {
            let Some(table) = RETENTION_TABLES.into_iter().find(|t| *t == p.table_name) else {
                tracing::warn!(table = %p.table_name, "retention policy for an unknown table");
                continue;
            };
            let mut result = RetentionResult {
                table: table.into(),
                dropped: 0,
                compressed: 0,
                freed_bytes: 0,
                error: None,
            };
            if let Err(e) = apply(&mut conn, table, &p, &mut result).await {
                result.error = Some(e.to_string());
            }
            results.push(result);
        }
        sqlx::query(
            "UPDATE retention_state SET last_run_at = now(), last_result = $1 WHERE id = 1",
        )
        .bind(serde_json::json!(results))
        .execute(&mut conn)
        .await
        .map_err(map_sqlx)?;
        Ok(results)
    }
}
