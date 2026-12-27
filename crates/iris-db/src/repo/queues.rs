//! Queues of all nodes, and what operators want of them (spec 014).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::analytics::normalize_response;
use iris_core::queue::{
    CommandResult, NewSuspension, NodeQueue, NodeQueueRepository, QueueCommand, QueueCommandKind,
    QueueError, QueueFilter, QueueList, QueueNode, QueueOnNode, QueueRepository, QueueRow,
    SuspensionInfo, WantedSuspension, COMMAND_TTL_SECS, STALE_AFTER_SECS,
};
use iris_core::{DomainError, DomainResult};
use serde::Deserialize;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

const HISTORY_EVERY_MINUTES: i32 = 5;
const HISTORY_HOURS: i32 = 24;
const COMMANDS_KEPT_DAYS: i32 = 7;
/// A node that is gone for so long is forgotten.
const NODE_KEPT_DAYS: i32 = 7;
/// Failed attempts that answers are taken from.
const ERROR_SAMPLE: i64 = 1_000;
const ERRORS: usize = 5;
const MAX_RESULT_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct PgQueueRepository {
    pool: PgPool,
}

impl PgQueueRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn store_report(&self, node_id: &str, queues: &[NodeQueue]) -> sqlx::Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO node_queue_state (node_id, seen_at, tried_at) VALUES ($1, now(), now())
             ON CONFLICT (node_id) DO UPDATE SET seen_at = now(), tried_at = now(), error = NULL",
        )
        .bind(node_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM node_queues WHERE node_id = $1")
            .bind(node_id)
            .execute(&mut *tx)
            .await?;
        let names: Vec<&str> = queues.iter().map(|q| q.queue.as_str()).collect();
        let messages: Vec<i64> = queues.iter().map(|q| q.messages).collect();
        sqlx::query(
            "INSERT INTO node_queues (node_id, queue, messages, oldest_at, next_attempt_at, suspended)
             SELECT $1, * FROM unnest($2::text[], $3::bigint[], $4::timestamptz[],
                                      $5::timestamptz[], $6::bool[])
             ON CONFLICT DO NOTHING",
        )
        .bind(node_id)
        .bind(&names)
        .bind(&messages)
        .bind(queues.iter().map(|q| q.oldest_at).collect::<Vec<_>>())
        .bind(queues.iter().map(|q| q.next_attempt_at).collect::<Vec<_>>())
        .bind(queues.iter().map(|q| q.suspended).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        let recorded = sqlx::query(
            "INSERT INTO node_queue_history (node_id, queue, at, messages)
             SELECT node_id, queue, now(), messages FROM (
                 SELECT node_id, queue, messages FROM node_queues
                 WHERE node_id = $1 AND messages > 0
                 UNION ALL
                 SELECT $1, '', coalesce(sum(messages), 0)::bigint FROM node_queues
                 WHERE node_id = $1) now_waiting
             WHERE NOT EXISTS (SELECT 1 FROM node_queue_history WHERE node_id = $1 AND queue = ''
                               AND at > now() - make_interval(mins => $2))",
        )
        .bind(node_id)
        .bind(HISTORY_EVERY_MINUTES)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if recorded.rows_affected() > 0 {
            self.clean_up().await?;
        }
        Ok(())
    }

    async fn clean_up(&self) -> sqlx::Result<()> {
        for (sql, age) in [
            (
                "DELETE FROM node_queue_history WHERE at < now() - make_interval(hours => $1)",
                HISTORY_HOURS,
            ),
            (
                "DELETE FROM node_commands WHERE created_at < now() - make_interval(days => $1)",
                COMMANDS_KEPT_DAYS,
            ),
            (
                "DELETE FROM node_queue_state WHERE tried_at < now() - make_interval(days => $1)",
                NODE_KEPT_DAYS,
            ),
            (
                "DELETE FROM queue_suspensions WHERE until < now() - make_interval(days => $1)",
                1,
            ),
        ] {
            sqlx::query(sql).bind(age).execute(&self.pool).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl NodeQueueRepository for PgQueueRepository {
    async fn report(&self, node_id: &str, queues: &[NodeQueue]) -> DomainResult<()> {
        self.store_report(node_id, queues).await.map_err(map_sqlx)
    }

    async fn report_error(&self, node_id: &str, error: &str) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO node_queue_state (node_id, tried_at, error) VALUES ($1, now(), $2)
             ON CONFLICT (node_id) DO UPDATE SET tried_at = now(), error = $2",
        )
        .bind(node_id)
        .bind(error)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn wanted(&self, node_id: &str) -> DomainResult<Vec<WantedSuspension>> {
        let rows = sqlx::query(
            "SELECT DISTINCT ON (queue) id, queue, until FROM queue_suspensions
             WHERE node_id IN ('', $1) AND (until IS NULL OR until > now())
             ORDER BY queue, until DESC NULLS FIRST",
        )
        .bind(node_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| WantedSuspension {
                id: r.get("id"),
                queue: r.get("queue"),
                until: r.get("until"),
            })
            .collect())
    }

    async fn claim(&self, node_id: &str) -> DomainResult<Option<QueueCommand>> {
        let row = sqlx::query(
            "UPDATE node_commands SET state = 'running' WHERE id = (
                 SELECT id FROM node_commands
                 WHERE node_id = $1 AND state = 'pending'
                   AND created_at > now() - make_interval(secs => $2)
                 ORDER BY created_at LIMIT 1 FOR UPDATE SKIP LOCKED)
             RETURNING id, kind, argument",
        )
        .bind(node_id)
        .bind(COMMAND_TTL_SECS as f64)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        row.map(|r| {
            let kind: String = r.get("kind");
            Ok(QueueCommand {
                id: r.get("id"),
                kind: QueueCommandKind::parse(&kind)
                    .ok_or_else(|| DomainError::internal(format!("unknown command {kind}")))?,
                queue: r.get("argument"),
            })
        })
        .transpose()
    }

    async fn finish(&self, id: Uuid, done: bool, result: &str) -> DomainResult<()> {
        let result: String = result.chars().take(MAX_RESULT_CHARS).collect();
        sqlx::query(
            "UPDATE node_commands SET state = $2, result = $3, finished_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(if done { "done" } else { "failed" })
        .bind(result)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
}

/// `$1`: node or null, `$2`: part of a name or null. `found`: queues on nodes, with those
/// that are suspended but empty. `whole`: one row per queue.
const FOUND: &str = "WITH wanted AS (
        SELECT * FROM queue_suspensions WHERE until IS NULL OR until > now()
    ), found AS (
        SELECT q.node_id, q.queue, q.messages, q.oldest_at, q.next_attempt_at,
               q.suspended OR EXISTS (SELECT 1 FROM wanted w WHERE w.queue = q.queue
                                      AND w.node_id IN ('', q.node_id)) AS suspended
        FROM node_queues q
        UNION ALL
        SELECT s.node_id, w.queue, 0, NULL, NULL, true
        FROM (SELECT DISTINCT queue, node_id FROM wanted) w
        JOIN node_queue_state s ON w.node_id IN ('', s.node_id)
        WHERE NOT EXISTS (SELECT 1 FROM node_queues q
                          WHERE q.queue = w.queue AND q.node_id = s.node_id)
          AND NOT (w.node_id = '' AND EXISTS (SELECT 1 FROM wanted o
                          WHERE o.queue = w.queue AND o.node_id = s.node_id))
    ), whole AS (
        SELECT queue, sum(messages)::bigint AS messages, min(oldest_at) AS oldest_at,
               min(next_attempt_at) AS next_attempt_at,
               bool_and(suspended) AS all_suspended, bool_or(suspended) AS any_suspended,
               json_agg(json_build_object('node_id', node_id, 'messages', messages,
                                          'suspended', suspended) ORDER BY node_id) AS nodes
        FROM found
        WHERE ($1::text IS NULL OR node_id = $1)
          AND ($2::text IS NULL OR position(lower($2) IN lower(queue)) > 0)
        GROUP BY queue
    )";

/// Messages more than an hour ago. Null if a node did not report then.
const GROWTH: &str = "(SELECT CASE WHEN count(*) = count(hour_ago.at)
            THEN (sum(f.messages) - sum(coalesce(old.messages, 0)))::bigint END
     FROM found f
     LEFT JOIN LATERAL (SELECT at FROM node_queue_history h
        WHERE h.node_id = f.node_id AND h.queue = ''
          AND h.at BETWEEN now() - interval '70 minutes' AND now() - interval '50 minutes'
        ORDER BY abs(extract(epoch FROM h.at - now() + interval '1 hour')) LIMIT 1) hour_ago ON true
     LEFT JOIN node_queue_history old
        ON old.node_id = f.node_id AND old.queue = f.queue AND old.at = hour_ago.at
     WHERE f.queue = page.queue AND ($1::text IS NULL OR f.node_id = $1))";

