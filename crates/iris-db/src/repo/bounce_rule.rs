//! The operator's own bounce rules (spec 018).

use async_trait::async_trait;
use iris_core::bounce_rule::{BounceRuleSettings, RuleAction, MAX_BOUNCE_RULES};
use iris_core::{BounceRule, BounceRuleRepository, DomainError, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgBounceRuleRepository {
    pool: PgPool,
}

impl PgBounceRuleRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Numbers can only be given by one at a time. Reading stays possible.
    async fn begin(&self) -> DomainResult<Transaction<'_, Postgres>> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query("LOCK TABLE bounce_rules IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        Ok(tx)
    }
}

fn rule(r: &PgRow) -> BounceRule {
    let number = |column| {
        r.get::<Option<i32>, _>(column)
            .and_then(|n| u32::try_from(n).ok())
    };
    BounceRule {
        id: r.get("id"),
        position: r.get("position"),
        settings: BounceRuleSettings {
            pattern: r.get("pattern"),
            note: r.get("classification"),
            // The database allows no other.
            action: match r.get("action") {
                "suppress" => RuleAction::Suppress,
                "soft" => RuleAction::Soft,
                "assign" => RuleAction::Assign,
                _ => RuleAction::Ignore,
            },
            min_attempts: number("min_attempts").unwrap_or(1),
            suppress_ttl: number("suppress_ttl"),
            enabled: r.get("enabled"),
            cause: r
                .get::<Option<&str>, _>("cause")
                .and_then(iris_core::cause::Cause::parse),
        },
    }
}

/// Give the table free at once; dropping the transaction does so only some time later.
async fn refuse<T>(tx: Transaction<'_, Postgres>, error: DomainError) -> DomainResult<T> {
    tx.rollback().await.map_err(map_sqlx)?;
    Err(error)
}

fn not_found() -> DomainError {
    DomainError::not_found("bounce rule not found")
}

fn changed() -> DomainError {
    DomainError::conflict("the rules have changed meanwhile; load them again")
}

#[async_trait]
impl BounceRuleRepository for PgBounceRuleRepository {
    async fn list(&self) -> DomainResult<Vec<BounceRule>> {
        let rows = sqlx::query("SELECT * FROM bounce_rules ORDER BY position")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(rule).collect())
    }

    async fn create(&self, new: BounceRuleSettings) -> DomainResult<BounceRule> {
        let mut tx = self.begin().await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM bounce_rules")
            .fetch_one(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        if count >= MAX_BOUNCE_RULES as i64 {
            let text = format!("there can be up to {MAX_BOUNCE_RULES} rules");
            return refuse(tx, DomainError::validation(text)).await;
        }
        let row = sqlx::query(
            "INSERT INTO bounce_rules
                 (pattern, classification, action, min_attempts, suppress_ttl, enabled, cause,
                  position)
             SELECT $1, $2, $3, $4, $5, $6, $7, coalesce(max(position), 0) + 1 FROM bounce_rules
             RETURNING *",
        )
        .bind(&new.pattern)
        .bind(&new.note)
        .bind(new.action.as_str())
        .bind(i64::from(new.min_attempts) as i32)
        .bind(new.suppress_ttl.map(|t| i64::from(t) as i32))
        .bind(new.enabled)
        .bind(new.cause.map(iris_core::cause::Cause::as_str))
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(rule(&row))
    }

    async fn update(
        &self,
        id: Uuid,
        old: &BounceRuleSettings,
        new: BounceRuleSettings,
    ) -> DomainResult<BounceRule> {
        let mut tx = self.begin().await?;
        let row = sqlx::query("SELECT * FROM bounce_rules WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        match row {
            None => return refuse(tx, not_found()).await,
            Some(row) if rule(&row).settings != *old => return refuse(tx, changed()).await,
            Some(_) => {}
        }
        sqlx::query(
            "DELETE FROM bounce_rule_counters c USING bounce_rules r
             WHERE r.id = $1 AND c.rule_id = r.id AND (r.pattern <> $2 OR r.action <> $3)",
        )
        .bind(id)
        .bind(&new.pattern)
        .bind(new.action.as_str())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let row = sqlx::query(
            "UPDATE bounce_rules SET pattern = $2, classification = $3, action = $4,
                 min_attempts = $5, suppress_ttl = $6, enabled = $7, cause = $8,
                 updated_at = now()
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .bind(&new.pattern)
        .bind(&new.note)
        .bind(new.action.as_str())
        .bind(i64::from(new.min_attempts) as i32)
        .bind(new.suppress_ttl.map(|t| i64::from(t) as i32))
        .bind(new.enabled)
        .bind(new.cause.map(iris_core::cause::Cause::as_str))
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(rule(&row))
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let mut tx = self.begin().await?;
        let position: Option<i32> =
            sqlx::query_scalar("DELETE FROM bounce_rules WHERE id = $1 RETURNING position")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        let Some(position) = position else {
            return refuse(tx, not_found()).await;
        };
        sqlx::query("UPDATE bounce_rules SET position = position - 1 WHERE position > $1")
            .bind(position)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn reorder(&self, ids: &[Uuid]) -> DomainResult<()> {
        let mut tx = self.begin().await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM bounce_rules")
            .fetch_one(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        // An id given twice updates its rule once.
        let moved = sqlx::query(
            "UPDATE bounce_rules r SET position = n.position
             FROM unnest($1::uuid[]) WITH ORDINALITY AS n(id, position) WHERE n.id = r.id",
        )
        .bind(ids)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?
        .rows_affected();
        if moved != ids.len() as u64 || i64::try_from(moved) != Ok(count) {
            return refuse(tx, changed()).await;
        }
        tx.commit().await.map_err(map_sqlx)
    }
}
