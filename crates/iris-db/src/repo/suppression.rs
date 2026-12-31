//! The durable suppression list, which is the source of truth (spec 009). Every
//! change marks the address in the same transaction, so the Redis lookup can be
//! brought up to date now or later (see [`super::suppression_sync`]).

use async_trait::async_trait;
use iris_core::entity::SuppressionEntry;
use iris_core::model::{Page, Pagination};
use iris_core::repo::{NewSuppression, SuppressionRepository, SUPPRESSION_SOURCE_MANUAL};
use iris_core::DomainResult;
use iris_redis::SuppressionCache;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;
use super::suppression_sync::sync_now;

#[derive(Debug, Clone)]
pub struct PgSuppressionRepository {
    pub(super) pool: PgPool,
    /// The SMTP-time lookup. Absent in deployments without Redis.
    cache: Option<SuppressionCache>,
}

impl PgSuppressionRepository {
    #[must_use]
    pub fn new(pool: PgPool, cache: Option<SuppressionCache>) -> Self {
        Self { pool, cache }
    }
}

pub(super) fn row_to_suppression(r: &sqlx::postgres::PgRow) -> SuppressionEntry {
    SuppressionEntry {
        id: r.get("id"),
        address: r.get("address"),
        mailclass: r.get("mailclass"),
        reason: r.get("reason"),
        source: r.get("source"),
        expires_at: r.get("expires_at"),
        created_at: r.get("created_at"),
    }
}

/// Store a suppression and mark its address, inside the caller's transaction.
/// Returns the entry now in force, which may be an existing one.
pub(super) async fn store(
    conn: &mut PgConnection,
    new: &NewSuppression,
) -> DomainResult<SuppressionEntry> {
    let entry = if new.source == SUPPRESSION_SOURCE_MANUAL {
        store_manual(conn, new).await?
    } else {
        store_automatic(conn, new).await?
    };
    mark(conn, &entry.address).await?;
    Ok(entry)
}

/// A TTL of 0 (or none) never expires.
fn expiry(new: &NewSuppression) -> Option<chrono::DateTime<chrono::Utc>> {
    let secs = new.ttl_secs.filter(|&s| s > 0)?;
    let ttl = chrono::Duration::try_seconds(i64::try_from(secs).ok()?)?;
    chrono::Utc::now().checked_add_signed(ttl)
}

/// The operator's word is final: replace whatever is there.
async fn store_manual(
    conn: &mut PgConnection,
    new: &NewSuppression,
) -> DomainResult<SuppressionEntry> {
    let row = sqlx::query(
        "INSERT INTO suppression_entries (address, mailclass, reason, source, expires_at)
         VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (address, mailclass) DO UPDATE
           SET reason = EXCLUDED.reason, source = EXCLUDED.source, expires_at = EXCLUDED.expires_at
         RETURNING *",
    )
    .bind(&new.address)
    .bind(&new.mailclass)
    .bind(&new.reason)
    .bind(&new.source)
    .bind(expiry(new))
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(row_to_suppression(&row))
}

/// Never shorten, replace or relabel an active entry that is manual or lasts at
/// least as long (FR-005). An expired entry is replaced whoever made it.
async fn store_automatic(
    conn: &mut PgConnection,
    new: &NewSuppression,
) -> DomainResult<SuppressionEntry> {
    // Keep the spelling: kumod looks up exactly what the client wrote.
    let address = new.address.trim();
    let changed = sqlx::query(
        "INSERT INTO suppression_entries AS cur (address, mailclass, reason, source, expires_at)
         VALUES ($1,$2,$3,$4,$5)
         ON CONFLICT (address, mailclass) DO UPDATE
           SET reason = EXCLUDED.reason, source = EXCLUDED.source,
               expires_at = EXCLUDED.expires_at,
               created_at = CASE WHEN cur.expires_at <= now() THEN now() ELSE cur.created_at END
           WHERE cur.expires_at <= now()
              OR (cur.source <> $6 AND cur.expires_at IS NOT NULL
                  AND (EXCLUDED.expires_at IS NULL OR EXCLUDED.expires_at > cur.expires_at))
         RETURNING *",
    )
    .bind(address)
    .bind(&new.mailclass)
    .bind(&new.reason)
    .bind(&new.source)
    .bind(expiry(new))
    .bind(SUPPRESSION_SOURCE_MANUAL)
    .fetch_optional(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    if let Some(row) = changed {
        return Ok(row_to_suppression(&row));
    }
    // The conflicting row is locked by the statement above, so it is still there.
    let row =
        sqlx::query("SELECT * FROM suppression_entries WHERE address = $1 AND mailclass = $2")
            .bind(address)
            .bind(&new.mailclass)
            .fetch_one(conn)
            .await
            .map_err(map_sqlx)?;
    Ok(row_to_suppression(&row))
}

/// Record that the lookup for `address` may be out of date.
async fn mark(conn: &mut PgConnection, address: &str) -> DomainResult<()> {
    sqlx::query(
        "INSERT INTO suppression_cache_sync (address) VALUES ($1)
         ON CONFLICT (address) DO UPDATE SET version = EXCLUDED.version, marked_at = now()",
    )
    .bind(address)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

#[async_trait]
impl SuppressionRepository for PgSuppressionRepository {
    async fn upsert(&self, new: NewSuppression) -> DomainResult<SuppressionEntry> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let entry = store(&mut tx, &new).await?;
        tx.commit().await.map_err(map_sqlx)?;
        sync_now(&self.pool, self.cache.as_ref(), &entry.address).await;
        Ok(entry)
    }

    async fn list(&self, page: Pagination) -> DomainResult<Page<SuppressionEntry>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM suppression_entries")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");
        let rows = sqlx::query(
            "SELECT * FROM suppression_entries ORDER BY created_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(Page {
            items: rows.iter().map(row_to_suppression).collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let deleted: Option<String> =
            sqlx::query_scalar("DELETE FROM suppression_entries WHERE id = $1 RETURNING address")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        if let Some(address) = &deleted {
            mark(&mut tx, address).await?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        if let Some(address) = &deleted {
            sync_now(&self.pool, self.cache.as_ref(), address).await;
        }
        Ok(())
    }

    async fn is_suppressed(&self, address: &str) -> DomainResult<bool> {
        // Cache-first (SMTP-time path), DB fallback for the durable answer.
        if let Some(cache) = &self.cache {
            if cache.is_suppressed(address).await.unwrap_or(false) {
                return Ok(true);
            }
        }
        // An entry `@domain` stands for every address of the domain (spec 037).
        let r = sqlx::query(
            "SELECT 1 FROM suppression_entries
             WHERE (address = $1 OR (position('@' in $1) > 1
                                     AND address = '@' || lower(split_part($1, '@', 2))))
               AND (expires_at IS NULL OR expires_at > now()) LIMIT 1",
        )
        .bind(address)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(r.is_some())
    }
}
