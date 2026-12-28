//! API keys of users (spec 025).

use async_trait::async_trait;
use iris_core::api_key::{ApiKey, ApiKeyRepository, KeyUser, NewApiKey, MAX_KEYS_PER_USER};
use iris_core::{DomainError, DomainResult, ErrorKind};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

const COLUMNS: &str = "id, name, hint, created_at, expires_at, last_used_at,
                       coalesce(expires_at <= now(), false) AS expired";

#[derive(Debug, Clone)]
pub struct PgApiKeyRepository {
    pool: PgPool,
}

impl PgApiKeyRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn key(r: &PgRow) -> ApiKey {
    ApiKey {
        id: r.get("id"),
        name: r.get("name"),
        hint: r.get("hint"),
        created_at: r.get("created_at"),
        expires_at: r.get("expires_at"),
        last_used_at: r.get("last_used_at"),
        expired: r.get("expired"),
    }
}

#[async_trait]
impl ApiKeyRepository for PgApiKeyRepository {
    async fn list(&self, user: Uuid) -> DomainResult<Vec<ApiKey>> {
        let sql = format!("SELECT {COLUMNS} FROM api_keys WHERE user_id = $1 ORDER BY name");
        let rows = sqlx::query(&sql).bind(user).fetch_all(&self.pool).await;
        Ok(rows.map_err(map_sqlx)?.iter().map(key).collect())
    }

    async fn create(&self, user: Uuid, new: NewApiKey) -> DomainResult<ApiKey> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // The lock lets requests at the same time not exceed the limit. A session can be
        // older than the moment its user was disabled.
        sqlx::query("SELECT 1 FROM users WHERE id = $1 AND enabled FOR UPDATE")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::unauthenticated("this account is disabled"))?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM api_keys WHERE user_id = $1")
            .bind(user)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        if count >= MAX_KEYS_PER_USER {
            return Err(DomainError::validation(format!(
                "you have {count} keys, which is the limit: revoke one first"
            )));
        }
        let sql = format!(
            "INSERT INTO api_keys (user_id, name, hint, key_hash, expires_at)
             VALUES ($1, $2, $3, $4, $5) RETURNING {COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(user)
            .bind(&new.name)
            .bind(&new.hint)
            .bind(&new.hash)
            .bind(new.expires_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| match map_sqlx(e) {
                e if e.kind() == ErrorKind::Conflict => {
                    DomainError::conflict(format!("you have a key named '{}' already", new.name))
                }
                e => e,
            })?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(key(&row))
    }

    async fn delete(&self, user: Uuid, id: Uuid) -> DomainResult<Option<ApiKey>> {
        let sql =
            format!("DELETE FROM api_keys WHERE id = $1 AND user_id = $2 RETURNING {COLUMNS}");
        let query = sqlx::query(&sql).bind(id).bind(user);
        let row = query.fetch_optional(&self.pool).await.map_err(map_sqlx)?;
        Ok(row.as_ref().map(key))
    }

    async fn authenticate(&self, hash: &[u8]) -> DomainResult<Option<KeyUser>> {
        let row = sqlx::query(
            "SELECT k.id, k.name, u.id AS user_id, u.email,
                    coalesce(k.last_used_at < now() - interval '1 minute', true) AS note_use,
                    ARRAY(SELECT r.name FROM user_roles ur JOIN roles r ON r.id = ur.role_id
                          WHERE ur.user_id = u.id ORDER BY r.name) AS roles,
                    ARRAY(SELECT DISTINCT p.permission
                          FROM user_roles ur JOIN role_permissions p ON p.role_id = ur.role_id
                          WHERE ur.user_id = u.id ORDER BY p.permission) AS permissions
             FROM api_keys k JOIN users u ON u.id = k.user_id
             WHERE k.key_hash = $1 AND u.enabled
               AND (k.expires_at IS NULL OR k.expires_at > now())",
        )
        .bind(hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let Some(row) = row else { return Ok(None) };
        let found = KeyUser {
            key_id: row.get("id"),
            key_name: row.get("name"),
            user_id: row.get("user_id"),
            email: row.get("email"),
            roles: row.get("roles"),
            permissions: row.get("permissions"),
        };
        if row.get("note_use") {
            let noted = sqlx::query("UPDATE api_keys SET last_used_at = now() WHERE id = $1")
                .bind(found.key_id)
                .execute(&self.pool)
                .await;
            if let Err(e) = noted {
                tracing::warn!(key = %found.key_id, "cannot note the use of an API key: {e}");
            }
        }
        Ok(Some(found))
    }
}
