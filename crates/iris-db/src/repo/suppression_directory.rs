//! Searching the suppression list, explaining an entry, and importing and exporting whole
//! lists (spec 018).

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iris_core::entity::SuppressionEntry;
use iris_core::model::{Page, Pagination};
use iris_core::suppression_import::ImportRow;
use iris_core::suppression_list::{
    ImportCounts, RecentResult, RuleBounces, SoftBounces, SuppressionCause, SuppressionLookup,
    SUPPRESSION_SOURCE_IMPORT,
};
use iris_core::{DomainResult, SuppressionDirectory, SuppressionFilter};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;
use super::suppression::{row_to_suppression, PgSuppressionRepository};

/// Lines sent to the database at once.
const UPLOAD_BATCH: usize = 10_000;
/// How long before an entry its cause can have been, and how far recent results go back.
const LOOK_BACK_DAYS: i64 = 7;
const RECENT_RESULTS: i64 = 10;

/// `$1` part of an address, `$2` source, `$3` active or expired, `$4` part of the reason.
const FILTER: &str = "($1 = '' OR lower(address) LIKE $1)
    AND ($2 = '' OR source = $2)
    AND ($3::boolean IS NULL OR (expires_at IS NULL OR expires_at > now()) = $3)
    AND ($4 = '' OR lower(reason) LIKE $4)";

/// For `LIKE`. Empty without a search.
fn like(search: &str) -> String {
    let search = search.trim().to_lowercase();
    if search.is_empty() {
        return search;
    }
    let escaped = search
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

#[async_trait]
impl SuppressionDirectory for PgSuppressionRepository {
    async fn search(
        &self,
        filter: &SuppressionFilter,
        page: Pagination,
    ) -> DomainResult<Page<SuppressionEntry>> {
        let p = page.clamped();
        let pattern = like(&filter.search);
        let total: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM suppression_entries WHERE {FILTER}"
        ))
        .bind(&pattern)
        .bind(&filter.source)
        .bind(filter.active)
        .bind(like(&filter.reason))
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        // With few hits, walking the list from the newest entry would read nearly all of
        // it, so the hits are found first.
        let hits = if pattern.is_empty() {
            ""
        } else {
            "MATERIALIZED"
        };
        let rows = sqlx::query(&format!(
            "WITH hit AS {hits} (SELECT * FROM suppression_entries WHERE {FILTER})
             SELECT * FROM hit ORDER BY created_at DESC, id LIMIT $5 OFFSET $6"
        ))
        .bind(&pattern)
        .bind(&filter.source)
        .bind(filter.active)
        .bind(like(&filter.reason))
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

    async fn lookup(&self, address: &str, with_mail: bool) -> DomainResult<SuppressionLookup> {
        let rows = sqlx::query(
            "SELECT * FROM suppression_entries
             WHERE lower(address) = lower($1)
                OR (position('@' in $1) > 1
                    AND lower(address) = '@' || lower(split_part($1, '@', 2)))
             ORDER BY (expires_at IS NULL OR expires_at > now()) DESC,
                      expires_at DESC NULLS FIRST, id",
        )
        .bind(address)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let entries: Vec<_> = rows.iter().map(row_to_suppression).collect();
        let soft = sqlx::query(
            "SELECT count, last_at FROM soft_bounce_counters WHERE address = lower($1)",
        )
        .bind(address)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let counted = sqlx::query(
            "SELECT r.pattern, r.min_attempts, c.count, c.last_at
             FROM bounce_rule_counters c JOIN bounce_rules r ON r.id = c.rule_id
             WHERE c.address = lower($1) ORDER BY r.position",
        )
        .bind(address)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let (cause, recent) = match entries.first() {
            _ if !with_mail => (None, vec![]),
            Some(entry) => (
                cause(&self.pool, entry).await?,
                recent(&self.pool, address).await?,
            ),
            None => (None, recent(&self.pool, address).await?),
        };
        Ok(SuppressionLookup {
            entries,
            cause,
            soft_bounces: soft.map(|r| SoftBounces {
                count: r.get("count"),
                last_at: r.get("last_at"),
            }),
            rule_bounces: counted
                .iter()
                .map(|r| RuleBounces {
                    pattern: r.get("pattern"),
                    count: r.get("count"),
                    limit: r.get("min_attempts"),
                    last_at: r.get("last_at"),
                })
                .collect(),
            recent,
        })
    }

    async fn import(&self, rows: Vec<ImportRow>, replace: bool) -> DomainResult<ImportCounts> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // Two imports at once would wait for each other's rows.
        sqlx::query(
            "SELECT pg_advisory_xact_lock(
                 hashtextextended(current_schema() || ':suppression-import', 0))",
        )
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        upload(&mut tx, &rows).await?;
        let counts = merge(&mut tx, replace).await?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(ImportCounts {
            unchanged: (rows.len() as u64).saturating_sub(counts.added + counts.updated),
            ..counts
        })
    }

    async fn export(
        &self,
        filter: &SuppressionFilter,
        after: Option<Uuid>,
        limit: i64,
    ) -> DomainResult<Vec<SuppressionEntry>> {
        let rows = sqlx::query(&format!(
            "SELECT * FROM suppression_entries
             WHERE {FILTER} AND id > $5 ORDER BY id LIMIT $6"
        ))
        .bind(like(&filter.search))
        .bind(&filter.source)
        .bind(filter.active)
        .bind(like(&filter.reason))
        .bind(after.unwrap_or(Uuid::nil()))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_suppression).collect())
    }
}

