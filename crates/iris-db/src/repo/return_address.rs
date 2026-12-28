//! The secret for signed return addresses (spec 026).

use async_trait::async_trait;
use iris_core::{DomainResult, ReturnAddressSecretRepository};
use sqlx::PgPool;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgReturnAddressSecretRepository {
    pool: PgPool,
}

impl PgReturnAddressSecretRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ReturnAddressSecretRepository for PgReturnAddressSecretRepository {
    async fn get(&self) -> DomainResult<Option<String>> {
        sqlx::query_scalar("SELECT secret_enc FROM return_address_secret WHERE id = 1")
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)
    }

    async fn get_or_insert(&self, candidate: &str) -> DomainResult<String> {
        // Another node may be first. The no-op update makes its row visible here.
        sqlx::query_scalar(
            "INSERT INTO return_address_secret (id, secret_enc) VALUES (1, $1)
             ON CONFLICT (id) DO UPDATE SET secret_enc = return_address_secret.secret_enc
             RETURNING secret_enc",
        )
        .bind(candidate)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)
    }
}
