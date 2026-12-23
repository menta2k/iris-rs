//! Operations persistence (US7): global settings, classifications, event
//! processors, retention, system monitor, ACME, and dashboard aggregates.

use async_trait::async_trait;
use iris_core::entity::{
    AcmeCertificate, EventProcessor, GlobalSettings, MonitorSettings, RetentionPolicy,
    SubjectClassification,
};
use iris_core::repo::{
    AcmeRepository, ClassificationRepository, DashboardRepository, DashboardStats,
    DashboardSummary, EventProcessorRepository, GlobalSettingsRepository, LabeledCount,
    MonitorRepository, OutcomeBreakdown, RetentionRepository, SizeBin, VolumeBucket,
};
use iris_core::{DomainError, DomainResult};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

macro_rules! pg_repo {
    ($name:ident) => {
        #[derive(Debug, Clone)]
        pub struct $name {
            pool: PgPool,
        }
        impl $name {
            #[must_use]
            pub fn new(pool: PgPool) -> Self {
                Self { pool }
            }
        }
    };
}

pg_repo!(PgGlobalSettingsRepository);
pg_repo!(PgClassificationRepository);
pg_repo!(PgEventProcessorRepository);
pg_repo!(PgRetentionRepository);
pg_repo!(PgMonitorRepository);
pg_repo!(PgAcmeRepository);
pg_repo!(PgDashboardRepository);

fn row_to_settings(r: &sqlx::postgres::PgRow) -> GlobalSettings {
    GlobalSettings {
        bounce_domain: r.get("bounce_domain"),
        suppression_ttl_secs: r.get("suppression_ttl_secs"),
        auto_suppress_hard_bounces: r.get("auto_suppress_hard_bounces"),
        soft_bounce_threshold: r.get("soft_bounce_threshold"),
        fbl_require_verification: r.get("fbl_require_verification"),
    }
}

#[async_trait]
impl GlobalSettingsRepository for PgGlobalSettingsRepository {
    async fn get(&self) -> DomainResult<GlobalSettings> {
        let r = sqlx::query("SELECT * FROM global_settings WHERE id=1")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row_to_settings(&r))
    }
    async fn update(&self, s: GlobalSettings) -> DomainResult<GlobalSettings> {
        if s.soft_bounce_threshold < 0 {
            return Err(DomainError::validation(
                "soft_bounce_threshold must be >= 0",
            ));
        }
        let r = sqlx::query(
            "UPDATE global_settings SET bounce_domain=$1, suppression_ttl_secs=$2,
             auto_suppress_hard_bounces=$3, soft_bounce_threshold=$4, fbl_require_verification=$5,
             updated_at=now() WHERE id=1 RETURNING *",
        )
        .bind(&s.bounce_domain)
        .bind(s.suppression_ttl_secs)
        .bind(s.auto_suppress_hard_bounces)
        .bind(s.soft_bounce_threshold)
        .bind(s.fbl_require_verification)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_settings(&r))
    }
}

#[async_trait]
impl ClassificationRepository for PgClassificationRepository {
    async fn list(&self) -> DomainResult<Vec<SubjectClassification>> {
        let rows = sqlx::query("SELECT * FROM subject_classifications ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| SubjectClassification {
                id: r.get("id"),
                name: r.get("name"),
                pattern: r.get("pattern"),
                label: r.get("label"),
                use_llm: r.get("use_llm"),
                enabled: r.get("enabled"),
            })
            .collect())
    }
    async fn create(
        &self,
        name: &str,
        pattern: &str,
        label: &str,
        use_llm: bool,
    ) -> DomainResult<SubjectClassification> {
        let r = sqlx::query(
            "INSERT INTO subject_classifications (name, pattern, label, use_llm)
             VALUES ($1,$2,$3,$4) RETURNING *",
        )
        .bind(name)
        .bind(pattern)
        .bind(label)
        .bind(use_llm)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(SubjectClassification {
            id: r.get("id"),
            name: r.get("name"),
            pattern: r.get("pattern"),
            label: r.get("label"),
            use_llm: r.get("use_llm"),
            enabled: r.get("enabled"),
        })
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM subject_classifications WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
}

