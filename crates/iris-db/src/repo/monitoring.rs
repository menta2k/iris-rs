//! Monitoring persistence (US6): accounts (encrypted password), probes, events.

use async_trait::async_trait;
use iris_core::entity::{MonitoringAccount, MonitoringProbe, ProbeEvent};
use iris_core::model::{Page, Pagination};
use iris_core::repo::{MonitoringRepository, NewMonitoringAccount};
use iris_core::{DomainError, DomainResult};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgMonitoringRepository {
    pool: PgPool,
}
impl PgMonitoringRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn row_to_account(r: &sqlx::postgres::PgRow) -> MonitoringAccount {
    MonitoringAccount {
        id: r.get("id"),
        provider: r.get("provider"),
        protocol: r.get("protocol"),
        host: r.get("host"),
        port: r.get("port"),
        username: r.get("username"),
        enabled: r.get("enabled"),
    }
}
fn row_to_probe(r: &sqlx::postgres::PgRow) -> MonitoringProbe {
    MonitoringProbe {
        id: r.get("id"),
        account_id: r.get("account_id"),
        subject: r.get("subject"),
        token: r.get("token"),
        status: r.get("status"),
        placement: r.get("placement"),
        sent_at: r.get("sent_at"),
        fetched_at: r.get("fetched_at"),
    }
}

#[async_trait]
impl MonitoringRepository for PgMonitoringRepository {
    async fn list_accounts(&self) -> DomainResult<Vec<MonitoringAccount>> {
        let rows = sqlx::query("SELECT * FROM monitoring_accounts ORDER BY provider, username")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_account).collect())
    }
    async fn create_account(&self, n: NewMonitoringAccount) -> DomainResult<MonitoringAccount> {
        if !matches!(n.protocol.as_str(), "imap" | "pop3") {
            return Err(DomainError::validation("protocol must be imap|pop3"));
        }
        let r = sqlx::query(
            "INSERT INTO monitoring_accounts (provider, protocol, host, port, username, password, enabled)
             VALUES ($1,$2,$3,$4,$5,$6,$7) RETURNING *",
        )
        .bind(&n.provider).bind(&n.protocol).bind(&n.host).bind(n.port)
        .bind(&n.username).bind(&n.password_enc).bind(n.enabled)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        Ok(row_to_account(&r))
    }
    async fn set_password(&self, id: Uuid, password_enc: &str) -> DomainResult<()> {
        let n =
            sqlx::query("UPDATE monitoring_accounts SET password=$2, updated_at=now() WHERE id=$1")
                .bind(id)
                .bind(password_enc)
                .execute(&self.pool)
                .await
                .map_err(map_sqlx)?;
        if n.rows_affected() == 0 {
            return Err(DomainError::not_found("account not found"));
        }
        Ok(())
    }
    async fn delete_account(&self, id: Uuid) -> DomainResult<()> {
        sqlx::query("DELETE FROM monitoring_accounts WHERE id=$1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(())
    }
    async fn account_credentials(&self, id: Uuid) -> DomainResult<(MonitoringAccount, String)> {
        let r = sqlx::query("SELECT * FROM monitoring_accounts WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("account not found"))?;
        let enc: String = r.get("password");
        Ok((row_to_account(&r), enc))
    }

    async fn create_probe(
        &self,
        account_id: Uuid,
        subject: &str,
        token: &str,
    ) -> DomainResult<MonitoringProbe> {
        let r = sqlx::query(
            "INSERT INTO monitoring_probes (account_id, subject, token) VALUES ($1,$2,$3) RETURNING *",
        )
        .bind(account_id).bind(subject).bind(token)
        .fetch_one(&self.pool).await.map_err(map_sqlx)?;
        Ok(row_to_probe(&r))
    }
    async fn list_probes(
        &self,
        account_id: Option<Uuid>,
        page: Pagination,
    ) -> DomainResult<Page<MonitoringProbe>> {
        let p = page.clamped();
        let (total, rows) = if let Some(aid) = account_id {
            let total: i64 =
                sqlx::query("SELECT count(*) AS n FROM monitoring_probes WHERE account_id=$1")
                    .bind(aid)
                    .fetch_one(&self.pool)
                    .await
                    .map_err(map_sqlx)?
                    .get("n");
            let rows = sqlx::query(
                "SELECT * FROM monitoring_probes WHERE account_id=$1 ORDER BY sent_at DESC LIMIT $2 OFFSET $3",
            ).bind(aid).bind(p.limit() as i64).bind(p.offset() as i64)
            .fetch_all(&self.pool).await.map_err(map_sqlx)?;
            (total, rows)
        } else {
            let total: i64 = sqlx::query("SELECT count(*) AS n FROM monitoring_probes")
                .fetch_one(&self.pool)
                .await
                .map_err(map_sqlx)?
                .get("n");
            let rows = sqlx::query(
                "SELECT * FROM monitoring_probes ORDER BY sent_at DESC LIMIT $1 OFFSET $2",
            )
            .bind(p.limit() as i64)
            .bind(p.offset() as i64)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
            (total, rows)
        };
        Ok(Page {
            items: rows.iter().map(row_to_probe).collect(),
            total: total as u64,
            page: p.page,
            page_size: p.page_size,
        })
    }
    async fn get_probe(&self, id: Uuid) -> DomainResult<MonitoringProbe> {
        let r = sqlx::query("SELECT * FROM monitoring_probes WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("probe not found"))?;
        Ok(row_to_probe(&r))
    }
    async fn probe_raw(&self, id: Uuid) -> DomainResult<Option<String>> {
        let r = sqlx::query("SELECT raw_message FROM monitoring_probes WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("probe not found"))?;
        Ok(r.get("raw_message"))
    }
    async fn set_probe_placement(
        &self,
        id: Uuid,
        placement: &str,
        raw: Option<&str>,
    ) -> DomainResult<MonitoringProbe> {
        let r = sqlx::query(
            "UPDATE monitoring_probes SET placement=$2, raw_message=$3, status='fetched', fetched_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id).bind(placement).bind(raw)
        .fetch_optional(&self.pool).await.map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("probe not found"))?;
        Ok(row_to_probe(&r))
    }
    async fn record_event(&self, probe_id: Uuid, event: &str, detail: Value) -> DomainResult<()> {
        sqlx::query(
            "INSERT INTO monitoring_probe_events (probe_id, event, detail) VALUES ($1,$2,$3)",
        )
        .bind(probe_id)
        .bind(event)
        .bind(detail)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }
    async fn list_events(&self, probe_id: Uuid) -> DomainResult<Vec<ProbeEvent>> {
        let rows = sqlx::query(
            "SELECT * FROM monitoring_probe_events WHERE probe_id=$1 ORDER BY occurred_at DESC",
        )
        .bind(probe_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| ProbeEvent {
                id: r.get("id"),
                probe_id: r.get("probe_id"),
                event: r.get("event"),
                detail: r.get("detail"),
                occurred_at: r.get("occurred_at"),
            })
            .collect())
    }
    async fn pending_probes(&self) -> DomainResult<Vec<MonitoringProbe>> {
        let rows =
            sqlx::query("SELECT * FROM monitoring_probes WHERE status='sent' ORDER BY sent_at")
                .fetch_all(&self.pool)
                .await
                .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_probe).collect())
    }
}
