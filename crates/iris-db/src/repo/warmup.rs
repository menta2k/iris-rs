//! Warm-up schedules and what happened to them (spec 016).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::warmup::{
    RateLimits, WarmupEvent, WarmupRepository, WarmupSchedule, WarmupSettings, WarmupStatus,
    WarmupStep,
};
use iris_core::{DomainError, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

/// `w.ip` is the address that was warmed up so far. For schedules of earlier versions it is
/// what was typed in, and may belong to no VMTA.
const SELECT: &str = "SELECT w.*, v.name AS vmta_name, coalesce(v.ip_address, w.ip) AS address
    FROM warmup_schedules w LEFT JOIN vmtas v ON v.id = w.vmta_id";

#[derive(Debug, Clone)]
pub struct PgWarmupRepository {
    pool: PgPool,
}

impl PgWarmupRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn schedule(r: &PgRow) -> WarmupSchedule {
    WarmupSchedule {
        id: r.get("id"),
        vmta_id: r.get("vmta_id"),
        vmta_name: r.get("vmta_name"),
        ip: r.get("address"),
        warmed_ip: r.get("ip"),
        plan: r.get("plan"),
        stage: r.get("stage"),
        stage_since: r.get("stage_since"),
        // The table allows no others.
        status: WarmupStatus::parse(r.get("status")).unwrap_or(WarmupStatus::Draft),
        pause_reason: r.get("pause_reason"),
        paused_by_iris: r.get("paused_by_iris"),
        auto_resume: r.get("auto_resume"),
        limits: RateLimits {
            max_bounce_rate: r.get("max_bounce_rate"),
            max_deferral_rate: r.get("max_deferral_rate"),
            max_complaint_rate: r.get("max_complaint_rate"),
        },
        signals_since: r.get("signals_since"),
        good_since: r.get("good_since"),
        updated_at: r.get("updated_at"),
    }
}

async fn record(
    tx: &mut PgConnection,
    s: &WarmupSchedule,
    kind: &str,
    actor: Option<&str>,
    detail: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO warmup_events (schedule_id, kind, stage, daily_limit, actor, detail)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(s.id)
    .bind(kind)
    .bind(s.stage)
    .bind(s.daily_limit())
    .bind(actor)
    .bind(detail)
    .execute(tx)
    .await
    .map(|_| ())
}

async fn read(tx: &mut PgConnection, id: Uuid) -> sqlx::Result<Option<WarmupSchedule>> {
    let row = sqlx::query(&format!("{SELECT} WHERE w.id = $1"))
        .bind(id)
        .fetch_optional(tx)
        .await?;
    Ok(row.as_ref().map(schedule))
}

/// What an operator sees as changed in the settings.
fn changes(before: &WarmupSchedule, new: &WarmupSettings) -> String {
    let changed = [
        (Some(new.vmta_id) != before.vmta_id, "VMTA"),
        (new.plan != before.plan, "plan"),
        (new.limits != before.limits, "limits"),
        (new.auto_resume != before.auto_resume, "resuming by itself"),
    ];
    let names: Vec<&str> = changed
        .into_iter()
        .filter_map(|(is, name)| is.then_some(name))
        .collect();
    if names.is_empty() {
        return String::new();
    }
    format!("Changed: {}.", names.join(", "))
}

/// Two requests for the same VMTA wait for each other here.
async fn reserve(tx: &mut PgConnection, vmta: Uuid) -> DomainResult<()> {
    let found = sqlx::query("SELECT id FROM vmtas WHERE id = $1 FOR UPDATE")
        .bind(vmta)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
    if found.is_none() {
        return Err(DomainError::validation("there is no such VMTA"));
    }
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM warmup_schedules
                        WHERE vmta_id = $1 AND status <> 'completed')",
    )
    .bind(vmta)
    .fetch_one(tx)
    .await
    .map_err(map_sqlx)?;
    if exists {
        return Err(DomainError::conflict("this VMTA has a warm-up already"));
    }
    Ok(())
}

/// Someone else changed it after it was read.
fn changed_meanwhile() -> DomainError {
    DomainError::conflict("the warm-up was changed in the meantime; load it again")
}

