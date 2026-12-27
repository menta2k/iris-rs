//! `users` / `user_roles` persistence (US1).

use async_trait::async_trait;
use iris_core::model::{Page, Search};
use iris_core::repo::{NewUser, UserCredentials, UserRecord, UserRepository, UserUpdate};
use iris_core::{role, DomainError, DomainResult};
use sqlx::{PgConnection, PgPool, Row};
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

/// Resolve names before writing. A missing or duplicate name returns fewer rows.
async fn role_ids(conn: &mut PgConnection, names: &[String]) -> DomainResult<Vec<Uuid>> {
    let ids = sqlx::query_scalar("SELECT id FROM roles WHERE name = ANY($1) FOR KEY SHARE")
        .bind(names)
        .fetch_all(conn)
        .await
        .map_err(map_sqlx)?;
    if ids.len() != names.len() {
        return Err(DomainError::validation("choose distinct, existing roles"));
    }
    Ok(ids)
}

async fn assign_roles(conn: &mut PgConnection, id: Uuid, roles: &[Uuid]) -> DomainResult<()> {
    sqlx::query("INSERT INTO user_roles (user_id, role_id) SELECT $1, unnest($2::uuid[])")
        .bind(id)
        .bind(roles)
        .execute(conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// Serialize access changes before checking ownership. A second transaction
/// must see the first change even if the two operators edit different users.
async fn guard_update(conn: &mut PgConnection, id: Uuid, change: &UserUpdate) -> DomainResult<()> {
    let owner: Uuid = sqlx::query_scalar("SELECT id FROM roles WHERE name=$1 FOR NO KEY UPDATE")
        .bind(role::OWNER)
        .fetch_one(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    let enabled: bool = sqlx::query_scalar("SELECT enabled FROM users WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("user not found"))?;
    let dropping = change
        .roles
        .as_ref()
        .is_some_and(|roles| !roles.iter().any(|r| r == role::OWNER));
    if enabled && (change.enabled == Some(false) || dropping) {
        let last: bool = sqlx::query_scalar(
            "SELECT count(*)=1 AND bool_or(u.id=$1) FROM users u
             JOIN user_roles ur ON ur.user_id=u.id WHERE u.enabled AND ur.role_id=$2",
        )
        .bind(id)
        .bind(owner)
        .fetch_one(conn)
        .await
        .map_err(map_sqlx)?;
        if last {
            return Err(DomainError::conflict(
                "cannot disable or demote the last enabled owner",
            ));
        }
    }
    Ok(())
}

// A rejected edit still holds row locks. Wait for rollback before returning
// the error, even when the caller immediately shuts down its async runtime.
async fn finish_write<T>(
    tx: sqlx::Transaction<'_, sqlx::Postgres>,
    result: DomainResult<T>,
) -> DomainResult<T> {
    match result {
        Ok(value) => {
            tx.commit().await.map_err(map_sqlx)?;
            Ok(value)
        }
        Err(error) => {
            tx.rollback().await.map_err(map_sqlx)?;
            Err(error)
        }
    }
}

async fn insert_user(conn: &mut PgConnection, new: NewUser) -> DomainResult<Uuid> {
    let roles = role_ids(conn, &new.roles).await?;
    let row = sqlx::query(
        "INSERT INTO users (email, password_hash, enabled) VALUES (lower($1), $2, $3) RETURNING id",
    )
    .bind(&new.email)
    .bind(&new.password_hash)
    .bind(new.enabled)
    .fetch_one(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    let id: Uuid = row.get("id");

    assign_roles(conn, id, &roles).await?;
    Ok(id)
}

async fn update_user(conn: &mut PgConnection, id: Uuid, change: UserUpdate) -> DomainResult<()> {
    guard_update(conn, id, &change).await?;
    if let Some(roles) = change.roles {
        let ids = role_ids(conn, &roles).await?;
        sqlx::query("DELETE FROM user_roles WHERE user_id = $1")
            .bind(id)
            .execute(&mut *conn)
            .await
            .map_err(map_sqlx)?;
        assign_roles(conn, id, &ids).await?;
    }
    if let Some(enabled) = change.enabled {
        sqlx::query("UPDATE users SET enabled = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(enabled)
            .execute(&mut *conn)
            .await
            .map_err(map_sqlx)?;
    }
    Ok(())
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

    async fn search(&self, search: Search) -> DomainResult<Page<UserRecord>> {
        let p = search.page();
        let (total, rows) = super::admin_search::rows(
            &self.pool,
            &search,
            &format!("{RECORD_SELECT} GROUP BY u.id"),
            &[
                "email",
                "array_to_string(roles, chr(31))",
                "CASE WHEN enabled THEN 'yes' ELSE 'no' END",
                "CASE WHEN mfa_confirmed THEN 'on' ELSE 'off' END",
            ],
            None,
            |_| {},
        )
        .await?;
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
        let result = insert_user(&mut tx, new).await;
        let id = finish_write(tx, result).await?;

        self.get(id)
            .await?
            .ok_or_else(|| iris_core::DomainError::internal("created user vanished"))
    }

    async fn update(&self, id: Uuid, change: UserUpdate) -> DomainResult<UserRecord> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;

        let result = update_user(&mut tx, id, change).await;
        finish_write(tx, result).await?;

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
