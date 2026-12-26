//! Stores an event and its suppression in one transaction, once per event (spec
//! 009 D1/D5). The inserts lock the event id, see `mail_record_is_new` in
//! migration 0023.

use async_trait::async_trait;
use iris_core::repo::{IngestOutcome, IngestRepository, NewDsn, NewMailRecord, NewSuppression};
use iris_core::DomainResult;
use iris_redis::SuppressionCache;
use sqlx::{PgPool, Postgres, Transaction};

use super::mail::insert_mail;
use super::map_sqlx;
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

    /// Add the suppression of a newly stored event and commit.
    async fn finish(
        &self,
        mut tx: Transaction<'_, Postgres>,
        inserted: bool,
        suppression: &NewSuppression,
    ) -> DomainResult<IngestOutcome> {
        let entry = if inserted {
            Some(store(&mut tx, suppression).await?)
        } else {
            None
        };
        tx.commit().await.map_err(map_sqlx)?;
        if let Some(entry) = &entry {
            sync_now(&self.pool, self.cache.as_ref(), &entry.address).await;
        }
        Ok(IngestOutcome {
            inserted,
            suppressed: entry.is_some(),
        })
    }
}

async fn insert_dsn<'e>(db: impl sqlx::PgExecutor<'e>, dsn: &NewDsn) -> DomainResult<bool> {
    let done = sqlx::query(
        "INSERT INTO dsn_messages (stream_id, verp, recipient, classification, diagnostic, raw)
         SELECT $1,$2,$3,$4,$5,$5
         WHERE dsn_message_is_new($1)",
    )
    .bind(&dsn.stream_id)
    .bind(&dsn.verp)
    .bind(&dsn.recipient)
    .bind(&dsn.classification)
    .bind(&dsn.raw)
    .execute(db)
    .await
    .map_err(map_sqlx)?;
    Ok(done.rows_affected() > 0)
}

#[async_trait]
impl IngestRepository for PgIngestRepository {
    async fn ingest_mail(
        &self,
        record: NewMailRecord,
        suppression: Option<NewSuppression>,
    ) -> DomainResult<IngestOutcome> {
        // Most events suppress nobody and need only one statement.
        let Some(suppression) = suppression else {
            let inserted = insert_mail(&self.pool, &record).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        };
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted = insert_mail(&mut *tx, &record).await?;
        self.finish(tx, inserted, &suppression).await
    }

    async fn ingest_dsn(
        &self,
        dsn: NewDsn,
        suppression: Option<NewSuppression>,
    ) -> DomainResult<IngestOutcome> {
        let Some(suppression) = suppression else {
            let inserted = insert_dsn(&self.pool, &dsn).await?;
            return Ok(IngestOutcome {
                inserted,
                suppressed: false,
            });
        };
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let inserted = insert_dsn(&mut *tx, &dsn).await?;
        self.finish(tx, inserted, &suppression).await
    }
}
