//! Notification channels (spec 010 US4).

use async_trait::async_trait;
use iris_core::{
    DomainError, DomainResult, NewNotificationChannel, NotificationChannel, NotificationRepository,
};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

/// Everything but the secret.
const COLUMNS: &str =
    "id, name, kind, target, config, enabled, secret_enc IS NOT NULL AS has_secret";

#[derive(Debug, Clone)]
pub struct PgNotificationRepository {
    pool: PgPool,
}

impl PgNotificationRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn channel(r: &PgRow) -> NotificationChannel {
    NotificationChannel {
        id: r.get("id"),
        name: r.get("name"),
        kind: r.get("kind"),
        target: r.get("target"),
        config: r.get("config"),
        enabled: r.get("enabled"),
        has_secret: r.get("has_secret"),
    }
}

fn save_error(e: sqlx::Error, name: &str) -> DomainError {
    match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DomainError::conflict(format!("there already is a channel named {name}"))
        }
        _ => map_sqlx(e),
    }
}

fn no_channel() -> DomainError {
    DomainError::not_found("notification channel not found")
}

#[async_trait]
impl NotificationRepository for PgNotificationRepository {
    async fn list(&self) -> DomainResult<Vec<NotificationChannel>> {
        let sql = format!("SELECT {COLUMNS} FROM notification_channels ORDER BY name");
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(channel).collect())
    }

    async fn get(&self, id: Uuid) -> DomainResult<NotificationChannel> {
        let sql = format!("SELECT {COLUMNS} FROM notification_channels WHERE id = $1");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        row.as_ref().map(channel).ok_or_else(no_channel)
    }

    async fn create(&self, new: &NewNotificationChannel) -> DomainResult<NotificationChannel> {
        let sql = format!(
            "INSERT INTO notification_channels (name, kind, target, config, enabled, secret_enc)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING {COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(&new.name)
            .bind(&new.kind)
            .bind(&new.target)
            .bind(&new.config)
            .bind(new.enabled)
            .bind(&new.secret_enc)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| save_error(e, &new.name))?;
        Ok(channel(&row))
    }

    async fn update(
        &self,
        id: Uuid,
        change: &NewNotificationChannel,
    ) -> DomainResult<NotificationChannel> {
        let sql = format!(
            "UPDATE notification_channels SET name = $2, kind = $3, target = $4, config = $5,
                 enabled = $6, secret_enc = COALESCE($7, secret_enc), updated_at = now()
             WHERE id = $1 RETURNING {COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .bind(&change.name)
            .bind(&change.kind)
            .bind(&change.target)
            .bind(&change.config)
            .bind(change.enabled)
            .bind(&change.secret_enc)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| save_error(e, &change.name))?;
        row.as_ref().map(channel).ok_or_else(no_channel)
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let done = sqlx::query("DELETE FROM notification_channels WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Err(no_channel());
        }
        Ok(())
    }

    async fn secret_enc(&self, id: Uuid) -> DomainResult<Option<String>> {
        sqlx::query_scalar("SELECT secret_enc FROM notification_channels WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(no_channel)
    }
}
