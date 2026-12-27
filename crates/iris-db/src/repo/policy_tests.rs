//! Saved tests of the policy (spec 019).

use async_trait::async_trait;
use iris_core::simulation::{NewPolicyTest, PolicyTest, PolicyTestRepository, MAX_TESTS};
use iris_core::{DomainError, DomainResult};
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

const COLUMNS: &str = "id, name, message, expected, created_by, updated_at";

#[derive(Debug, Clone)]
pub struct PgPolicyTestRepository {
    pool: PgPool,
}

impl PgPolicyTestRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn read<T: DeserializeOwned>(value: Value) -> DomainResult<T> {
    serde_json::from_value(value)
        .map_err(|e| DomainError::internal(format!("read a policy test: {e}")))
}

fn write<T: Serialize>(value: &T) -> DomainResult<Value> {
    serde_json::to_value(value)
        .map_err(|e| DomainError::internal(format!("save a policy test: {e}")))
}

fn test(r: &PgRow) -> DomainResult<PolicyTest> {
    Ok(PolicyTest {
        id: r.get("id"),
        name: r.get("name"),
        message: read(r.get("message"))?,
        expected: read(r.get("expected"))?,
        created_by: r.get("created_by"),
        updated_at: r.get("updated_at"),
    })
}

fn save_error(e: sqlx::Error, name: &str) -> DomainError {
    match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DomainError::conflict(format!("there already is a test named {name}"))
        }
        _ => map_sqlx(e),
    }
}

fn no_test() -> DomainError {
    DomainError::not_found("there is no such test")
}

#[async_trait]
impl PolicyTestRepository for PgPolicyTestRepository {
    async fn list(&self) -> DomainResult<Vec<PolicyTest>> {
        let sql = format!("SELECT {COLUMNS} FROM policy_tests ORDER BY name");
        let rows = sqlx::query(&sql).fetch_all(&self.pool).await;
        rows.map_err(map_sqlx)?.iter().map(test).collect()
    }

    async fn create(&self, new: &NewPolicyTest, actor: &str) -> DomainResult<PolicyTest> {
        let sql = format!(
            "INSERT INTO policy_tests (name, message, expected, created_by)
             SELECT $1, $2, $3, $4 WHERE (SELECT count(*) FROM policy_tests) < $5
             RETURNING {COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(new.name.trim())
            .bind(write(&new.message)?)
            .bind(write(&new.expected)?)
            .bind(actor)
            .bind(MAX_TESTS)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| save_error(e, new.name.trim()))?;
        let row = row.ok_or_else(|| {
            DomainError::conflict(format!("at most {MAX_TESTS} tests can be saved"))
        })?;
        test(&row)
    }

    async fn update(&self, id: Uuid, new: &NewPolicyTest) -> DomainResult<PolicyTest> {
        let sql = format!(
            "UPDATE policy_tests SET name = $2, message = $3, expected = $4, updated_at = now()
             WHERE id = $1 RETURNING {COLUMNS}"
        );
        let row = sqlx::query(&sql)
            .bind(id)
            .bind(new.name.trim())
            .bind(write(&new.message)?)
            .bind(write(&new.expected)?)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| save_error(e, new.name.trim()))?;
        test(&row.ok_or_else(no_test)?)
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let done = sqlx::query("DELETE FROM policy_tests WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Err(no_test());
        }
        Ok(())
    }
}
