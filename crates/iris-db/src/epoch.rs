//! Postgres-backed fencing epoch for cluster config-apply (spec 002-cluster-ha
//! research D4). Implements [`iris_cluster::EpochStore`] over the monotonic
//! `config_state.epoch` column: a compare-and-set that only ever moves the epoch
//! forward, so a deposed leader running with an older Raft term is fenced out
//! even if it passed the in-memory `is_leader()` check moments before.

use async_trait::async_trait;
use iris_cluster::EpochStore;
use iris_core::DomainError;
use sqlx::PgPool;

use crate::repo::map_sqlx;

/// `config_state.epoch`-backed [`EpochStore`].
#[derive(Clone)]
pub struct PgEpochStore {
    pool: PgPool,
}

impl std::fmt::Debug for PgEpochStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgEpochStore").finish_non_exhaustive()
    }
}

impl PgEpochStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl EpochStore for PgEpochStore {
    async fn compare_and_set(&self, new_epoch: u64) -> Result<bool, DomainError> {
        // A term that overflows i64 would otherwise clamp to i64::MAX and fence
        // every later apply forever; fail loudly instead (security review LOW-1).
        let n = i64::try_from(new_epoch)
            .map_err(|_| DomainError::dependency(format!("epoch {new_epoch} exceeds i64")))?;
        // Accept only a non-decreasing epoch; a stale (older-term) leader's
        // WHERE clause matches no row, so it is fenced (rows_affected == 0).
        let res = sqlx::query("UPDATE config_state SET epoch = $1 WHERE id = 1 AND epoch <= $1")
            .bind(n)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(res.rows_affected() > 0)
    }

    async fn current(&self) -> Result<u64, DomainError> {
        let row: (i64,) = sqlx::query_as("SELECT epoch FROM config_state WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        u64::try_from(row.0)
            .map_err(|_| DomainError::dependency(format!("negative stored epoch {}", row.0)))
    }
}
