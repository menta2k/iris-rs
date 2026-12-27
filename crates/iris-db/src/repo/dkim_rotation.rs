//! Second DKIM keys (spec 018). Private keys are encrypted by the caller and never read here;
//! those that nodes need come from `DkimRepository::signing_material`.

use async_trait::async_trait;
use iris_core::dkim_rotation::{DkimRotation, RotationState};
use iris_core::{DkimRotationRepository, DomainError, DomainResult};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgDkimRotationRepository {
    pool: PgPool,
}

impl PgDkimRotationRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn expect_one(rows: u64, message: &str) -> DomainResult<()> {
    if rows == 0 {
        return Err(DomainError::conflict(message));
    }
    Ok(())
}

#[async_trait]
impl DkimRotationRepository for PgDkimRotationRepository {
    async fn list(&self) -> DomainResult<Vec<DkimRotation>> {
        let rows = sqlx::query(
            "SELECT r.domain_id, d.domain, r.selector, r.public_key, r.state, r.old_selector,
                    r.created_at, r.switched_at
             FROM dkim_rotations r JOIN dkim_domains d ON d.id = r.domain_id ORDER BY d.domain",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| DkimRotation {
                domain_id: r.get("domain_id"),
                domain: r.get("domain"),
                selector: r.get("selector"),
                public_key: r.get("public_key"),
                state: match r.get("state") {
                    "pending" => RotationState::Pending,
                    "switched" => RotationState::Switched,
                    _ => RotationState::Retired,
                },
                old_selector: r.get("old_selector"),
                created_at: r.get("created_at"),
                switched_at: r.get("switched_at"),
            })
            .collect())
    }

    async fn start(
        &self,
        domain_id: Uuid,
        selector: &str,
        private_key_enc: &str,
        public_key: &str,
    ) -> DomainResult<()> {
        let done = sqlx::query(
            "INSERT INTO dkim_rotations AS r (domain_id, selector, private_key, public_key)
             SELECT id, $2, $3, $4 FROM dkim_domains WHERE id = $1 AND lower(selector) <> lower($2)
             ON CONFLICT (domain_id) DO UPDATE SET selector = EXCLUDED.selector,
                 private_key = EXCLUDED.private_key, public_key = EXCLUDED.public_key,
                 state = 'pending', old_selector = NULL, created_at = now(), switched_at = NULL
                 WHERE r.state = 'retired'",
        )
        .bind(domain_id)
        .bind(selector)
        .bind(private_key_enc)
        .bind(public_key)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        expect_one(
            done.rows_affected(),
            "the key of this domain is being replaced already, or the selector is the current one",
        )
    }

    async fn switch(&self, domain_id: Uuid, selector: &str, public_key: &str) -> DomainResult<()> {
        // All parts see the rows as they were before, so the keys change places.
        let done = sqlx::query(
            "WITH new AS (
                 SELECT * FROM dkim_rotations
                 WHERE domain_id = $1 AND selector = $2 AND public_key = $3 AND state = 'pending'
                 FOR UPDATE),
             old AS (SELECT d.* FROM dkim_domains d JOIN new ON new.domain_id = d.id FOR UPDATE OF d),
             used AS (
                 UPDATE dkim_domains d SET selector = new.selector, private_key = new.private_key,
                     public_key = new.public_key, updated_at = now()
                 FROM new WHERE d.id = new.domain_id)
             UPDATE dkim_rotations r SET private_key = old.private_key,
                 public_key = old.public_key, old_selector = old.selector, state = 'switched',
                 switched_at = now()
             FROM old WHERE r.domain_id = old.id",
        )
        .bind(domain_id)
        .bind(selector)
        .bind(public_key)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        expect_one(done.rows_affected(), "this key is not waiting any more")
    }

    async fn retire(&self, domain_id: Uuid) -> DomainResult<()> {
        let done = sqlx::query(
            "WITH retired AS (
                 UPDATE dkim_rotations SET state = 'retired', private_key = NULL
                 WHERE domain_id = $1 AND state = 'switched' RETURNING domain_id, old_selector)
             INSERT INTO dkim_deleted_keys (domain, selector)
             SELECT d.domain, r.old_selector FROM retired r JOIN dkim_domains d ON d.id = r.domain_id
             ON CONFLICT (domain, selector) DO UPDATE SET deleted_at = now()",
        )
        .bind(domain_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        expect_one(done.rows_affected(), "there is no old key to delete")
    }

    async fn nodes_using(&self, domain: &str, selector: &str) -> DomainResult<Vec<String>> {
        sqlx::query_scalar(
            "SELECT node_id FROM cluster_nodes
             WHERE EXISTS (SELECT 1 FROM worker_status w WHERE w.node_id = cluster_nodes.node_id
                           AND w.heartbeat_at > now() - interval '1 day')
               AND adopted_snapshot -> 'dkim_signers'
                   @> jsonb_build_array(jsonb_build_object('domain', $1::text, 'selector', $2::text))
             ORDER BY node_id",
        )
        .bind(domain)
        .bind(selector)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn deleted_keys(&self) -> DomainResult<Vec<(String, String)>> {
        sqlx::query_as(
            "SELECT domain, selector FROM dkim_deleted_keys k
             WHERE NOT EXISTS (
                 SELECT 1 FROM dkim_domains d LEFT JOIN dkim_rotations r ON r.domain_id = d.id
                 WHERE d.domain = k.domain AND (d.selector = k.selector
                    OR (r.state = 'switched' AND r.old_selector = k.selector)))
             ORDER BY domain, selector",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    async fn remove(&self, domain_id: Uuid) -> DomainResult<()> {
        let done = sqlx::query(
            "DELETE FROM dkim_rotations WHERE domain_id = $1 AND state IN ('pending', 'retired')",
        )
        .bind(domain_id)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        expect_one(done.rows_affected(), "there is nothing to discard")
    }
}
