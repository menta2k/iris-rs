//! Search and timeline of single messages (spec 012). Results are in `mail_records`,
//! everything else that happened in `mail_events`.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iris_core::investigation::{FactRow, Known};
use iris_core::message_event::{
    is_final, message_created_at, EntryKind, FilterValues, MessageEntry, MessagePage, MessageQuery,
    MessageRepository, MessageSummary, MessageTimeline, StorageEstimate, MAX_SEARCH_RESULTS,
    STATUS_QUEUED,
};
use iris_core::{DomainResult, NewMailRecord};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, QueryBuilder, Row};

use super::map_sqlx;

/// Matches that a search looks at in each table, newest first. Limits the work for a
/// sender of millions of messages.
const MAX_MATCHES: i64 = 10_000;
/// How long after its reception something can still happen to a message.
const LIFETIME_DAYS: i64 = 60;

#[derive(Debug, Clone)]
pub struct PgMessageRepository {
    pool: PgPool,
}

impl PgMessageRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Store an event unless it is known. The time is part of the record, so the same
/// event always meets the unique index.
pub(super) async fn insert_event<'e>(
    db: impl sqlx::PgExecutor<'e>,
    rec: &NewMailRecord,
    key: &str,
) -> DomainResult<bool> {
    let done = sqlx::query(
        "INSERT INTO mail_events
            (occurred_at, event_key, kumo_id, type, sender, recipient, domain, egress_source,
             peer, response, queue, node, attempt, size_bytes, provider,
             routing_rule, cause, submitted_via, submitted_by, client_address, submitted_at,
             vmta_group, source_address, dkim_identity, response_code, return_address,
             config_version)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,
                 $18,$19,$20,$21,$22,$23,$24,$25,$26,
                 (SELECT max(version) FROM config_versions WHERE created_at <= $21))
         ON CONFLICT (event_key, occurred_at) DO NOTHING",
    )
    .bind(rec.occurred_at)
    .bind(key)
    .bind(&rec.kumo_id)
    .bind(&rec.kind)
    .bind(&rec.sender)
    .bind(&rec.recipient)
    .bind(&rec.domain)
    .bind(&rec.egress_source)
    .bind(&rec.peer)
    .bind(&rec.response)
    .bind(&rec.queue)
    .bind(&rec.node)
    .bind(rec.attempt.unwrap_or(0))
    .bind(rec.size_bytes)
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
    .execute(db)
    .await
    .map_err(map_sqlx)?;
    Ok(done.rows_affected() > 0)
}

/// `SELECT` of the newest matches in one table.
fn push_matches(sql: &mut QueryBuilder<'_, Postgres>, table: &'static str, q: &MessageQuery) {
    sql.push("(SELECT kumo_id, occurred_at FROM ")
        .push(table)
        .push(" WHERE occurred_at >= ")
        .push_bind(q.from)
        .push(" AND occurred_at < ")
        .push_bind(q.to);
    if let Some(recipient) = &q.recipient {
        sql.push(" AND lower(recipient) = lower(")
            .push_bind(recipient.clone())
            .push(")");
    }
    if let Some(sender) = &q.sender {
        sql.push(" AND lower(sender) = lower(")
            .push_bind(sender.clone())
            .push(")");
    }
    if let Some(id) = &q.message_id {
        sql.push(" AND kumo_id = ").push_bind(id.clone());
    }
    super::message_facts::push_filters(sql, table, &q.filters);
    sql.push(" ORDER BY occurred_at DESC LIMIT ")
        .push_bind(MAX_MATCHES)
        .push(")");
}

/// One row of either table.
struct Recorded {
    message_id: String,
    sender: Option<String>,
    recipient: Option<String>,
    domain: Option<String>,
    routing_rule: Option<String>,
    entry: MessageEntry,
}

