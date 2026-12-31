//! Operations persistence (US7): global settings, classifications, event
//! processors, retention, system monitor and dashboard aggregates.

use async_trait::async_trait;
use iris_core::entity::{EventProcessor, GlobalSettings, MonitorSettings, SubjectClassification};
use iris_core::repo::{
    ClassificationRepository, EventProcessorRepository, GlobalSettingsRepository, MonitorRepository,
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
pg_repo!(PgMonitorRepository);

fn row_to_settings(r: &sqlx::postgres::PgRow) -> GlobalSettings {
    GlobalSettings {
        bounce_domain: r.get("bounce_domain"),
        signed_return_addresses: r.get("signed_return_addresses"),
        suppression_ttl_secs: r.get("suppression_ttl_secs"),
        auto_suppress_hard_bounces: r.get("auto_suppress_hard_bounces"),
        soft_bounce_threshold: r.get("soft_bounce_threshold"),
        fbl_require_verification: r.get("fbl_require_verification"),
        record_message_events: r.get("record_message_events"),
        cluster_throttles: r.get("cluster_throttles"),
        add_message_id: r.get("add_message_id"),
        record_message_facts: r.get("record_message_facts"),
        max_retry_secs: r
            .get::<Option<i32>, _>("max_retry_secs")
            .and_then(|secs| u32::try_from(secs).ok()),
        check_dns_servers: r.get("check_dns_servers"),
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
             record_message_events=$6, signed_return_addresses=$7, cluster_throttles=$8,
             add_message_id=$9, max_retry_secs=$10, check_dns_servers=$11,
             record_message_facts=$12,
             updated_at=now() WHERE id=1 RETURNING *",
        )
        .bind(&s.bounce_domain)
        .bind(s.suppression_ttl_secs)
        .bind(s.auto_suppress_hard_bounces)
        .bind(s.soft_bounce_threshold)
        .bind(s.fbl_require_verification)
        .bind(s.record_message_events)
        .bind(s.signed_return_addresses)
        .bind(s.cluster_throttles)
        .bind(s.add_message_id)
        .bind(s.max_retry_secs.and_then(|secs| i32::try_from(secs).ok()))
        .bind(&s.check_dns_servers)
        .bind(s.record_message_facts)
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
        let deleted = sqlx::query("DELETE FROM subject_classifications WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if deleted.rows_affected() == 0 {
            return Err(DomainError::not_found("subject classification not found"));
        }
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
        let deleted = sqlx::query("DELETE FROM event_processors WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if deleted.rows_affected() == 0 {
            return Err(DomainError::not_found("event processor not found"));
        }
        Ok(())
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
