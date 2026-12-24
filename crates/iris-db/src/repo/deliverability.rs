//! Deliverability persistence (US4): DKIM, suppression (DB mirror + Redis
//! write-through), TLS policy, bounce rules + DSN capture, feedback loops +
//! ARF reports, and DMARC aggregate reports.

use std::time::Duration;

use async_trait::async_trait;
use iris_core::entity::{
    BounceRule, DkimDomain, DmarcRecord, DmarcReport, DsnMessage, FeedbackLoop, FeedbackReport,
    SuppressionEntry, TlsPolicy,
};
use iris_core::model::{Page, Pagination};
use iris_core::repo::{
    BounceRuleRepository, DkimRepository, DmarcRepository, FeedbackRepository, NewDkimDomain,
    NewSuppression, SuppressionRepository, TlsPolicyRepository,
};
use iris_core::{DomainError, DomainResult};
use iris_redis::SuppressionCache;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

// ---------------- DKIM ----------------
#[derive(Debug, Clone)]
pub struct PgDkimRepository {
    pool: PgPool,
}
impl PgDkimRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
fn row_to_dkim(r: &sqlx::postgres::PgRow) -> DkimDomain {
    DkimDomain {
        id: r.get("id"),
        domain: r.get("domain"),
        selector: r.get("selector"),
        public_key: r.get("public_key"),
        enabled: r.get("enabled"),
    }
}
#[async_trait]
impl DkimRepository for PgDkimRepository {
    async fn list(&self) -> DomainResult<Vec<DkimDomain>> {
        let rows = sqlx::query("SELECT * FROM dkim_domains ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_dkim).collect())
    }
    async fn create(&self, n: NewDkimDomain) -> DomainResult<DkimDomain> {
        let r = sqlx::query(
            "INSERT INTO dkim_domains (domain, selector, private_key, public_key)
             VALUES ($1,$2,$3,$4) RETURNING *",
        )
        .bind(&n.domain)
        .bind(&n.selector)
        .bind(&n.private_key_enc)
        .bind(&n.public_key)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_dkim(&r))
    }
    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<DkimDomain> {
        let r = sqlx::query(
            "UPDATE dkim_domains SET enabled=$2, updated_at=now() WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("dkim domain not found"))?;
        Ok(row_to_dkim(&r))
    }
    async fn signing_material(&self) -> DomainResult<Vec<(String, String, String)>> {
        let rows = sqlx::query(
            "SELECT domain, selector, private_key FROM dkim_domains WHERE enabled = true ORDER BY domain",
        )
        .fetch_all(&self.pool).await.map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| (r.get("domain"), r.get("selector"), r.get("private_key")))
            .collect())
    }
}

