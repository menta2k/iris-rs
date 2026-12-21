//! `roles` / `role_permissions` persistence (US1).

use async_trait::async_trait;
use iris_core::repo::{RoleRecord, RoleRepository};
use iris_core::DomainResult;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// Postgres-backed [`RoleRepository`].
#[derive(Debug, Clone)]
pub struct PgRoleRepository {
    pool: PgPool,
}

impl PgRoleRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl RoleRepository for PgRoleRepository {
    async fn list(&self) -> DomainResult<Vec<RoleRecord>> {
        let rows = sqlx::query(
            "SELECT r.id, r.name, r.description, r.builtin,
                    COALESCE(array_agg(rp.permission) FILTER (WHERE rp.permission IS NOT NULL), '{}') AS perms
             FROM roles r
             LEFT JOIN role_permissions rp ON rp.role_id = r.id
             GROUP BY r.id
             ORDER BY r.builtin DESC, r.name",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        Ok(rows
            .iter()
            .map(|row| {
                let description: String = row.get("description");
                RoleRecord {
                    id: row.get("id"),
                    name: row.get("name"),
                    description: if description.is_empty() {
                        None
                    } else {
                        Some(description)
                    },
                    builtin: row.get("builtin"),
                    permissions: row.get("perms"),
                }
            })
            .collect())
    }

    async fn permissions_for_roles(&self, roles: &[String]) -> DomainResult<Vec<String>> {
        if roles.is_empty() {
            return Ok(vec![]);
        }
        let rows = sqlx::query(
            "SELECT DISTINCT rp.permission
             FROM role_permissions rp
             JOIN roles r ON r.id = rp.role_id
             WHERE r.name = ANY($1)",
        )
        .bind(roles)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| r.get::<String, _>("permission"))
            .collect())
    }
}
