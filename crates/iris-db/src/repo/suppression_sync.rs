//! Keeps the Redis suppression lookup equal to the durable list (spec 009
//! D2/D3).
//!
//! A marker says "this address may be out of date", not what changed. Applying
//! one means reading the current durable state and writing exactly that, so
//! repeats, reordering and several nodes are harmless. An advisory lock makes
//! sure only one node applies changes at a time; otherwise a slow node could
//! overwrite a newer state it never saw.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::repo::SuppressionProjection;
use iris_core::{DomainError, DomainResult};
use iris_redis::cache::{ActiveSuppression, ScannedSuppression, SuppressionKeys};
use iris_redis::SuppressionCache;
use sqlx::{PgConnection, PgPool, Row};

use super::map_sqlx;

/// Addresses applied per transaction.
const BATCH: i64 = 500;

/// Applies outstanding suppression changes to Redis.
#[derive(Debug, Clone)]
pub struct PgSuppressionSync {
    pool: PgPool,
    cache: SuppressionCache,
}

impl PgSuppressionSync {
    #[must_use]
    pub fn new(pool: PgPool, cache: SuppressionCache) -> Self {
        Self { pool, cache }
    }

    /// Copy suppressions that exist only in Redis into the durable list. Every
    /// node must be read completely, or the import stays unfinished.
    async fn import(&self) -> DomainResult<()> {
        let nodes = self.cache.nodes().await?;
        let mut imported = 0;
        for node in &nodes {
            let mut cursor = 0;
            loop {
                let page = self.cache.scan(node, cursor).await?;
                imported += import_page(&self.pool, &page.entries).await?;
                cursor = page.next;
                if cursor == 0 {
                    break;
                }
            }
        }
        if self.cache.nodes().await? != nodes {
            return Err(DomainError::dependency(
                "suppression import: the Redis cluster changed during the scan; it will be repeated",
            ));
        }
        sqlx::query(
            "UPDATE suppression_import SET
                 repeated_at = CASE WHEN completed_at IS NOT NULL THEN now() END,
                 completed_at = COALESCE(completed_at, now())",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        tracing::info!(imported, "imported suppressions kept only in Redis");
        Ok(())
    }

    /// Apply every outstanding marker, batch by batch.
    async fn drain(&self) -> DomainResult<u64> {
        let mut total = 0;
        loop {
            let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
            let applied = apply_batch(&mut tx, &self.cache, None).await?;
            tx.commit().await.map_err(map_sqlx)?;
            total += applied;
            if applied < BATCH as u64 {
                return Ok(total);
            }
        }
    }

    /// Mark the whole active list, after Redis lost its data.
    async fn mark_all_active(&self) -> DomainResult<()> {
        let marked = sqlx::query(
            "INSERT INTO suppression_cache_sync (address)
             SELECT DISTINCT address FROM suppression_entries
             WHERE expires_at IS NULL OR expires_at > now()
             ON CONFLICT (address) DO UPDATE SET version = EXCLUDED.version",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        tracing::info!(
            count = marked.rows_affected(),
            "filling the suppression lookup"
        );
        Ok(())
    }
}

#[async_trait]
impl SuppressionProjection for PgSuppressionSync {
    async fn sync_pending(&self) -> DomainResult<u64> {
        // Held until the end of the cycle; released by the server if we die.
        let mut guard = self.pool.begin().await.map_err(map_sqlx)?;
        if !try_lock(&mut guard).await? {
            return Ok(0); // another node is at it
        }
        // A failed import must not hold back new suppressions, so its error is
        // reported only after the rest of the cycle.
        let import = if import_due(&mut guard).await? {
            self.import().await
        } else {
            Ok(())
        };
        let seeded = self.cache.is_seeded().await?;
        if !seeded {
            self.mark_all_active().await?;
        }
        let applied = self.drain().await?;
        if !seeded {
            self.cache.mark_seeded().await?;
        }
        guard.commit().await.map_err(map_sqlx)?;
        import.map(|()| applied)
    }
}

/// Bring one address up to date right after a change. Best effort: if Redis is
/// away or another node holds the lock, the marker stays for the sync worker.
pub(super) async fn sync_now(pool: &PgPool, cache: Option<&SuppressionCache>, address: &str) {
    let Some(cache) = cache else { return };
    let attempt = async {
        let mut tx = pool.begin().await.map_err(map_sqlx)?;
        if try_lock(&mut tx).await? {
            apply_batch(&mut tx, cache, Some(address)).await?;
        }
        tx.commit().await.map_err(map_sqlx)
    };
    if let Err(e) = attempt.await {
        tracing::warn!("suppression lookup not updated yet, will be retried: {e}");
    }
}

/// Become the only node applying changes, until the transaction ends. Scoped to
/// the schema so that test databases do not block each other.
async fn try_lock(conn: &mut PgConnection) -> DomainResult<bool> {
    sqlx::query_scalar(
        "SELECT pg_try_advisory_xact_lock(hashtextextended(current_schema() || ':suppression-sync', 0))",
    )
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)
}

async fn import_due(conn: &mut PgConnection) -> DomainResult<bool> {
    sqlx::query_scalar(
        "SELECT completed_at IS NULL
                OR (repeated_at IS NULL AND completed_at < now() - interval '24 hours')
         FROM suppression_import WHERE id = 1",
    )
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)
}

