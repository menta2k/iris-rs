//! `mail_records` persistence (US3): idempotent insert (dedupe on `kumo_id`),
//! filtered + paginated listing, detail, and next-attempt lookup.

use async_trait::async_trait;
use iris_core::entity::MailRecord;
use iris_core::model::{Page, Pagination};
use iris_core::repo::{MailRecordFilter, MailRecordRepository, NewMailRecord};
use iris_core::{DomainError, DomainResult};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgMailRepository {
    pool: PgPool,
}

impl PgMailRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn row_to_record(r: &sqlx::postgres::PgRow) -> MailRecord {
    MailRecord {
        id: r.get("id"),
        kumo_id: r.get("kumo_id"),
        kind: r.get("type"),
        recipient: r.get("recipient"),
        sender: r.get("sender"),
        from_header: r.get("from_header"),
        domain: r.get("domain"),
        mailclass: r.get("mailclass"),
        classification: r.get("classification"),
        egress_source: r.get("egress_source"),
        diagnostic: r.get("diagnostic"),
        response: r.get("response"),
        next_attempt: r.get("next_attempt"),
        occurred_at: r.get("occurred_at"),
        size_bytes: r.get("size_bytes"),
    }
}

/// Insert unless a record with the same `kumo_id` exists, also when two nodes do
/// it at the same time. A new record also clears the earlier soft bounces of `delivered`;
/// one statement, because this is the path of almost every event.
pub(super) async fn insert_mail<'e>(
    db: impl sqlx::PgExecutor<'e>,
    rec: &NewMailRecord,
    delivered: Option<&str>,
) -> DomainResult<bool> {
    // Dedup on kumo_id across the window (not just an exact-timestamp match),
    // so a redelivered record never creates a second row.
    let inserted: bool = sqlx::query_scalar(
        "WITH added AS (
         INSERT INTO mail_records
            (occurred_at, kumo_id, type, recipient, sender, from_header, domain,
             mailclass, classification, egress_source, diagnostic, response, next_attempt,
             size_bytes, attempt, peer, queue, node, provider)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$16,$17,$18,$19,$20
         WHERE mail_record_is_new($2, $1)
         RETURNING 1),
         cleared AS (
         DELETE FROM soft_bounce_counters
         WHERE address = lower($15) AND last_at <= $1 AND EXISTS (SELECT 1 FROM added)),
         cleared_rules AS (
         DELETE FROM bounce_rule_counters
         WHERE address = lower($15) AND last_at <= $1 AND EXISTS (SELECT 1 FROM added))
         SELECT EXISTS (SELECT 1 FROM added)",
    )
    .bind(rec.occurred_at)
    .bind(&rec.kumo_id)
    .bind(&rec.kind)
    .bind(&rec.recipient)
    .bind(&rec.sender)
    .bind(&rec.from_header)
    .bind(&rec.domain)
    .bind(&rec.mailclass)
    .bind(&rec.classification)
    .bind(&rec.egress_source)
    .bind(&rec.diagnostic)
    .bind(&rec.response)
    .bind(rec.next_attempt)
    .bind(rec.size_bytes)
    .bind(delivered)
    .bind(rec.attempt)
    .bind(&rec.peer)
    .bind(&rec.queue)
    .bind(&rec.node)
    .bind(&rec.provider)
    .fetch_one(db)
    .await
    .map_err(map_sqlx)?;
    Ok(inserted)
}

#[async_trait]
impl MailRecordRepository for PgMailRepository {
    async fn insert(&self, rec: NewMailRecord) -> DomainResult<bool> {
        insert_mail(&self.pool, &rec, None).await
    }

    async fn list(
        &self,
        filter: MailRecordFilter,
        page: Pagination,
    ) -> DomainResult<Page<MailRecord>> {
        let p = page.clamped();
        // Null-coalesced filter binds keep the query static and injection-safe.
        const WHERE: &str = "WHERE ($1::text IS NULL OR type = $1)
             AND ($2::text IS NULL OR domain = $2)
             AND ($3::text IS NULL OR recipient = $3)
             AND ($4::text IS NULL OR classification = $4)";

        let total: i64 = sqlx::query(&format!("SELECT count(*) AS n FROM mail_records {WHERE}"))
            .bind(&filter.kind)
            .bind(&filter.domain)
            .bind(&filter.recipient)
            .bind(&filter.classification)
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");

        let rows = sqlx::query(&format!(
            "SELECT * FROM mail_records {WHERE} ORDER BY occurred_at DESC LIMIT $5 OFFSET $6"
        ))
        .bind(&filter.kind)
        .bind(&filter.domain)
        .bind(&filter.recipient)
        .bind(&filter.classification)
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(Page {
            items: rows.iter().map(row_to_record).collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }

    async fn get(&self, id: Uuid) -> DomainResult<MailRecord> {
        let r = sqlx::query("SELECT * FROM mail_records WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("mail record not found"))?;
        Ok(row_to_record(&r))
    }

    async fn next_attempt(&self, id: Uuid) -> DomainResult<Option<chrono::DateTime<chrono::Utc>>> {
        let r = sqlx::query("SELECT next_attempt FROM mail_records WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("mail record not found"))?;
        Ok(r.get("next_attempt"))
    }
}