#[async_trait]
impl EventProcessorRepository for PgEventProcessorRepository {
    async fn list(&self) -> DomainResult<Vec<EventProcessor>> {
        let rows = sqlx::query("SELECT * FROM event_processors ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| EventProcessor {
                id: r.get("id"),
                name: r.get("name"),
                driver: r.get("driver"),
                endpoint: r.get("endpoint"),
                enabled: r.get("enabled"),
            })
            .collect())
    }
    async fn create(
        &self,
        name: &str,
        driver: &str,
        endpoint: &str,
    ) -> DomainResult<EventProcessor> {
        if !matches!(driver, "redis" | "webhook" | "greenarrow") {
            return Err(DomainError::validation(
                "driver must be redis|webhook|greenarrow",
            ));
        }
        let r = sqlx::query(
            "INSERT INTO event_processors (name, driver, endpoint) VALUES ($1,$2,$3) RETURNING *",
        )
        .bind(name)
        .bind(driver)
        .bind(endpoint)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(EventProcessor {
            id: r.get("id"),
            name: r.get("name"),
            driver: r.get("driver"),
            endpoint: r.get("endpoint"),
            enabled: r.get("enabled"),
        })
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM event_processors WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
}

#[async_trait]
impl RetentionRepository for PgRetentionRepository {
    async fn list(&self) -> DomainResult<Vec<RetentionPolicy>> {
        let rows = sqlx::query("SELECT * FROM retention_policies ORDER BY table_name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| RetentionPolicy {
                id: r.get("id"),
                table_name: r.get("table_name"),
                compress_after_days: r.get("compress_after_days"),
                drop_after_days: r.get("drop_after_days"),
            })
            .collect())
    }
    async fn upsert(
        &self,
        table_name: &str,
        compress: i32,
        drop: i32,
    ) -> DomainResult<RetentionPolicy> {
        if compress < 0 || drop < 0 {
            return Err(DomainError::validation("retention days must be >= 0"));
        }
        let r = sqlx::query(
            "INSERT INTO retention_policies (table_name, compress_after_days, drop_after_days)
             VALUES ($1,$2,$3)
             ON CONFLICT (table_name) DO UPDATE SET compress_after_days=$2, drop_after_days=$3, updated_at=now()
             RETURNING *",
        )
        .bind(table_name).bind(compress).bind(drop)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        Ok(RetentionPolicy {
            id: r.get("id"),
            table_name: r.get("table_name"),
            compress_after_days: r.get("compress_after_days"),
            drop_after_days: r.get("drop_after_days"),
        })
    }
}

#[async_trait]
impl MonitorRepository for PgMonitorRepository {
    async fn get(&self) -> DomainResult<MonitorSettings> {
        let r = sqlx::query("SELECT * FROM monitor_settings WHERE id=1")
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(MonitorSettings {
            enabled: r.get("enabled"),
            notify_email: r.get("notify_email"),
            thresholds: r.get("thresholds"),
        })
    }
    async fn update(&self, s: MonitorSettings) -> DomainResult<MonitorSettings> {
        let r = sqlx::query(
            "UPDATE monitor_settings SET enabled=$1, notify_email=$2, thresholds=$3, updated_at=now()
             WHERE id=1 RETURNING *",
        )
        .bind(s.enabled).bind(&s.notify_email).bind(&s.thresholds)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        Ok(MonitorSettings {
            enabled: r.get("enabled"),
            notify_email: r.get("notify_email"),
            thresholds: r.get("thresholds"),
        })
    }
}

fn row_to_cert(r: &sqlx::postgres::PgRow) -> AcmeCertificate {
    AcmeCertificate {
        id: r.get("id"),
        domain: r.get("domain"),
        status: r.get("status"),
        expires_at: r.get("expires_at"),
    }
}

