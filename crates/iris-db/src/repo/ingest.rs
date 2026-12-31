//! Stores an event and its suppression in one transaction, once per event (spec
//! 009 D1/D5). The inserts lock the event id, see `mail_record_is_new` in
//! migration 0023.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::repo::{IngestEffect, IngestOutcome, IngestRepository, NewDsn, NewMailRecord};
use iris_core::DomainResult;
use iris_redis::SuppressionCache;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::cause_effect::count_failure;
use super::mail::insert_mail;
use super::map_sqlx;
use super::messages::insert_event;
use super::suppression::store;
use super::suppression_sync::sync_now;

#[derive(Debug, Clone)]
pub struct PgIngestRepository {
    pool: PgPool,
    cache: Option<SuppressionCache>,
}

impl PgIngestRepository {
    #[must_use]
    pub fn new(pool: PgPool, cache: Option<SuppressionCache>) -> Self {
        Self { pool, cache }
    }

    /// Add what a newly stored event means for its recipient, and commit.
    async fn finish(
        &self,
        mut tx: Transaction<'_, Postgres>,
        inserted: bool,
        occurred_at: DateTime<Utc>,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        // A policy on watch leaves the judgement of before in force.
        let (count, effect) = match effect {
            IngestEffect::Cause { count, legacy } => (Some(count), *legacy),
            other => (None, other),
        };
        let entry = match effect {
            _ if !inserted => None,
            IngestEffect::Suppress(new) => Some(store(&mut tx, &new).await?),
            IngestEffect::SoftBounce {
                threshold,
                suppression,
            } => {
                if count_soft_bounce(&mut tx, &suppression.address, occurred_at, threshold).await? {
                    Some(store(&mut tx, &suppression).await?)
                } else {
                    None
                }
            }
            IngestEffect::RuleBounce {
                rule_id,
                threshold,
                suppression,
            } => {
                let address = &suppression.address;
                if count_rule_bounce(&mut tx, rule_id, address, occurred_at, threshold).await? {
                    Some(store(&mut tx, &suppression).await?)
                } else {
                    None
                }
            }
            // Unwrapped above; a policy has no second one inside.
            IngestEffect::None | IngestEffect::Delivered { .. } | IngestEffect::Cause { .. } => {
                None
            }
        };
        let by_cause = match &count {
            Some(count) if inserted => count_failure(&mut tx, count, occurred_at).await?,
            _ => None,
        };
        tx.commit().await.map_err(map_sqlx)?;
        for entry in entry.iter().chain(&by_cause) {
            sync_now(&self.pool, self.cache.as_ref(), &entry.address).await;
        }
        Ok(IngestOutcome {
            inserted,
            suppressed: entry.is_some() || by_cause.is_some(),
        })
    }
}

/// Count one soft bounce. True when that reaches the threshold; the count then
/// starts over. Soft bounces older than 30 days are forgotten.
async fn count_soft_bounce(
    conn: &mut PgConnection,
    address: &str,
    occurred_at: DateTime<Utc>,
    threshold: u32,
) -> DomainResult<bool> {
    let count: i32 = sqlx::query_scalar(
        "INSERT INTO soft_bounce_counters AS c (address, last_at) VALUES (lower($1), $2)
         ON CONFLICT (address) DO UPDATE SET last_at = greatest(c.last_at, EXCLUDED.last_at),
             count = CASE WHEN c.last_at < EXCLUDED.last_at - interval '30 days' THEN 1
                          ELSE c.count + 1 END
         RETURNING count",
    )
    .bind(address)
    .bind(occurred_at)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    let reached = u32::try_from(count).is_ok_and(|c| c >= threshold);
    if reached {
        sqlx::query("DELETE FROM soft_bounce_counters WHERE address = lower($1)")
            .bind(address)
            .execute(conn)
            .await
            .map_err(map_sqlx)?;
    }
    Ok(reached)
}