/// The last event before the entry that can have led to it, or else the first after it: an
/// entry that something else made last longer keeps its time. The limits are values, so that
/// only the days in question are read.
async fn cause(pool: &PgPool, entry: &SuppressionEntry) -> DomainResult<Option<SuppressionCause>> {
    let sql = match entry.source.as_str() {
        "log" => {
            "SELECT occurred_at, type AS kind,
                    coalesce(nullif(response, ''), diagnostic, '') AS response
             FROM mail_records
             WHERE lower(recipient) = lower($1) AND occurred_at BETWEEN $2 AND $4
               AND type IN ('Bounce', 'Expiration')
             ORDER BY occurred_at > $3, abs(extract(epoch FROM occurred_at - $3)) LIMIT 1"
        }
        "dsn" => {
            "SELECT occurred_at, 'Bounce message' AS kind, coalesce(diagnostic, '') AS response
             FROM dsn_messages
             WHERE lower(recipient) = lower($1) AND occurred_at BETWEEN $2 AND $4
             ORDER BY occurred_at > $3, abs(extract(epoch FROM occurred_at - $3)) LIMIT 1"
        }
        "fbl" => {
            "SELECT occurred_at, 'Complaint' AS kind, coalesce(feedback_type, '') AS response
             FROM feedback_reports
             WHERE lower(original_rcpt) = lower($1) AND occurred_at BETWEEN $2 AND $4
             ORDER BY occurred_at > $3, abs(extract(epoch FROM occurred_at - $3)) LIMIT 1"
        }
        _ => return Ok(None),
    };
    let row = sqlx::query(sql)
        .bind(&entry.address)
        .bind(entry.created_at - Duration::days(LOOK_BACK_DAYS))
        .bind(entry.created_at + Duration::minutes(1))
        .bind(Utc::now() + Duration::minutes(1))
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(row.map(|r| {
        let (kind, response): (String, String) = (r.get("kind"), r.get("response"));
        SuppressionCause {
            at: r.get("occurred_at"),
            // The whole bounce message is stored; what counts is this.
            response: if entry.source == "dsn" {
                iris_core::dsn_failure_text(&response)
            } else {
                response
            },
            kind,
        }
    }))
}