fn recorded(r: &PgRow) -> Recorded {
    let record_type: String = r.get("type");
    let attempted = matches!(
        record_type.as_str(),
        "TransientFailure" | "Delivery" | "Bounce"
    );
    let attempt: Option<i32> = r.get("attempt");
    Recorded {
        message_id: r.get("kumo_id"),
        sender: r.get("sender"),
        recipient: r.get("recipient"),
        domain: r.get("domain"),
        routing_rule: r.get("routing_rule"),
        entry: MessageEntry {
            at: r.get("occurred_at"),
            kind: EntryKind::of(&record_type),
            record_type,
            // KumoMTA counts the attempts before this one.
            attempt: attempt.filter(|_| attempted).map(|n| n.saturating_add(1)),
            response: r.get("response"),
            egress_source: r.get("egress_source"),
            peer: r.get("peer"),
            node: r.get("node"),
            cause: r.get("cause"),
        },
    }
}

/// What is known about a message, from its rows in order of time.
fn summary(message_id: &str, rows: &[&Recorded]) -> Option<MessageSummary> {
    let last = rows.last()?;
    let first_of =
        |field: fn(&Recorded) -> &Option<String>| rows.iter().find_map(|r| field(r).clone());
    let last_of = |field: fn(&MessageEntry) -> &Option<String>| {
        rows.iter().rev().find_map(|r| field(&r.entry).clone())
    };
    let result = rows.iter().find(|r| is_final(&r.entry.record_type));
    Some(MessageSummary {
        message_id: message_id.into(),
        sender: first_of(|r| &r.sender),
        recipient: first_of(|r| &r.recipient),
        domain: first_of(|r| &r.domain),
        status: result.map_or(STATUS_QUEUED.into(), |r| r.entry.record_type.clone()),
        last_event_at: last.entry.at,
        attempts: rows.iter().filter_map(|r| r.entry.attempt).max(),
        response: result
            .and_then(|r| r.entry.response.clone())
            .or_else(|| last_of(|e| &e.response)),
        egress_source: last_of(|e| &e.egress_source),
        routing_rule: first_of(|r| &r.routing_rule),
    })
}

impl PgMessageRepository {
    /// All rows of these messages between two times, in order.
    async fn rows_of(
        &self,
        ids: &[String],
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> DomainResult<Vec<Recorded>> {
        const COLUMNS: &str = "occurred_at, kumo_id, type, sender, recipient, domain, attempt,
             response, egress_source, peer, node, routing_rule, cause";
        let rows = sqlx::query(&format!(
            "SELECT {COLUMNS}, 0 AS final FROM mail_events
             WHERE kumo_id = ANY($1) AND occurred_at BETWEEN $2 AND $3
             UNION ALL
             SELECT {COLUMNS}, 1 AS final FROM mail_records
             WHERE kumo_id = ANY($1) AND occurred_at BETWEEN $2 AND $3
             ORDER BY occurred_at, final"
        ))
        .bind(ids)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(recorded).collect())
    }

    /// Bounce messages and complaints that name this message.
    async fn returned(&self, message_id: &str) -> DomainResult<Vec<MessageEntry>> {
        let rows = sqlx::query(
            "SELECT occurred_at, 'bounce_message' AS kind, coalesce(classification, '') AS type,
                    left(raw, 100000) AS response
             FROM dsn_messages WHERE message_id = $1
             UNION ALL
             SELECT occurred_at, 'complaint', coalesce(feedback_type, ''), NULL
             FROM feedback_reports WHERE message_id = $1",
        )
        .bind(message_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| MessageEntry {
                at: r.get("occurred_at"),
                kind: if r.get::<String, _>("kind") == "complaint" {
                    EntryKind::Complaint
                } else {
                    EntryKind::BounceMessage
                },
                record_type: r.get("type"),
                attempt: None,
                response: r
                    .get::<Option<String>, _>("response")
                    .map(|raw| iris_core::dsn_failure_text(&raw))
                    .filter(|text| !text.is_empty()),
                egress_source: None,
                peer: None,
                node: None,
                cause: None,
            })
            .collect())
    }
}

/// When things can have happened to a message.
fn lifetime(message_id: &str) -> (DateTime<Utc>, DateTime<Utc>) {
    message_created_at(message_id).map_or(
        (DateTime::UNIX_EPOCH, Utc::now() + Duration::days(1)),
        |at| (at - Duration::days(1), at + Duration::days(LIFETIME_DAYS)),
    )
}

