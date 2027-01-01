//! Deliverability persistence (US4): DKIM, TLS policy, bounce rules + DSN capture, feedback loops +
//! ARF reports, and DMARC aggregate reports.

use async_trait::async_trait;
use iris_core::dmarc_stats::{DmarcFilter, DmarcStats};
use iris_core::entity::{
    DkimDomain, DmarcRecord, DmarcReport, DsnMessage, FeedbackLoop, FeedbackReport, TlsPolicy,
};
use iris_core::model::{Page, Search};
use iris_core::repo::{
    DkimRepository, DmarcRepository, DsnRepository, FeedbackRepository, NewDkimDomain,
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
            "SELECT domain, selector, private_key FROM dkim_domains WHERE enabled
             UNION ALL
             -- Until the next apply, and while a version from before is taken back.
             SELECT d.domain, r.old_selector, r.private_key
             FROM dkim_rotations r JOIN dkim_domains d ON d.id = r.domain_id
             WHERE d.enabled AND r.state = 'switched'
             ORDER BY domain",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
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
pub struct PgDsnRepository {
    pool: PgPool,
}
impl PgDsnRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
#[async_trait]
impl DsnRepository for PgDsnRepository {
    async fn search_dsn(&self, search: Search) -> DomainResult<Page<DsnMessage>> {
        let p = search.page();
        let (total, rows) = super::admin_search::rows(
            &self.pool,
            &search,
            "SELECT id,verp,recipient,classification,diagnostic,occurred_at FROM dsn_messages",
            &["recipient", "classification", "diagnostic"],
            Some("occurred_at"),
            |_| {},
        )
        .await?;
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
            total,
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
    async fn search_reports(&self, search: Search) -> DomainResult<Page<FeedbackReport>> {
        let p = search.page();
        let (total, rows) = super::admin_search::rows(
            &self.pool,
            &search,
            "SELECT id,feedback_type,original_rcpt,user_agent,verified,occurred_at FROM feedback_reports",
            &["feedback_type", "original_rcpt", "CASE WHEN verified THEN 'yes' ELSE 'no' END"],
            Some("occurred_at"),
            |_| {},
        ).await?;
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
            total,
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
            "INSERT INTO dmarc_reports
                 (org_name, report_id, domain, date_begin, date_end, policy_p, policy_pct)
             VALUES ($1,$2,$3,$4,$5,$6,$7)
             ON CONFLICT (report_id) DO UPDATE SET org_name = EXCLUDED.org_name,
                 date_begin = EXCLUDED.date_begin, date_end = EXCLUDED.date_end,
                 policy_p = EXCLUDED.policy_p, policy_pct = EXCLUDED.policy_pct
             WHERE dmarc_reports.domain IS NOT DISTINCT FROM EXCLUDED.domain
               AND dmarc_reports.org_name IS NOT DISTINCT FROM EXCLUDED.org_name
             RETURNING id",
        )
        .bind(&report.org_name)
        .bind(&report.report_id)
        .bind(&report.domain)
        .bind(report.date_begin)
        .bind(report.date_end)
        .bind(&report.policy_p)
        .bind(report.policy_pct)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        // The id is taken by a report of another sender or domain: that one is kept.
        let Some(row) = row else {
            return Ok(());
        };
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
    async fn search_reports_in_domain(
        &self,
        search: Search,
        domain: Option<&str>,
    ) -> DomainResult<Page<DmarcReport>> {
        let p = search.page();
        let (total, reports) = super::admin_search::rows(
            &self.pool,
            &search,
            "SELECT id,org_name,report_id,domain,date_begin,date_end,policy_p,policy_pct,received_at
             FROM dmarc_reports",
            &["org_name", "domain", "report_id"],
            Some("received_at"),
            |sql| {
                if let Some(domain) = domain {
                    sql.push(" AND lower(rtrim(domain, '.')) = ")
                        .push_bind(domain.to_owned());
                }
            },
        )
        .await?;
        // Fetch only the selected parents' children, using one round trip per page.
        let ids: Vec<Uuid> = reports.iter().map(|report| report.get("id")).collect();
        let mut children = std::collections::HashMap::<Uuid, Vec<DmarcRecord>>::new();
        if !ids.is_empty() {
            let records = sqlx::query(
                "SELECT report_id, source_ip, count, disposition, dkim_result, spf_result
                 FROM dmarc_records WHERE report_id = ANY($1) ORDER BY report_id, id",
            )
            .bind(ids)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
            for row in records {
                children
                    .entry(row.get("report_id"))
                    .or_default()
                    .push(DmarcRecord {
                        source_ip: row.get("source_ip"),
                        count: row.get("count"),
                        disposition: row.get("disposition"),
                        dkim_result: row.get("dkim_result"),
                        spf_result: row.get("spf_result"),
                    });
            }
        }
        let mut items = Vec::with_capacity(reports.len());
        for rep in &reports {
            let id: Uuid = rep.get("id");
            items.push(DmarcReport {
                id,
                org_name: rep.get("org_name"),
                report_id: rep.get("report_id"),
                domain: rep.get("domain"),
                date_begin: rep.get("date_begin"),
                date_end: rep.get("date_end"),
                policy_p: rep.get("policy_p"),
                policy_pct: rep.get("policy_pct"),
                received_at: rep.get("received_at"),
                records: children.remove(&id).unwrap_or_default(),
            });
        }
        Ok(Page {
            items,
            total,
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
    async fn stats(&self, filter: &DmarcFilter) -> DomainResult<DmarcStats> {
        super::dmarc_stats::stats(&self.pool, filter).await
    }
}