/// Like [`count_soft_bounce`], for the failures that matched a rule. A rule deleted
/// meanwhile counts nothing.
async fn count_rule_bounce(
    conn: &mut PgConnection,
    rule_id: Uuid,
    address: &str,
    occurred_at: DateTime<Utc>,
    threshold: u32,
) -> DomainResult<bool> {
    let count: Option<i32> = sqlx::query_scalar(
        "INSERT INTO bounce_rule_counters AS c (rule_id, address, last_at)
         SELECT id, lower($2), $3 FROM bounce_rules WHERE id = $1
         ON CONFLICT (rule_id, address) DO UPDATE SET
             last_at = greatest(c.last_at, EXCLUDED.last_at),
             count = CASE WHEN c.last_at < EXCLUDED.last_at - interval '30 days' THEN 1
                          ELSE c.count + 1 END
         RETURNING count",
    )
    .bind(rule_id)
    .bind(address)
    .bind(occurred_at)
    .fetch_optional(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    let reached = count.is_some_and(|c| u32::try_from(c).is_ok_and(|c| c >= threshold));
    if reached {
        sqlx::query("DELETE FROM bounce_rule_counters WHERE rule_id = $1 AND address = lower($2)")
            .bind(rule_id)
            .bind(address)
            .execute(conn)
            .await
            .map_err(map_sqlx)?;
    }
    Ok(reached)
}

async fn insert_dsn<'e>(db: impl sqlx::PgExecutor<'e>, dsn: &NewDsn) -> DomainResult<bool> {
    let done = sqlx::query(
        "INSERT INTO dsn_messages (stream_id, verp, recipient, classification, diagnostic, raw, message_id)
         SELECT $1,$2,$3,$4,$5,$5,$6
         WHERE dsn_message_is_new($1)",
    )
    .bind(&dsn.stream_id)
    .bind(&dsn.verp)
    .bind(&dsn.recipient)
    .bind(&dsn.classification)
    .bind(&dsn.raw)
    .bind(&dsn.message_id)
    .execute(db)
    .await
    .map_err(map_sqlx)?;
    Ok(done.rows_affected() > 0)
}

/// Whether the effect needs a transaction of its own statements.
fn is_single_statement(effect: &IngestEffect) -> bool {
    matches!(effect, IngestEffect::None | IngestEffect::Delivered { .. })
}

#[async_trait]
impl IngestRepository for PgIngestRepository {
    async fn ingest_mail(
        &self,
        record: NewMailRecord,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        if is_single_statement(&effect) {
            let delivered = match &effect {
                IngestEffect::Delivered { address } => Some(address.as_str()),
                _ => None,
            };
            let inserted = insert_mail(&self.pool, &record, delivered).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        }
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted = insert_mail(&mut *tx, &record, None).await?;
        self.finish(tx, inserted, record.occurred_at, effect).await
    }

    async fn ingest_event(&self, record: NewMailRecord, key: &str) -> DomainResult<bool> {
        insert_event(&self.pool, &record, key).await
    }

    async fn ingest_attempt(
        &self,
        record: NewMailRecord,
        key: &str,
        effect: IngestEffect,
    ) -> DomainResult<IngestOutcome> {
        if matches!(effect, IngestEffect::None) {
            let inserted = insert_event(&self.pool, &record, key).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        }
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted = insert_event(&mut *tx, &record, key).await?;
        self.finish(tx, inserted, record.occurred_at, effect).await
    }

    async fn ingest_dsn(&self, dsn: NewDsn, effect: IngestEffect) -> DomainResult<IngestOutcome> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted = insert_dsn(&mut *tx, &dsn).await?;
        self.finish(tx, inserted, Utc::now(), effect).await
    }

    async fn message_recipient(&self, message_id: &str) -> DomainResult<Option<String>> {
        sqlx::query_scalar(
            "SELECT recipient FROM mail_records
             WHERE kumo_id = $1 AND recipient IS NOT NULL
             ORDER BY occurred_at LIMIT 1",
        )
        .bind(message_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)
    }
}
