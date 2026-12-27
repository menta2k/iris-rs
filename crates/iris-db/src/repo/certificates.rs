//! Certificates, the ACME account and DNS providers (spec 010 US3).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::{
    AcmeAccount, Certificate, CertificateRepository, ClaimRule, DnsProviderRecord, DomainError,
    DomainResult, StoredCertificate, MAX_CERTIFICATE_ERROR_CHARS,
};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{is_foreign_key_violation, map_sqlx};

/// There is one account, always stored under this id.
const ACCOUNT_ID: Uuid = Uuid::nil();

#[derive(Debug, Clone)]
pub struct PgCertificateRepository {
    pool: PgPool,
}

impl PgCertificateRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn certificate(r: &PgRow) -> Certificate {
    Certificate {
        id: r.get("id"),
        domain: r.get("domain"),
        status: r.get("status"),
        expires_at: r.get("expires_at"),
        last_error: r.get("last_error"),
        attempts: r.get("attempts"),
        next_attempt_at: r.get("next_attempt_at"),
        fingerprint: r.get("fingerprint"),
        dns_provider_id: r.get("dns_provider_id"),
    }
}

fn account(r: &PgRow) -> AcmeAccount {
    AcmeAccount {
        email: r.get("email"),
        directory_url: r.get("directory_url"),
        credentials_enc: r.get("credentials_enc"),
    }
}

fn dns_provider(r: &PgRow) -> DnsProviderRecord {
    DnsProviderRecord {
        id: r.get("id"),
        name: r.get("name"),
        driver: r.get("driver"),
    }
}

fn no_certificate() -> DomainError {
    DomainError::not_found("certificate not found")
}