#[async_trait]
impl AcmeRepository for PgAcmeRepository {
    async fn list(&self) -> DomainResult<Vec<AcmeCertificate>> {
        let rows = sqlx::query("SELECT * FROM acme_certificates ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_cert).collect())
    }
    async fn request(&self, domain: &str) -> DomainResult<AcmeCertificate> {
        let r = sqlx::query(
            "INSERT INTO acme_certificates (domain, status) VALUES ($1,'pending')
             ON CONFLICT (domain) DO UPDATE SET status='pending', updated_at=now() RETURNING *",
        )
        .bind(domain)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_cert(&r))
    }
    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM acme_certificates WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
    async fn record_issued(
        &self,
        domain: &str,
        expires_at: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<()> {
        sqlx::query(
            "UPDATE acme_certificates SET status='active', expires_at=$2, updated_at=now() WHERE domain=$1",
        )
        .bind(domain).bind(expires_at).execute(&self.pool).await.map_err(map_sqlx)?;
        Ok(())
    }
    async fn expiring_before(
        &self,
        before: chrono::DateTime<chrono::Utc>,
    ) -> DomainResult<Vec<AcmeCertificate>> {
        let rows = sqlx::query(
            "SELECT * FROM acme_certificates WHERE status='active' AND expires_at IS NOT NULL AND expires_at < $1 ORDER BY expires_at",
        )
        .bind(before).fetch_all(&self.pool).await.map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_cert).collect())
    }
}