#[async_trait]
impl WarmupRepository for PgWarmupRepository {
    async fn list(&self) -> DomainResult<Vec<WarmupSchedule>> {
        let rows = sqlx::query(&format!(
            "{SELECT} ORDER BY w.status = 'completed', v.name NULLS LAST, w.created_at DESC"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(schedule).collect())
    }

    async fn get(&self, id: Uuid) -> DomainResult<Option<WarmupSchedule>> {
        let mut conn = self.pool.acquire().await.map_err(map_sqlx)?;
        read(&mut conn, id).await.map_err(map_sqlx)
    }

    async fn create(&self, new: &WarmupSettings, actor: &str) -> DomainResult<WarmupSchedule> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        if let Err(e) = reserve(&mut tx, new.vmta_id).await {
            // Dropping it would keep its locks until the connection is used again.
            tx.rollback().await.map_err(map_sqlx)?;
            return Err(e);
        }
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO warmup_schedules (vmta_id, plan, auto_resume, max_bounce_rate,
                 max_deferral_rate, max_complaint_rate, status)
             VALUES ($1, $2, $3, $4, $5, $6, 'draft') RETURNING id",
        )
        .bind(new.vmta_id)
        .bind(&new.plan)
        .bind(new.auto_resume)
        .bind(new.limits.max_bounce_rate)
        .bind(new.limits.max_deferral_rate)
        .bind(new.limits.max_complaint_rate)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let created = read(&mut tx, id).await.map_err(map_sqlx)?;
        let created = created.ok_or_else(|| DomainError::internal("the warm-up is gone"))?;
        record(&mut tx, &created, "created", Some(actor), "")
            .await
            .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(created)
    }

    async fn change(
        &self,
        before: &WarmupSchedule,
        new: &WarmupSettings,
        actor: &str,
    ) -> DomainResult<WarmupSchedule> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        if before.vmta_id != Some(new.vmta_id) {
            if let Err(e) = reserve(&mut tx, new.vmta_id).await {
                // Dropping it would keep its locks until the connection is used again.
                tx.rollback().await.map_err(map_sqlx)?;
                return Err(e);
            }
        }
        let done = sqlx::query(
            "UPDATE warmup_schedules SET vmta_id = $4, plan = $5, auto_resume = $6,
                 max_bounce_rate = $7, max_deferral_rate = $8, max_complaint_rate = $9,
                 updated_at = clock_timestamp()
             WHERE id = $1 AND status = $2 AND stage = $3 AND updated_at = $10
                 AND vmta_id IS NOT DISTINCT FROM $11",
        )
        .bind(before.id)
        .bind(before.status.as_str())
        .bind(before.stage)
        .bind(new.vmta_id)
        .bind(&new.plan)
        .bind(new.auto_resume)
        .bind(new.limits.max_bounce_rate)
        .bind(new.limits.max_deferral_rate)
        .bind(new.limits.max_complaint_rate)
        .bind(before.updated_at)
        .bind(before.vmta_id)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            tx.rollback().await.map_err(map_sqlx)?;
            return Err(changed_meanwhile());
        }
        let now = read(&mut tx, before.id).await.map_err(map_sqlx)?;
        let now = now.ok_or_else(changed_meanwhile)?;
        let changed = changes(before, new);
        if !changed.is_empty() {
            record(&mut tx, &now, "changed", Some(actor), &changed)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        Ok(now)
    }

    async fn advance(
        &self,
        before: &WarmupSchedule,
        step: &WarmupStep,
        actor: Option<&str>,
    ) -> DomainResult<Option<DateTime<Utc>>> {
        let next = &step.next;
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let revision = sqlx::query_scalar(
            "UPDATE warmup_schedules SET status = $4, stage = $5, stage_since = $6,
                 pause_reason = $7, paused_by_iris = $8, signals_since = $9, good_since = $10, ip = $12,
                 updated_at = clock_timestamp()
             WHERE id = $1 AND status = $2 AND stage = $3 AND updated_at = $11
                 AND vmta_id IS NOT DISTINCT FROM $13 RETURNING updated_at",
        )
        .bind(before.id)
        .bind(before.status.as_str())
        .bind(before.stage)
        .bind(next.status.as_str())
        .bind(next.stage)
        .bind(next.stage_since)
        .bind(&next.pause_reason)
        .bind(next.paused_by_iris)
        .bind(next.signals_since)
        .bind(next.good_since)
        .bind(before.updated_at)
        .bind(&next.warmed_ip)
        .bind(before.vmta_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let Some(revision) = revision else {
            // Dropping it would keep its locks until the connection is used again.
            tx.rollback().await.map_err(map_sqlx)?;
            return Ok(None);
        };
        if let Some((kind, detail)) = &step.event {
            record(&mut tx, next, kind, actor, detail)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        Ok(Some(revision))
    }

    async fn delete(
        &self,
        id: Uuid,
        revision: Option<DateTime<Utc>>,
        vmta_id: Option<Uuid>,
    ) -> DomainResult<()> {
        let done = sqlx::query(
            "DELETE FROM warmup_schedules WHERE id = $1 AND ($2::timestamptz IS NULL
             OR (updated_at = $2 AND vmta_id IS NOT DISTINCT FROM $3))",
        )
        .bind(id)
        .bind(revision)
        .bind(vmta_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Err(if revision.is_some() {
                changed_meanwhile()
            } else {
                DomainError::not_found("there is no such warm-up")
            });
        }
        Ok(())
    }

    async fn events(&self, id: Uuid, limit: i64) -> DomainResult<Vec<WarmupEvent>> {
        let rows = sqlx::query(
            "SELECT * FROM warmup_events WHERE schedule_id = $1 ORDER BY id DESC LIMIT $2",
        )
        .bind(id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| WarmupEvent {
                at: r.get("at"),
                kind: r.get("kind"),
                stage: r.get("stage"),
                daily_limit: r.get("daily_limit"),
                actor: r.get("actor"),
                detail: r.get("detail"),
            })
            .collect())
    }
}
