//! Moves of waiting mail (spec 052).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::queue_move::{move_of, MoveCommand, MovePart, QueueMove, QueueMoveRepository};
use iris_core::{DomainError, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

const SHOWN_HOURS: i32 = 24;
const MAX_SHOWN: i64 = 100;
/// A move whose server stopped does not keep its queues for longer.
const RUNNING_AT_MOST_MINUTES: i32 = 10;

#[derive(Debug, Clone)]
pub struct PgQueueMoveRepository {
    pool: PgPool,
}

impl PgQueueMoveRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn parts_json(mv: &QueueMove) -> DomainResult<serde_json::Value> {
    serde_json::to_value(&mv.parts).map_err(|e| DomainError::internal(format!("move: {e}")))
}

fn queue_move(r: &PgRow) -> QueueMove {
    let Json(parts): Json<Vec<MovePart>> = r.get("parts");
    QueueMove {
        id: r.get("id"),
        source: r.get("source"),
        target: r.get("target"),
        reason: r.get("reason"),
        created_by: r.get("created_by"),
        created_at: r.get("created_at"),
        state: r.get("state"),
        parts,
        finished_at: r.get("finished_at"),
    }
}

#[async_trait]
impl QueueMoveRepository for PgQueueMoveRepository {
    async fn create(&self, mv: &QueueMove, queues: &[String]) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // One at a time, so that two moves of a queue cannot both begin.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('iris.queue_moves'))")
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let busy: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT q FROM queue_moves, unnest(queues) q
             WHERE state = 'running' AND created_at > now() - make_interval(mins => $2)
               AND q = ANY($1) ORDER BY 1",
        )
        .bind(queues)
        .bind(RUNNING_AT_MOST_MINUTES)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if !busy.is_empty() {
            let text = format!("a move is running for: {}", busy.join(", "));
            return Err(DomainError::conflict(text));
        }
        sqlx::query(
            "INSERT INTO queue_moves
                 (id, source, target, reason, created_by, created_at, state, parts, queues)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(mv.id)
        .bind(&mv.source)
        .bind(&mv.target)
        .bind(&mv.reason)
        .bind(&mv.created_by)
        .bind(mv.created_at)
        .bind(&mv.state)
        .bind(parts_json(mv)?)
        .bind(queues)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn save(&self, mv: &QueueMove) -> DomainResult<()> {
        sqlx::query(
            "UPDATE queue_moves SET state = $2, parts = $3, finished_at = $4 WHERE id = $1",
        )
        .bind(mv.id)
        .bind(&mv.state)
        .bind(parts_json(mv)?)
        .bind(mv.finished_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn commands(&self, ids: &[Uuid]) -> DomainResult<Vec<MoveCommand>> {
        let rows = sqlx::query(
            "SELECT id, state, result,
                    extract(epoch FROM now() - created_at)::bigint AS age_secs
             FROM node_commands WHERE id = ANY($1)",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| MoveCommand {
                id: r.get("id"),
                state: r.get("state"),
                result: r.get("result"),
                age_secs: r.get("age_secs"),
            })
            .collect())
    }

    async fn arrived(
        &self,
        orders: &[Uuid],
        since: DateTime<Utc>,
    ) -> DomainResult<Vec<(Uuid, i64)>> {
        let notes: Vec<String> = orders
            .iter()
            .map(|id| format!("%iris-move:{id}%"))
            .collect();
        let rows = sqlx::query(
            "SELECT response, count(*) AS messages FROM mail_events
             WHERE type = 'AdminRebind' AND occurred_at >= $1 AND response LIKE ANY($2)
             GROUP BY 1",
        )
        .bind(since)
        .bind(&notes)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let counted = |r: &PgRow| {
            let note: String = r.get("response");
            Some((move_of(&note)?, r.get("messages")))
        };
        Ok(rows.iter().filter_map(counted).collect())
    }

    async fn recent(&self) -> DomainResult<Vec<QueueMove>> {
        let rows = sqlx::query(
            "SELECT * FROM queue_moves
             WHERE created_at > now() - make_interval(hours => $1)
                OR state IN ('running', 'incomplete')
             ORDER BY created_at DESC LIMIT $2",
        )
        .bind(SHOWN_HOURS)
        .bind(MAX_SHOWN)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(queue_move).collect())
    }
}