// ---------------- Suppression (DB mirror + Redis cache) ----------------
#[derive(Clone)]
pub struct PgSuppressionRepository {
    pool: PgPool,
    /// Redis write-through cache for the SMTP-time check. Absent in tests /
    /// Redis-less deployments, where the DB mirror is authoritative.
    cache: Option<SuppressionCache>,
}
impl std::fmt::Debug for PgSuppressionRepository {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgSuppressionRepository")
            .finish_non_exhaustive()
    }
}
impl PgSuppressionRepository {
    #[must_use]
    pub fn new(pool: PgPool, cache: Option<SuppressionCache>) -> Self {
        Self { pool, cache }
    }
}
fn row_to_suppression(r: &sqlx::postgres::PgRow) -> SuppressionEntry {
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
#[async_trait]
impl SuppressionRepository for PgSuppressionRepository {
    async fn upsert(&self, n: NewSuppression) -> DomainResult<SuppressionEntry> {
        // ttl_secs of 0 (or absent) means a permanent entry — no expiry. Only a
        // positive TTL sets an `expires_at`.
        let expires_at = n
            .ttl_secs
            .filter(|&s| s > 0)
            .map(|s| chrono::Utc::now() + chrono::Duration::seconds(s as i64));
        let r = sqlx::query(
            "INSERT INTO suppression_entries (address, mailclass, reason, source, expires_at)
             VALUES ($1,$2,$3,$4,$5)
             ON CONFLICT (address, mailclass) DO UPDATE
               SET reason = EXCLUDED.reason, source = EXCLUDED.source, expires_at = EXCLUDED.expires_at
             RETURNING *",
        )
        .bind(&n.address).bind(&n.mailclass).bind(&n.reason).bind(&n.source).bind(expires_at)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        // Write-through to the SMTP-time cache (best-effort).
        if let Some(cache) = &self.cache {
            if let Err(e) = cache
                .set_suppressed(&n.address, &n.reason, n.ttl_secs.filter(|&s| s > 0))
                .await
            {
                tracing::warn!("suppression cache write failed: {e}");
            }
        }
        Ok(row_to_suppression(&r))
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
        let row = sqlx::query("DELETE FROM suppression_entries WHERE id=$1 RETURNING address")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if let Some(r) = row {
            if let Some(cache) = &self.cache {
                let address: String = r.get("address");
                let _ = cache.remove(&address).await;
            }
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
        let r = sqlx::query(
            "SELECT 1 FROM suppression_entries
             WHERE address = $1 AND (expires_at IS NULL OR expires_at > now()) LIMIT 1",
        )
        .bind(address)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(r.is_some())
    }
}

// ---------------- TLS policy ----------------
#[derive(Debug, Clone)]
pub struct PgTlsPolicyRepository {
    pool: PgPool,
}
impl PgTlsPolicyRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
#[async_trait]
impl TlsPolicyRepository for PgTlsPolicyRepository {
    async fn list(&self) -> DomainResult<Vec<TlsPolicy>> {
        let rows = sqlx::query("SELECT * FROM tls_policies ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| TlsPolicy {
                id: r.get("id"),
                domain: r.get("domain"),
                mode: r.get("mode"),
            })
            .collect())
    }
    async fn upsert(&self, domain: &str, mode: &str) -> DomainResult<TlsPolicy> {
        if !matches!(mode, "require" | "relax" | "disable") {
            return Err(DomainError::validation(
                "tls mode must be require|relax|disable",
            ));
        }
        let r = sqlx::query(
            "INSERT INTO tls_policies (domain, mode) VALUES ($1,$2)
             ON CONFLICT (domain) DO UPDATE SET mode = EXCLUDED.mode, updated_at = now() RETURNING *",
        )
        .bind(domain).bind(mode)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        Ok(TlsPolicy {
            id: r.get("id"),
            domain: r.get("domain"),
            mode: r.get("mode"),
        })
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM tls_policies WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
}

// ---------------- Bounce rules + DSN ----------------
#[derive(Debug, Clone)]
pub struct PgBounceRepository {
    pool: PgPool,
}
impl PgBounceRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
fn row_to_bounce(r: &sqlx::postgres::PgRow) -> BounceRule {
    BounceRule {
        id: r.get("id"),
        pattern: r.get("pattern"),
        classification: r.get("classification"),
        action: r.get("action"),
        min_attempts: r.get("min_attempts"),
        suppress_ttl: r.get("suppress_ttl"),
        builtin: r.get("builtin"),
        enabled: r.get("enabled"),
    }
}
#[async_trait]
impl BounceRuleRepository for PgBounceRepository {
    async fn list(&self) -> DomainResult<Vec<BounceRule>> {
        let rows = sqlx::query("SELECT * FROM bounce_rules ORDER BY classification")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_bounce).collect())
    }
    async fn create(
        &self,
        pattern: &str,
        classification: &str,
        action: &str,
        min_attempts: i32,
        suppress_ttl: Option<i32>,
    ) -> DomainResult<BounceRule> {
        let r = sqlx::query(
            "INSERT INTO bounce_rules (pattern, classification, action, min_attempts, suppress_ttl)
             VALUES ($1,$2,$3,$4,$5) RETURNING *",
        )
        .bind(pattern)
        .bind(classification)
        .bind(action)
        .bind(min_attempts)
        .bind(suppress_ttl)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_bounce(&r))
    }
    async fn set_enabled(&self, id: Uuid, enabled: bool) -> DomainResult<BounceRule> {
        let r = sqlx::query(
            "UPDATE bounce_rules SET enabled=$2, updated_at=now() WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("bounce rule not found"))?;
        Ok(row_to_bounce(&r))
    }
    async fn reset_defaults(&self) -> DomainResult<usize> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        sqlx::query("DELETE FROM bounce_rules WHERE builtin = true")
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let defaults = [
            ("5.1.1", "BadMailbox", "suppress"),
            ("5.2.2", "QuotaIssues", "retry"),
            ("5.7.1", "SpamBlock", "suppress"),
        ];
        for (pattern, classification, action) in defaults {
            sqlx::query(
                "INSERT INTO bounce_rules (pattern, classification, action, min_attempts, builtin)
                 VALUES ($1,$2,$3,1,true)",
            )
            .bind(pattern)
            .bind(classification)
            .bind(action)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        Ok(defaults.len())
    }
    async fn list_dsn(&self, page: Pagination) -> DomainResult<Page<DsnMessage>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM dsn_messages")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");
        let rows =
            sqlx::query("SELECT * FROM dsn_messages ORDER BY occurred_at DESC LIMIT $1 OFFSET $2")
                .bind(p.limit() as i64)
                .bind(p.offset() as i64)
                .fetch_all(&self.pool)
                .await
                .map_err(map_sqlx)?;
        Ok(Page {
            items: rows
                .iter()
                .map(|r| DsnMessage {
                    id: r.get("id"),
                    verp: r.get("verp"),
                    recipient: r.get("recipient"),
                    classification: r.get("classification"),
                    diagnostic: r.get("diagnostic"),
                    occurred_at: r.get("occurred_at"),
                })
                .collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
    async fn record_dsn(
        &self,
        verp: Option<&str>,
        recipient: Option<&str>,
        classification: Option<&str>,
        diagnostic: Option<&str>,
        raw: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO dsn_messages (verp, recipient, classification, diagnostic, raw) VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(verp).bind(recipient).bind(classification).bind(diagnostic).bind(raw)
        .execute(&self.pool).await.map_err(map_sqlx)?;
        Ok(())
    }
}

// ---------------- Feedback loops + ARF ----------------
#[derive(Debug, Clone)]
pub struct PgFeedbackRepository {
    pool: PgPool,
}
impl PgFeedbackRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
fn row_to_loop(r: &sqlx::postgres::PgRow) -> FeedbackLoop {
    FeedbackLoop {
        id: r.get("id"),
        domain: r.get("domain"),
        endpoint: r.get("endpoint"),
        require_verification: r.get("require_verification"),
        verified: r.get("verified"),
    }
}
#[async_trait]
impl FeedbackRepository for PgFeedbackRepository {
    async fn list_loops(&self) -> DomainResult<Vec<FeedbackLoop>> {
        let rows = sqlx::query("SELECT * FROM feedback_loops ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_loop).collect())
    }
    async fn upsert_loop(
        &self,
        domain: &str,
        endpoint: &str,
        require_verification: bool,
    ) -> DomainResult<FeedbackLoop> {
        let r = sqlx::query(
            "INSERT INTO feedback_loops (domain, endpoint, require_verification) VALUES ($1,$2,$3)
             ON CONFLICT (domain) DO UPDATE SET endpoint = EXCLUDED.endpoint,
               require_verification = EXCLUDED.require_verification RETURNING *",
        )
        .bind(domain)
        .bind(endpoint)
        .bind(require_verification)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_loop(&r))
    }
    async fn verify_loop(&self, id: Uuid) -> DomainResult<FeedbackLoop> {
        let r = sqlx::query("UPDATE feedback_loops SET verified = true WHERE id=$1 RETURNING *")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("feedback loop not found"))?;
        Ok(row_to_loop(&r))
    }
    async fn list_reports(&self, page: Pagination) -> DomainResult<Page<FeedbackReport>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM feedback_reports")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");
        let rows = sqlx::query(
            "SELECT * FROM feedback_reports ORDER BY occurred_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(Page {
            items: rows
                .iter()
                .map(|r| FeedbackReport {
                    id: r.get("id"),
                    feedback_type: r.get("feedback_type"),
                    original_rcpt: r.get("original_rcpt"),
                    user_agent: r.get("user_agent"),
                    verified: r.get("verified"),
                    occurred_at: r.get("occurred_at"),
                })
                .collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
    async fn record_report(
        &self,
        feedback_type: Option<&str>,
        original_rcpt: Option<&str>,
        user_agent: Option<&str>,
        verified: bool,
        raw: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO feedback_reports (feedback_type, original_rcpt, user_agent, verified, raw)
             VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(feedback_type)
        .bind(original_rcpt)
        .bind(user_agent)
        .bind(verified)
        .bind(raw)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
}

// ---------------- DMARC ----------------
#[derive(Debug, Clone)]
pub struct PgDmarcRepository {
    pool: PgPool,
}
impl PgDmarcRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
#[async_trait]
impl DmarcRepository for PgDmarcRepository {
    async fn upsert_report(&self, report: &DmarcReport) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "INSERT INTO dmarc_reports (org_name, report_id, domain) VALUES ($1,$2,$3)
             ON CONFLICT (report_id) DO UPDATE SET org_name = EXCLUDED.org_name RETURNING id",
        )
        .bind(&report.org_name)
        .bind(&report.report_id)
        .bind(&report.domain)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let report_id: Uuid = row.get("id");
        sqlx::query("DELETE FROM dmarc_records WHERE report_id = $1")
            .bind(report_id)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        for rec in &report.records {
            sqlx::query(
                "INSERT INTO dmarc_records (report_id, source_ip, count, disposition, dkim_result, spf_result)
                 VALUES ($1,$2,$3,$4,$5,$6)",
            )
            .bind(report_id).bind(&rec.source_ip).bind(rec.count)
            .bind(&rec.disposition).bind(&rec.dkim_result).bind(&rec.spf_result)
            .execute(&mut *tx).await.map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        Ok(())
    }
    async fn list_reports(&self, page: Pagination) -> DomainResult<Page<DmarcReport>> {
        let p = page.clamped();
        let total: i64 = sqlx::query("SELECT count(*) AS n FROM dmarc_reports")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?
            .get("n");
        let reports = sqlx::query(
            "SELECT id, org_name, report_id, domain, received_at FROM dmarc_reports
             ORDER BY received_at DESC LIMIT $1 OFFSET $2",
        )
        .bind(p.limit() as i64)
        .bind(p.offset() as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;

        let mut items = Vec::with_capacity(reports.len());
        for rep in &reports {
            let id: Uuid = rep.get("id");
            let recs = sqlx::query(
                "SELECT source_ip, count, disposition, dkim_result, spf_result FROM dmarc_records WHERE report_id = $1",
            )
            .bind(id).fetch_all(&self.pool).await.map_err(map_sqlx)?;
            items.push(DmarcReport {
                id,
                org_name: rep.get("org_name"),
                report_id: rep.get("report_id"),
                domain: rep.get("domain"),
                received_at: rep.get("received_at"),
                records: recs
                    .iter()
                    .map(|r| DmarcRecord {
                        source_ip: r.get("source_ip"),
                        count: r.get("count"),
                        disposition: r.get("disposition"),
                        dkim_result: r.get("dkim_result"),
                        spf_result: r.get("spf_result"),
                    })
                    .collect(),
            });
        }
        Ok(Page {
            items,
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
    async fn domains(&self) -> DomainResult<Vec<(String, i64)>> {
        let rows = sqlx::query(
            "SELECT domain, count(*) AS n FROM dmarc_reports WHERE domain IS NOT NULL GROUP BY domain ORDER BY n DESC",
        )
        .fetch_all(&self.pool).await.map_err(map_sqlx)?;
        Ok(rows.iter().map(|r| (r.get("domain"), r.get("n"))).collect())
    }
}

// A small extension on SuppressionCache used above.
#[allow(dead_code)]
fn _ttl(secs: u64) -> Duration {
    Duration::from_secs(secs)
}