async fn recent(pool: &PgPool, address: &str) -> DomainResult<Vec<RecentResult>> {
    let since: DateTime<Utc> = Utc::now() - Duration::days(LOOK_BACK_DAYS);
    let rows = sqlx::query(
        "SELECT occurred_at, type, coalesce(nullif(response, ''), diagnostic, '') AS response
         FROM mail_records WHERE lower(recipient) = lower($1) AND occurred_at > $2
         ORDER BY occurred_at DESC LIMIT $3",
    )
    .bind(address)
    .bind(since)
    .bind(RECENT_RESULTS)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows
        .iter()
        .map(|r| RecentResult {
            at: r.get("occurred_at"),
            kind: r.get("type"),
            response: r.get("response"),
        })
        .collect())
}

async fn upload(conn: &mut PgConnection, rows: &[ImportRow]) -> DomainResult<()> {
    sqlx::query(
        "CREATE TEMP TABLE suppression_upload
             (address text, mailclass text, reason text, expires_at timestamptz) ON COMMIT DROP",
    )
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    for batch in rows.chunks(UPLOAD_BATCH) {
        let text = |f: fn(&ImportRow) -> &str| batch.iter().map(f).collect::<Vec<_>>();
        sqlx::query(
            "INSERT INTO suppression_upload
             SELECT * FROM unnest($1::text[], $2::text[], $3::text[], $4::timestamptz[])",
        )
        .bind(text(|r| &r.address))
        .bind(text(|r| &r.mailclass))
        .bind(text(|r| &r.reason))
        .bind(batch.iter().map(|r| r.expires_at).collect::<Vec<_>>())
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    }
    sqlx::query("ANALYZE suppression_upload")
        .execute(conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// An address that is known in another spelling is the same address.
async fn merge(conn: &mut PgConnection, replace: bool) -> DomainResult<ImportCounts> {
    let row = sqlx::query(
        "WITH updated AS (
             UPDATE suppression_entries s
             SET reason = u.reason, source = $2, expires_at = u.expires_at,
                 created_at = CASE WHEN s.expires_at <= now() THEN now() ELSE s.created_at END
             FROM suppression_upload u
             WHERE lower(s.address) = lower(u.address) AND s.mailclass = u.mailclass
               AND (s.expires_at <= now()
                    OR ($1 AND (s.expires_at IS DISTINCT FROM u.expires_at OR s.reason <> u.reason))
                    OR (NOT $1 AND s.source <> 'manual' AND s.expires_at IS NOT NULL
                        AND (u.expires_at IS NULL OR u.expires_at > s.expires_at)))
             RETURNING s.address, lower(s.address) AS same, s.mailclass),
         added AS (
             INSERT INTO suppression_entries (address, mailclass, reason, source, expires_at)
             SELECT u.address, u.mailclass, u.reason, $2, u.expires_at FROM suppression_upload u
             WHERE NOT EXISTS (SELECT 1 FROM suppression_entries s
                               WHERE lower(s.address) = lower(u.address)
                                 AND s.mailclass = u.mailclass)
             ORDER BY u.address
             ON CONFLICT (address, mailclass) DO NOTHING
             RETURNING address),
         marked AS (
             INSERT INTO suppression_cache_sync (address)
             SELECT address FROM updated UNION SELECT address FROM added ORDER BY 1
             ON CONFLICT (address) DO UPDATE SET version = EXCLUDED.version, marked_at = now())
         SELECT (SELECT count(*) FROM added) AS added,
                (SELECT count(*) FROM (SELECT DISTINCT same, mailclass FROM updated) d) AS updated",
    )
    .bind(replace)
    .bind(SUPPRESSION_SOURCE_IMPORT)
    .fetch_one(conn)
    .await
    .map_err(map_sqlx)?;
    let count = |name| u64::try_from(row.get::<i64, _>(name)).unwrap_or(0);
    Ok(ImportCounts {
        added: count("added"),
        updated: count("updated"),
        unchanged: 0,
    })
}
