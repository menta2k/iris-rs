//! Deliverability persistence (US4): DKIM, TLS policy, bounce rules + DSN capture, feedback loops +
//! ARF reports, and DMARC aggregate reports.

use async_trait::async_trait;
use iris_core::entity::{
    BounceRule, DkimDomain, DmarcRecord, DmarcReport, DsnMessage, FeedbackLoop, FeedbackReport,
    TlsPolicy,
};
use iris_core::model::{Page, Pagination};
use iris_core::repo::{
    BounceRuleRepository, DkimRepository, DmarcRepository, FeedbackRepository, NewDkimDomain,
    NewFeedbackReport, TlsPolicyRepository,
};
use iris_core::{DomainError, DomainResult};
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
    async fn record_report(&self, report: NewFeedbackReport) -> DomainResult<()> {
        let recipient = report.original_rcpt.as_deref().unwrap_or_default();
        let domain = recipient.rsplit_once('@').map_or(String::new(), |(_, d)| {
            d.trim_end_matches('>').to_lowercase()
        });
        sqlx::query(
            "INSERT INTO feedback_reports
                (feedback_type, original_rcpt, user_agent, verified, raw, message_id,
                 provider, egress_source)
             SELECT $1, $2, $3, $4, $5, $6, coalesce(sent.provider, same.provider, $7),
                    sent.egress_source
             FROM (SELECT 1) one LEFT JOIN LATERAL (
                 SELECT provider, egress_source FROM mail_records
                 WHERE kumo_id = $6 AND occurred_at > now() - interval '60 days' LIMIT 1
             ) sent ON true LEFT JOIN LATERAL (
                 -- Who runs the mailboxes of a company shows where its other mail went.
                 SELECT provider FROM mail_records
                 WHERE domain = $8 AND provider IS NOT NULL
                   AND occurred_at > now() - interval '60 days'
                 ORDER BY occurred_at DESC LIMIT 1
             ) same ON true",
        )
        .bind(&report.feedback_type)
        .bind(&report.original_rcpt)
        .bind(&report.user_agent)
        .bind(report.verified)
        .bind(&report.raw)
        .bind(&report.message_id)
        .bind(iris_core::Provider::of_domain(&domain).key())
        .bind(&domain)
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