#[async_trait]
impl MessageRepository for PgMessageRepository {
    async fn search(&self, q: &MessageQuery) -> DomainResult<MessagePage> {
        let mut sql = QueryBuilder::new("WITH results AS ");
        push_matches(&mut sql, "mail_records", q);
        sql.push(", events AS ");
        push_matches(&mut sql, "mail_events", q);
        sql.push(
            " SELECT kumo_id, max(occurred_at) AS last_at,
                     greatest((SELECT count(*) FROM results), (SELECT count(*) FROM events)) AS n
              FROM (SELECT * FROM results UNION ALL SELECT * FROM events) found
              GROUP BY kumo_id ORDER BY last_at DESC, kumo_id LIMIT ",
        );
        sql.push_bind(i64::from(q.page_size) + 1)
            .push(" OFFSET ")
            .push_bind(i64::from(q.page - 1) * i64::from(q.page_size));
        let found = sql.build().fetch_all(&self.pool).await.map_err(map_sqlx)?;

        let ids: Vec<String> = found
            .iter()
            .take(q.page_size as usize)
            .map(|r| r.get("kumo_id"))
            .collect();
        let seen = found.iter().map(|r| r.get::<DateTime<Utc>, _>("last_at"));
        let (Some(first), Some(last)) = (seen.clone().min(), seen.max()) else {
            return Ok(MessagePage {
                items: vec![],
                has_more: false,
                truncated: false,
            });
        };
        // Something outside the searched time can be the result.
        let margin = Duration::days(LIFETIME_DAYS);
        let rows = self.rows_of(&ids, first - margin, last + margin).await?;
        let mut by_id: HashMap<&str, Vec<&Recorded>> = HashMap::new();
        for row in &rows {
            by_id.entry(&row.message_id).or_default().push(row);
        }
        let more = found.len() > ids.len();
        // The next page would be refused.
        let last_page = (q.page + 1).saturating_mul(q.page_size) > MAX_SEARCH_RESULTS;
        Ok(MessagePage {
            items: ids
                .iter()
                .filter_map(|id| summary(id, by_id.get(id.as_str())?))
                .collect(),
            has_more: more && !last_page,
            truncated: more && last_page
                || found
                    .first()
                    .is_some_and(|r| r.get::<i64, _>("n") >= MAX_MATCHES),
        })
    }

    async fn timeline(&self, message_id: &str) -> DomainResult<Option<MessageTimeline>> {
        let (from, to) = lifetime(message_id);
        let ids = [message_id.to_string()];
        let (rows, returned) =
            tokio::try_join!(self.rows_of(&ids, from, to), self.returned(message_id))?;
        let Some(message) = summary(message_id, &rows.iter().collect::<Vec<_>>()) else {
            return Ok(None);
        };
        let mut events: Vec<MessageEntry> =
            rows.into_iter().map(|r| r.entry).chain(returned).collect();
        events.sort_by_key(|e| e.at);
        Ok(Some(MessageTimeline { message, events }))
    }

    async fn fact_rows(&self, message_id: &str) -> DomainResult<Vec<FactRow>> {
        let (from, to) = lifetime(message_id);
        super::message_facts::fact_rows(&self.pool, message_id, from, to).await
    }

    async fn known(&self) -> DomainResult<Known> {
        super::message_facts::known(&self.pool).await
    }

    async fn filter_values(&self) -> DomainResult<FilterValues> {
        super::message_facts::filter_values(&self.pool).await
    }

    async fn storage_estimate(&self) -> DomainResult<StorageEstimate> {
        let row = sqlx::query(
            "SELECT (SELECT (count(*) / greatest(1, least(7,
                        extract(epoch FROM now() - min(occurred_at)) / 86400)))::bigint
                     FROM mail_records WHERE occurred_at > now() - interval '7 days') AS per_day,
                    (SELECT drop_after_days FROM retention_policies
                     WHERE table_name = 'mail_events' AND drop_after_days > 0
                       AND EXISTS (SELECT 1 FROM retention_state
                                   WHERE confirmed_at IS NOT NULL)) AS days,
                    hypertable_size('mail_events') AS size",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(StorageEstimate::new(
            row.get::<Option<i64>, _>("per_day").unwrap_or(0),
            row.get("days"),
            row.get::<Option<i64>, _>("size").unwrap_or(0),
        ))
    }
}