#[derive(Deserialize)]
struct OnNode {
    node_id: String,
    messages: i64,
    suspended: bool,
}

fn status(all: bool, any: bool) -> String {
    match (all, any) {
        (true, _) => "suspended",
        (false, true) => "partly_suspended",
        (false, false) => "active",
    }
    .into()
}

fn queue_row(r: &PgRow) -> QueueRow {
    let Json(nodes): Json<Vec<OnNode>> = r.get("nodes");
    let by: Option<String> = r.get("suspended_by");
    QueueRow {
        name: r.get("queue"),
        messages: r.get("messages"),
        status: status(r.get("all_suspended"), r.get("any_suspended")),
        growth_1h: r.get("growth"),
        oldest_at: r.get("oldest_at"),
        next_attempt_at: r.get("next_attempt_at"),
        suspension: by.map(|by| SuspensionInfo {
            until: r.get("until"),
            by,
            reason: r.get("reason"),
        }),
        nodes: nodes
            .into_iter()
            .map(|n| QueueOnNode {
                node_id: n.node_id,
                messages: n.messages,
                status: status(n.suspended, n.suspended),
            })
            .collect(),
    }
}

#[async_trait]
impl QueueRepository for PgQueueRepository {
    async fn nodes(&self) -> DomainResult<Vec<QueueNode>> {
        let rows = sqlx::query(
            "SELECT node_id, seen_at, error,
                    seen_at IS NULL OR seen_at < now() - make_interval(secs => $1) AS stale
             FROM node_queue_state ORDER BY node_id",
        )
        .bind(STALE_AFTER_SECS as f64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| QueueNode {
                node_id: r.get("node_id"),
                seen_at: r.get("seen_at"),
                stale: r.get("stale"),
                error: r.get("error"),
            })
            .collect())
    }

    async fn list(&self, filter: &QueueFilter, limit: i64, offset: i64) -> DomainResult<QueueList> {
        let totals = sqlx::query(&format!(
            "{FOUND} SELECT count(*) AS total, coalesce(sum(messages), 0)::bigint AS messages FROM whole"
        ))
        .bind(&filter.node_id)
        .bind(&filter.search)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let rows = sqlx::query(&format!(
            "{FOUND}, page AS (SELECT * FROM whole ORDER BY messages DESC, queue LIMIT $3 OFFSET $4)
             SELECT page.*, {GROWTH} AS growth, s.until, s.created_by AS suspended_by, s.reason
             FROM page LEFT JOIN LATERAL (
                 SELECT until, created_by, reason FROM wanted
                 WHERE wanted.queue = page.queue AND ($1::text IS NULL OR node_id IN ('', $1))
                 ORDER BY until DESC NULLS FIRST LIMIT 1) s ON true
             ORDER BY messages DESC, queue"
        ))
        .bind(&filter.node_id)
        .bind(&filter.search)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(QueueList {
            rows: rows.iter().map(queue_row).collect(),
            total: totals.get("total"),
            messages: totals.get("messages"),
        })
    }

    async fn suspend(&self, s: NewSuspension) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // A new id, so that every node takes over the new end.
        sqlx::query("DELETE FROM queue_suspensions WHERE queue = $1 AND ($2 = '' OR node_id = $2)")
            .bind(&s.queue)
            .bind(s.node_id.as_deref().unwrap_or(""))
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        sqlx::query(
            "INSERT INTO queue_suspensions (queue, node_id, until, reason, created_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&s.queue)
        .bind(s.node_id.as_deref().unwrap_or(""))
        .bind(s.until)
        .bind(&s.reason)
        .bind(&s.created_by)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn resume(&self, queue: &str, node: Option<&str>, nodes: &[String]) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        if let Some(node) = node {
            let others: Vec<&String> = nodes.iter().filter(|n| *n != node).collect();
            sqlx::query(
                "INSERT INTO queue_suspensions (queue, node_id, until, reason, created_by, created_at)
                 SELECT queue, other, until, reason, created_by, created_at
                 FROM queue_suspensions, unnest($2::text[]) other
                 WHERE queue = $1 AND node_id = ''
                 ON CONFLICT (queue, node_id) DO NOTHING",
            )
            .bind(queue)
            .bind(others)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        sqlx::query(
            "DELETE FROM queue_suspensions
             WHERE queue = $1 AND ($2::text IS NULL OR node_id IN ('', $2))",
        )
        .bind(queue)
        .bind(node)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn send(
        &self,
        nodes: &[String],
        kind: QueueCommandKind,
        queue: &str,
        by: &str,
    ) -> DomainResult<Vec<Uuid>> {
        sqlx::query_scalar(
            "INSERT INTO node_commands (node_id, kind, argument, created_by)
             SELECT node, $2, $3, $4 FROM unnest($1::text[]) node RETURNING id",
        )
        .bind(nodes)
        .bind(kind.as_str())
        .bind(queue)
        .bind(by)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn results(&self, ids: &[Uuid]) -> DomainResult<Vec<CommandResult>> {
        let rows = sqlx::query(
            "SELECT node_id, state, result FROM node_commands WHERE id = ANY($1) ORDER BY node_id",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| CommandResult {
                node_id: r.get("node_id"),
                state: r.get("state"),
                result: r.get("result"),
            })
            .collect())
    }

    async fn expire(&self, ids: &[Uuid]) -> DomainResult<()> {
        sqlx::query(
            "UPDATE node_commands SET state = 'expired', finished_at = now()
             WHERE id = ANY($1) AND state = 'pending'",
        )
        .bind(ids)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn errors(&self, queue: &str) -> DomainResult<Vec<QueueError>> {
        let rows: Vec<(String, DateTime<Utc>)> = sqlx::query_as(
            "SELECT response, occurred_at FROM mail_events
             WHERE queue = $1 AND type = 'TransientFailure' AND response IS NOT NULL
               AND response NOT LIKE '%KumoMTA internal: scheduled queue is suspended%'
               AND occurred_at > now() - interval '1 day'
             ORDER BY occurred_at DESC LIMIT $2",
        )
        .bind(queue)
        .bind(ERROR_SAMPLE)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        // Newest first, so the first of each answer is its latest.
        let mut found: Vec<QueueError> = Vec::new();
        for (response, at) in rows {
            let response = normalize_response(&response);
            match found.iter_mut().find(|e| e.response == response) {
                Some(e) => e.count += 1,
                None => found.push(QueueError {
                    response,
                    count: 1,
                    last_at: at,
                }),
            }
        }
        found.sort_by(|a, b| b.count.cmp(&a.count).then(b.last_at.cmp(&a.last_at)));
        found.truncate(ERRORS);
        Ok(found)
    }
}
