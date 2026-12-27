//! Injection-credential persistence (US8). Passwords are stored AES-GCM
//! encrypted and only ever decrypted in-memory by the injection listener.

use async_trait::async_trait;
use iris_core::entity::InjectionCredential;
use iris_core::repo::{InjectionAuthMaterial, InjectionRepository, NewInjectionCredential};
use iris_core::{DomainError, DomainResult};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgInjectionRepository {
    pool: PgPool,
}
impl PgInjectionRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn row_to_cred(r: &sqlx::postgres::PgRow) -> InjectionCredential {
    InjectionCredential {
        id: r.get("id"),
        name: r.get("name"),
        username: r.get("username"),
        enabled: r.get("enabled"),
        max_recipients: r.get("max_recipients"),
    }
}

#[async_trait]
impl InjectionRepository for PgInjectionRepository {
    async fn list(&self) -> DomainResult<Vec<InjectionCredential>> {
        let rows = sqlx::query("SELECT * FROM injection_credentials ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_cred).collect())
    }
    async fn create(&self, n: NewInjectionCredential) -> DomainResult<InjectionCredential> {
        if n.username.is_empty() {
            return Err(DomainError::validation("username required"));
        }
        let r = sqlx::query(
            "INSERT INTO injection_credentials (name, username, password, max_recipients)
             VALUES ($1,$2,$3,$4) RETURNING *",
        )
        .bind(&n.name)
        .bind(&n.username)
        .bind(&n.password_enc)
        .bind(n.max_recipients)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_cred(&r))
    }
    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()> {
        let n = sqlx::query(
            "UPDATE injection_credentials SET password=$2, updated_at=now() WHERE id=$1",
        )
        .bind(id)
        .bind(password_enc)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        if n.rows_affected() == 0 {
            return Err(DomainError::not_found("credential not found"));
        }
        Ok(())
    }
    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<InjectionCredential> {
        let r = sqlx::query(
            "UPDATE injection_credentials SET enabled=$2, updated_at=now() WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("credential not found"))?;
        Ok(row_to_cred(&r))
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let deleted = sqlx::query("DELETE FROM injection_credentials WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if deleted.rows_affected() == 0 {
            return Err(DomainError::not_found("credential not found"));
        }
        Ok(())
    }
    async fn auth_material(&self, username: &str) -> DomainResult<Option<InjectionAuthMaterial>> {
        let r = sqlx::query("SELECT * FROM injection_credentials WHERE username=$1")
            .bind(username)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(r.map(|r| InjectionAuthMaterial {
            password_enc: r.get("password"),
            credential: row_to_cred(&r),
        }))
    }
}
