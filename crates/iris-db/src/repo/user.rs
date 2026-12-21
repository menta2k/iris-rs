//! `users` / `user_roles` persistence (US1).

use async_trait::async_trait;
use iris_core::model::{Page, Pagination};
use iris_core::repo::{NewUser, UserCredentials, UserRecord, UserRepository, UserUpdate};
use iris_core::DomainResult;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

/// Postgres-backed [`UserRepository`].
#[derive(Debug, Clone)]
pub struct PgUserRepository {
    pool: PgPool,
}

impl PgUserRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

// Columns shared by the record/credential selects; roles are aggregated.
const RECORD_SELECT: &str = "
    SELECT u.id, u.email, u.enabled, u.mfa_enrolled, u.mfa_confirmed,
           u.password_hash, u.mfa_secret,
           COALESCE(array_agg(r.name) FILTER (WHERE r.name IS NOT NULL), '{}') AS roles
    FROM users u
    LEFT JOIN user_roles ur ON ur.user_id = u.id
    LEFT JOIN roles r ON r.id = ur.role_id
";

fn to_record(row: &sqlx::postgres::PgRow) -> UserRecord {
    UserRecord {
        id: row.get("id"),
        email: row.get("email"),
        enabled: row.get("enabled"),
        mfa_enrolled: row.get("mfa_enrolled"),
        mfa_confirmed: row.get("mfa_confirmed"),
        roles: row.get("roles"),
    }
}

fn to_credentials(row: &sqlx::postgres::PgRow) -> UserCredentials {
    UserCredentials {
        id: row.get("id"),
        email: row.get("email"),
        enabled: row.get("enabled"),
        password_hash: row.get("password_hash"),
        mfa_secret_enc: row.get("mfa_secret"),
        mfa_confirmed: row.get("mfa_confirmed"),
        roles: row.get("roles"),
    }
}

#[async_trait]
impl UserRepository for PgUserRepository {
    async fn count(&self) -> DomainResult<u64> {
        let row = sqlx::query("SELECT count(*) AS n FROM users")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let n: i64 = row.get("n");
        Ok(n as u64)
    }

    async fn find_by_email(&self, email: &str) -> DomainResult<Option<UserRecord>> {
        let sql = format!("{RECORD_SELECT} WHERE lower(u.email) = lower($1) GROUP BY u.id");
        let row = sqlx::query(&sql)
            .bind(email)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(to_record))
    }

    async fn get(&self, id: Uuid) -> DomainResult<Option<UserRecord>> {
        let sql = format!("{RECORD_SELECT} WHERE u.id = $1 GROUP BY u.id");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(to_record))
    }

    async fn list(&self, page: Pagination) -> DomainResult<Page<UserRecord>> {
        let p = page.clamped();
        let total = self.count().await?;
        let sql = format!("{RECORD_SELECT} GROUP BY u.id ORDER BY u.email LIMIT $1 OFFSET $2");
        let rows = sqlx::query(&sql)
            .bind(p.limit() as i64)
            .bind(p.offset() as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(Page {
            items: rows.iter().map(to_record).collect(),
            total,
            page: p.page,
            page_size: p.page_size,
        })
    }

    async fn credentials_by_email(&self, email: &str) -> DomainResult<Option<UserCredentials>> {
        let sql = format!("{RECORD_SELECT} WHERE lower(u.email) = lower($1) GROUP BY u.id");
        let row = sqlx::query(&sql)
            .bind(email)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(to_credentials))
    }

    async fn credentials_by_id(&self, id: Uuid) -> DomainResult<Option<UserCredentials>> {
        let sql = format!("{RECORD_SELECT} WHERE u.id = $1 GROUP BY u.id");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(to_credentials))
    }

    async fn create(&self, new: NewUser) -> DomainResult<UserRecord> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "INSERT INTO users (email, password_hash, enabled) VALUES (lower($1), $2, $3) RETURNING id",
        )
        .bind(&new.email)
        .bind(&new.password_hash)
        .bind(new.enabled)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let id: Uuid = row.get("id");

        for role in &new.roles {
            sqlx::query(
                "INSERT INTO user_roles (user_id, role_id) SELECT $1, id FROM roles WHERE name = $2",
            )
            .bind(id)
            .bind(role)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;

        self.get(id)
            .await?
            .ok_or_else(|| iris_core::DomainError::internal("created user vanished"))
    }

    async fn update(&self, id: Uuid, change: UserUpdate) -> DomainResult<UserRecord> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;

        if let Some(enabled) = change.enabled {
            let res =
                sqlx::query("UPDATE users SET enabled = $2, updated_at = now() WHERE id = $1")
                    .bind(id)
                    .bind(enabled)
                    .execute(&mut *tx)
                    .await
                    .map_err(map_sqlx)?;
            if res.rows_affected() == 0 {
                return Err(iris_core::DomainError::not_found("user not found"));
            }
        }

        if let Some(roles) = change.roles {
            sqlx::query("DELETE FROM user_roles WHERE user_id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
            for role in &roles {
                sqlx::query(
                    "INSERT INTO user_roles (user_id, role_id) SELECT $1, id FROM roles WHERE name = $2",
                )
                .bind(id)
                .bind(role)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
            }
        }
        tx.commit().await.map_err(map_sqlx)?;

        self.get(id)
            .await?
            .ok_or_else(|| iris_core::DomainError::not_found("user not found"))
    }

    async fn set_password_hash(&self, id: Uuid, hash: &str) -> DomainResult<()> {
        let res =
            sqlx::query("UPDATE users SET password_hash = $2, updated_at = now() WHERE id = $1")
                .bind(id)
                .bind(hash)
                .execute(&self.pool)
                .await
                .map_err(map_sqlx)?;
        if res.rows_affected() == 0 {
            return Err(iris_core::DomainError::not_found("user not found"));
        }
        Ok(())
    }

    async fn set_mfa_secret(&self, id: Uuid, encrypted: &str) -> DomainResult<()> {
        sqlx::query(
            "UPDATE users SET mfa_secret = $2, mfa_enrolled = true, mfa_confirmed = false, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(encrypted)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn confirm_mfa(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("UPDATE users SET mfa_confirmed = true, updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }

    async fn clear_mfa(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query(
            "UPDATE users SET mfa_secret = NULL, mfa_enrolled = false, mfa_confirmed = false, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn count_enabled_with_role(&self, role: &str) -> DomainResult<u64> {
        let row = sqlx::query(
            "SELECT count(DISTINCT u.id) AS n
             FROM users u
             JOIN user_roles ur ON ur.user_id = u.id
             JOIN roles r ON r.id = ur.role_id
             WHERE u.enabled = true AND r.name = $1",
        )
        .bind(role)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let n: i64 = row.get("n");
        Ok(n as u64)
    }
}