/// Apply one batch, or just `only`. Until the import has completed, keys are
/// written but never removed: a key without a row may not be imported yet.
async fn apply_batch(
    conn: &mut PgConnection,
    cache: &SuppressionCache,
    only: Option<&str>,
) -> DomainResult<u64> {
    // Markers first, state second: a change in between keeps its newer marker.
    let markers: Vec<(String, i64)> = sqlx::query_as(
        "SELECT m.address, m.version FROM suppression_cache_sync m
         WHERE ($1::text IS NULL OR m.address = $1)
           AND ((SELECT completed_at IS NOT NULL FROM suppression_import WHERE id = 1)
                OR EXISTS (SELECT 1 FROM suppression_entries s
                           WHERE lower(s.address) = lower(m.address)
                             AND (s.expires_at IS NULL OR s.expires_at > now())))
         ORDER BY m.marked_at LIMIT $2",
    )
    .bind(only)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    if markers.is_empty() {
        return Ok(0);
    }
    let (addresses, versions): (Vec<String>, Vec<i64>) = markers.into_iter().unzip();

    let changes = wanted_state(conn, &addresses).await?;
    cache.apply(&changes).await?;

    sqlx::query(
        "DELETE FROM suppression_cache_sync c
         USING unnest($1::text[], $2::bigint[]) AS done(address, version)
         WHERE c.address = done.address AND c.version = done.version",
    )
    .bind(&addresses)
    .bind(&versions)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(addresses.len() as u64)
}

/// What Redis should hold for each address. An address is blocked as long as any
/// of its entries (mail classes, spellings) is active, until the last expires.
async fn wanted_state(
    conn: &mut PgConnection,
    addresses: &[String],
) -> DomainResult<Vec<SuppressionKeys>> {
    let rows = sqlx::query(
        "SELECT m.address AS marked, s.address, s.reason, s.expires_at
         FROM unnest($1::text[]) AS m(address)
         JOIN suppression_entries s ON lower(s.address) = lower(m.address)
         WHERE s.expires_at IS NULL OR s.expires_at > now()
         ORDER BY s.expires_at DESC NULLS FIRST",
    )
    .bind(addresses)
    .fetch_all(conn)
    .await
    .map_err(map_sqlx)?;

    let now = Utc::now();
    let mut active: BTreeMap<String, (BTreeSet<String>, ActiveSuppression)> = BTreeMap::new();
    for row in &rows {
        let expires_at: Option<DateTime<Utc>> = row.get("expires_at");
        // Longest-lasting first, so the first row of an address decides.
        let (spellings, _) = active.entry(row.get("marked")).or_insert_with(|| {
            let state = ActiveSuppression {
                reason: row.get("reason"),
                ttl_secs: expires_at.map(|t| u64::try_from((t - now).num_seconds()).unwrap_or(0)),
            };
            (BTreeSet::new(), state)
        });
        spellings.insert(row.get("address"));
    }

    Ok(addresses
        .iter()
        .flat_map(|address| {
            let (stored, state) = match active.remove(address) {
                Some((stored, state)) => (stored, Some(state)),
                None => (BTreeSet::new(), None),
            };
            // A listed address is blocked as written and in lowercase. The marked
            // spelling itself may be the one that was just removed.
            let lower = address.to_lowercase();
            let blocked: BTreeSet<String> = match state {
                Some(_) => stored.into_iter().chain([lower.clone()]).collect(),
                None => BTreeSet::new(),
            };
            let removed = BTreeSet::from([address.clone(), lower])
                .difference(&blocked)
                .cloned()
                .collect();
            [
                SuppressionKeys {
                    addresses: blocked.into_iter().collect(),
                    active: state,
                },
                SuppressionKeys {
                    addresses: removed,
                    active: None,
                },
            ]
        })
        .collect())
}

/// Insert the entries that the durable list does not know. An address with a
/// marker is skipped: its Redis key is already known to be out of date, for
/// example because an operator just removed it. A lowercase key is also skipped
/// if it belongs to an entry or marker in another spelling (see `wanted_state`). A scan may repeat a key.
async fn import_page(pool: &PgPool, entries: &[ScannedSuppression]) -> DomainResult<u64> {
    if entries.is_empty() {
        return Ok(0);
    }
    let addresses: Vec<&str> = entries.iter().map(|e| e.address.as_str()).collect();
    let reasons: Vec<&str> = entries.iter().map(|e| e.reason.as_str()).collect();
    let ttls: Vec<Option<i64>> = entries
        .iter()
        .map(|e| e.ttl_secs.and_then(|t| i64::try_from(t).ok()))
        .collect();
    let done = sqlx::query(
        "INSERT INTO suppression_entries AS cur (address, reason, source, expires_at)
         SELECT DISTINCT ON (k.address) k.address, k.reason, 'log-import', now() + k.ttl * interval '1 second'
         FROM unnest($1::text[], $2::text[], $3::bigint[]) AS k(address, reason, ttl)
         WHERE NOT EXISTS (SELECT 1 FROM suppression_cache_sync m
                           WHERE lower(m.address) = lower(k.address)
                             AND k.address IN (m.address, lower(m.address)))
           AND NOT EXISTS (SELECT 1 FROM suppression_entries s
                           WHERE lower(s.address) = lower(k.address)
                             AND k.address IN (s.address, lower(s.address))
                             AND (s.expires_at IS NULL OR s.expires_at > now()))
         ON CONFLICT (address, mailclass) DO UPDATE
           SET reason = EXCLUDED.reason, source = EXCLUDED.source,
               expires_at = EXCLUDED.expires_at, created_at = now()
           WHERE cur.expires_at <= now()",
    )
    .bind(&addresses)
    .bind(&reasons)
    .bind(&ttls)
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(done.rows_affected())
}