#[async_trait]
impl CertificateRepository for PgCertificateRepository {
    async fn list(&self) -> DomainResult<Vec<Certificate>> {
        let rows = sqlx::query("SELECT * FROM acme_certificates ORDER BY domain")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(certificate).collect())
    }

    async fn request(
        &self,
        domain: &str,
        dns_provider_id: Option<Uuid>,
    ) -> DomainResult<Certificate> {
        let row = sqlx::query(
            "INSERT INTO acme_certificates (domain, dns_provider_id) VALUES ($1, $2)
             ON CONFLICT (domain) DO NOTHING RETURNING *",
        )
        .bind(domain)
        .bind(dns_provider_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| {
            if is_foreign_key_violation(&e) {
                DomainError::validation("unknown DNS provider")
            } else {
                map_sqlx(e)
            }
        })?;
        row.as_ref()
            .map(certificate)
            .ok_or_else(|| DomainError::conflict(format!("{domain} already has a certificate")))
    }

    async fn renew(&self, id: Uuid) -> DomainResult<Certificate> {
        let row = sqlx::query(
            "UPDATE acme_certificates SET next_attempt_at = now(), attempts = 0, last_error = NULL,
                 status = CASE WHEN status IN ('failed', 'simulated') THEN 'pending' ELSE status END,
                 updated_at = now()
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        row.as_ref().map(certificate).ok_or_else(no_certificate)
    }

    async fn delete(&self, id: Uuid) -> DomainResult<()> {
        let done = sqlx::query("DELETE FROM acme_certificates WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Err(no_certificate());
        }
        Ok(())
    }

    async fn claim_due(&self, rule: ClaimRule) -> DomainResult<Option<Certificate>> {
        // Without a time of its own, a certificate is due when it is new or close
        // to its expiry.
        let row = sqlx::query(
            "UPDATE acme_certificates SET
                 next_attempt_at = now() + make_interval(secs => $1),
                 status = CASE WHEN status = 'failed' THEN 'pending' ELSE status END,
                 updated_at = now()
             WHERE id = (
                 SELECT id FROM acme_certificates
                 WHERE CASE
                     WHEN next_attempt_at IS NOT NULL THEN next_attempt_at <= now()
                     WHEN status IN ('active', 'expired')
                         THEN expires_at < now() + make_interval(secs => $2)
                     ELSE status IN ('pending', 'failed')
                 END
                 ORDER BY next_attempt_at NULLS FIRST, domain
                 LIMIT 1 FOR UPDATE SKIP LOCKED
             ) RETURNING *",
        )
        .bind(rule.lease.as_secs_f64())
        .bind(rule.renew_before.as_secs_f64())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row.as_ref().map(certificate))
    }

    async fn record_issued(&self, id: Uuid, issued: &StoredCertificate) -> DomainResult<()> {
        // A short-lived one would always be close to its expiry, and so be renewed over
        // and over. It gets a time of its own: half of its life.
        sqlx::query(
            "UPDATE acme_certificates SET status = 'active', cert_pem = $2, key_pem = $3,
                 fingerprint = $4, expires_at = $5, last_error = NULL, attempts = 0,
                 next_attempt_at = CASE WHEN $5 < now() + interval '60 days'
                     THEN now() + ($5 - now()) / 2 END,
                 updated_at = now()
             WHERE id = $1",
        )
        .bind(id)
        .bind(&issued.cert_pem)
        .bind(&issued.key_enc)
        .bind(&issued.fingerprint)
        .bind(issued.expires_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn record_simulated(&self, id: Uuid, expires_at: DateTime<Utc>) -> DomainResult<()> {
        sqlx::query(
            "UPDATE acme_certificates SET status = 'simulated', expires_at = $2, last_error = NULL,
                 attempts = 0, next_attempt_at = NULL, updated_at = now()
             WHERE id = $1",
        )
        .bind(id)
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn record_failure(
        &self,
        id: Uuid,
        error: &str,
        retry_at: DateTime<Utc>,
    ) -> DomainResult<()> {
        let error: String = error.chars().take(MAX_CERTIFICATE_ERROR_CHARS).collect();
        sqlx::query(
            "UPDATE acme_certificates SET last_error = $2, attempts = attempts + 1,
                 next_attempt_at = $3, updated_at = now(),
                 status = CASE WHEN status = 'pending' THEN 'failed' ELSE status END
             WHERE id = $1",
        )
        .bind(id)
        .bind(error)
        .bind(retry_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn expire(&self) -> DomainResult<u64> {
        let done = sqlx::query(
            "UPDATE acme_certificates SET status = 'expired', updated_at = now()
             WHERE status = 'active' AND expires_at < now()",
        )
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(done.rows_affected())
    }

    async fn active(&self) -> DomainResult<Vec<StoredCertificate>> {
        let rows = sqlx::query(
            "SELECT domain, cert_pem, key_pem, fingerprint, expires_at FROM acme_certificates
             WHERE status = 'active' AND fingerprint IS NOT NULL ORDER BY domain",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| StoredCertificate {
                domain: r.get("domain"),
                cert_pem: r.get("cert_pem"),
                key_enc: r.get("key_pem"),
                fingerprint: r.get("fingerprint"),
                expires_at: r.get("expires_at"),
            })
            .collect())
    }

    async fn account(&self) -> DomainResult<Option<AcmeAccount>> {
        let row = sqlx::query("SELECT * FROM acme_accounts WHERE id = $1")
            .bind(ACCOUNT_ID)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(account))
    }

    async fn save_account(&self, email: &str, directory_url: &str) -> DomainResult<AcmeAccount> {
        let row = sqlx::query(
            "INSERT INTO acme_accounts AS a (id, email, directory_url) VALUES ($1, $2, $3)
             ON CONFLICT (id) DO UPDATE SET email = $2, directory_url = $3,
                 credentials_enc = CASE WHEN a.directory_url = $3 THEN a.credentials_enc END,
                 status = CASE WHEN a.directory_url = $3 THEN a.status ELSE 'pending' END
             RETURNING *",
        )
        .bind(ACCOUNT_ID)
        .bind(email)
        .bind(directory_url)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(account(&row))
    }

    async fn save_account_credentials(
        &self,
        directory_url: &str,
        credentials_enc: &str,
    ) -> DomainResult<()> {
        sqlx::query(
            "UPDATE acme_accounts SET credentials_enc = $3, status = 'active'
             WHERE id = $1 AND directory_url = $2",
        )
        .bind(ACCOUNT_ID)
        .bind(directory_url)
        .bind(credentials_enc)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn dns_providers(&self) -> DomainResult<Vec<DnsProviderRecord>> {
        let rows = sqlx::query("SELECT id, name, driver FROM dns_providers ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(dns_provider).collect())
    }

    async fn create_dns_provider(
        &self,
        name: &str,
        driver: &str,
        config_enc: &str,
    ) -> DomainResult<DnsProviderRecord> {
        let row = sqlx::query(
            "INSERT INTO dns_providers (name, driver, config_enc) VALUES ($1, $2, $3)
             RETURNING id, name, driver",
        )
        .bind(name)
        .bind(driver)
        .bind(config_enc)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(dns_provider(&row))
    }

    async fn delete_dns_provider(&self, id: Uuid) -> DomainResult<()> {
        let done = sqlx::query("DELETE FROM dns_providers WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(|e| {
                if is_foreign_key_violation(&e) {
                    DomainError::conflict("a certificate uses this DNS provider")
                } else {
                    map_sqlx(e)
                }
            })?;
        if done.rows_affected() == 0 {
            return Err(DomainError::not_found("DNS provider not found"));
        }
        Ok(())
    }

    async fn dns_provider_config(&self, id: Uuid) -> DomainResult<String> {
        sqlx::query_scalar("SELECT config_enc FROM dns_providers WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(|| DomainError::not_found("DNS provider not found"))
    }
}