#[async_trait]
impl DashboardRepository for PgDashboardRepository {
    async fn summary(&self) -> DomainResult<DashboardSummary> {
        let count = |pool: &PgPool, sql: &'static str| {
            let pool = pool.clone();
            async move {
                let r = sqlx::query(sql).fetch_one(&pool).await.map_err(map_sqlx)?;
                Ok::<i64, DomainError>(r.get::<i64, _>("n"))
            }
        };
        Ok(DashboardSummary {
            total_messages: count(&self.pool, "SELECT count(*) AS n FROM mail_records").await?,
            bounces: count(&self.pool, "SELECT count(*) AS n FROM bounce_records")
                .await
                .unwrap_or(0),
            suppressions: count(&self.pool, "SELECT count(*) AS n FROM suppression_entries")
                .await
                .unwrap_or(0),
            probes: count(&self.pool, "SELECT count(*) AS n FROM monitoring_probes")
                .await
                .unwrap_or(0),
        })
    }

    async fn stats(&self) -> DomainResult<DashboardStats> {
        // Outcome split (Reception/Feedback count toward the total but are
        // neither delivered nor failed) is inlined per query below.
        let by_type = sqlx::query(
            "SELECT type AS label, count(*) AS n FROM mail_records
             GROUP BY type ORDER BY n DESC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?
        .iter()
        .map(|r| LabeledCount {
            label: r.get("label"),
            count: r.get("n"),
        })
        .collect();

        let outcome_rows = |sql: &'static str| {
            let pool = self.pool.clone();
            async move {
                let rows = sqlx::query(sql).fetch_all(&pool).await.map_err(map_sqlx)?;
                Ok::<Vec<OutcomeBreakdown>, DomainError>(
                    rows.iter()
                        .map(|r| OutcomeBreakdown {
                            label: r.get("label"),
                            delivered: r.get("delivered"),
                            bounced: r.get("bounced"),
                            deferred: r.get("deferred"),
                            total: r.get("total"),
                        })
                        .collect(),
                )
            }
        };

        let top_domains = outcome_rows(
            "SELECT domain AS label, count(*) AS total,
                count(*) FILTER (WHERE type = 'Delivery') AS delivered,
                count(*) FILTER (WHERE type = 'Bounce') AS bounced,
                count(*) FILTER (WHERE type IN ('TransientFailure', 'Delayed')) AS deferred
             FROM mail_records WHERE domain IS NOT NULL AND domain <> ''
             GROUP BY domain ORDER BY total DESC LIMIT 8",
        )
        .await
        .unwrap_or_default();

        let by_vmta = outcome_rows(
            "SELECT egress_source AS label, count(*) AS total,
                count(*) FILTER (WHERE type = 'Delivery') AS delivered,
                count(*) FILTER (WHERE type = 'Bounce') AS bounced,
                count(*) FILTER (WHERE type IN ('TransientFailure', 'Delayed')) AS deferred
             FROM mail_records WHERE egress_source IS NOT NULL AND egress_source <> ''
             GROUP BY egress_source ORDER BY total DESC LIMIT 8",
        )
        .await
        .unwrap_or_default();

        let by_classification = sqlx::query(
            "SELECT classification AS label, count(*) AS n FROM mail_records
             WHERE classification IS NOT NULL AND classification <> ''
             GROUP BY classification ORDER BY n DESC LIMIT 10",
        )
        .fetch_all(&self.pool)
        .await
        .map(|rows| {
            rows.iter()
                .map(|r| LabeledCount {
                    label: r.get("label"),
                    count: r.get("n"),
                })
                .collect()
        })
        .unwrap_or_default();

        let volume = sqlx::query(
            "SELECT date_trunc('hour', occurred_at) AS bucket,
                count(*) FILTER (WHERE type = 'Delivery') AS delivered,
                count(*) FILTER (WHERE type = 'Bounce') AS bounced,
                count(*) FILTER (WHERE type NOT IN ('Delivery', 'Bounce')) AS other
             FROM mail_records
             GROUP BY bucket ORDER BY bucket DESC LIMIT 48",
        )
        .fetch_all(&self.pool)
        .await
        .map(|rows| {
            let mut v: Vec<VolumeBucket> = rows
                .iter()
                .map(|r| VolumeBucket {
                    bucket: r.get("bucket"),
                    delivered: r.get("delivered"),
                    bounced: r.get("bounced"),
                    other: r.get("other"),
                })
                .collect();
            v.reverse(); // chronological for the chart
            v
        })
        .unwrap_or_default();

        let size_histogram = sqlx::query(
            "SELECT
                CASE
                    WHEN size_bytes < 1024 THEN '< 1 KB'
                    WHEN size_bytes < 10240 THEN '1–10 KB'
                    WHEN size_bytes < 51200 THEN '10–50 KB'
                    WHEN size_bytes < 102400 THEN '50–100 KB'
                    WHEN size_bytes < 512000 THEN '100–500 KB'
                    WHEN size_bytes < 1048576 THEN '500 KB–1 MB'
                    ELSE '> 1 MB'
                END AS label,
                (CASE
                    WHEN size_bytes < 1024 THEN 1024
                    WHEN size_bytes < 10240 THEN 10240
                    WHEN size_bytes < 51200 THEN 51200
                    WHEN size_bytes < 102400 THEN 102400
                    WHEN size_bytes < 512000 THEN 512000
                    WHEN size_bytes < 1048576 THEN 1048576
                    ELSE NULL
                END)::bigint AS max_bytes,
                count(*) AS n
             FROM mail_records WHERE size_bytes IS NOT NULL
             GROUP BY label, max_bytes ORDER BY max_bytes NULLS LAST",
        )
        .fetch_all(&self.pool)
        .await
        .map(|rows| {
            rows.iter()
                .map(|r| SizeBin {
                    label: r.get("label"),
                    max_bytes: r.get("max_bytes"),
                    count: r.get("n"),
                })
                .collect()
        })
        .unwrap_or_default();

        let avg_size_bytes: i64 = sqlx::query(
            "SELECT COALESCE(avg(size_bytes), 0)::bigint AS n
             FROM mail_records WHERE size_bytes IS NOT NULL",
        )
        .fetch_one(&self.pool)
        .await
        .map(|r| r.get("n"))
        .unwrap_or(0);

        Ok(DashboardStats {
            by_type,
            top_domains,
            by_vmta,
            by_classification,
            volume,
            size_histogram,
            avg_size_bytes,
        })
    }
}
