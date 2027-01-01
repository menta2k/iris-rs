//! `mail_records` persistence (US3): idempotent insert (dedupe on `kumo_id`),
//! filtered + paginated listing, detail, and next-attempt lookup.

use async_trait::async_trait;
use iris_core::entity::MailRecord;
use iris_core::model::{Page, Search};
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
        routing_rule: r.get("routing_rule"),
        cause: r.get("cause"),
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
             size_bytes, attempt, peer, queue, node, provider, routing_rule, cause,
             submitted_via, submitted_by, client_address, submitted_at, vmta_group,
             source_address, dkim_identity, response_code, return_address, config_version)
         SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$16,$17,$18,$19,$20,$21,$22,
                $23,$24,$25,$26,$27,$28,$29,$30,$31,
                (SELECT max(version) FROM config_versions WHERE created_at <= $26)
         WHERE mail_record_is_new($2, $1)
         RETURNING 1),
         cleared AS (
         DELETE FROM soft_bounce_counters
         WHERE address = lower($15) AND last_at <= $1 AND EXISTS (SELECT 1 FROM added)),
         cleared_rules AS (
         DELETE FROM bounce_rule_counters
         WHERE address = lower($15) AND last_at <= $1 AND EXISTS (SELECT 1 FROM added)),
         cleared_causes AS (
         DELETE FROM cause_failures
         WHERE target IN (lower($15), '@' || split_part(lower($15), '@', 2)) AND at <= $1
           AND EXISTS (SELECT 1 FROM added))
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
    .bind(&rec.routing_rule)
    .bind(&rec.cause)
    .bind(&rec.facts.submitted_via)
    .bind(&rec.facts.submitted_by)
    .bind(&rec.facts.client_address)
    .bind(rec.facts.submitted_at)
    .bind(&rec.facts.vmta_group)
    .bind(&rec.facts.source_address)
    .bind(&rec.facts.dkim_identity)
    .bind(rec.facts.response_code)
    .bind(&rec.facts.return_address)
    .fetch_one(db)
    .await
    .map_err(map_sqlx)?;
    Ok(inserted)
}

#[async_trait]
impl MailRecordRepository for PgMailRepository {
    async fn bounce_sample(
        &self,
        since: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT response FROM mail_records
             WHERE type = 'Bounce' AND occurred_at >= $1 AND occurred_at <= now()
                AND response IS NOT NULL AND btrim(response) <> ''
             ORDER BY occurred_at DESC, id LIMIT 100",
        )
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn insert(&self, rec: NewMailRecord) -> DomainResult<bool> {
        insert_mail(&self.pool, &rec, None).await
    }

    async fn search(
        &self,
        filter: MailRecordFilter,
        search: Search,
    ) -> DomainResult<Page<MailRecord>> {
        let p = search.page();
        let (total, rows) = super::mail_list::rows(&self.pool, &filter, &search).await?;
        Ok(Page {
            items: rows.iter().map(row_to_record).collect(),
            total,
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
