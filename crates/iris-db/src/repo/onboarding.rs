//! The setup of sending domains (spec 038): choices, what the wizard made, and tests.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::onboarding::{
    Activated, Choices, NewOnboardingTest, Onboarding, OnboardingRepository, OnboardingState,
    OnboardingTest, TestFate,
};
use iris_core::{DomainError, DomainResult, ErrorKind};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

/// Tests of a domain that are kept.
const KEPT_TESTS: i64 = 20;

#[derive(Debug, Clone)]
pub struct PgOnboardingRepository {
    pool: PgPool,
}

impl PgOnboardingRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn onboarding(r: &PgRow) -> Onboarding {
    Onboarding {
        domain: r.get("domain"),
        state: OnboardingState::parse(r.get("state")).unwrap_or(OnboardingState::InProgress),
        pool: r.get("pool"),
        listeners: r.get("listeners"),
        test_recipient: r.get("test_recipient"),
        skipped: r.get("skipped"),
        created_dkim: r.get("created_dkim"),
        created_rule: r.get("created_rule"),
        test_token: r.get("test_token"),
        started_by: r.get("started_by"),
        started_at: r.get("started_at"),
        activated_by: r.get("activated_by"),
        activated_at: r.get("activated_at"),
        updated_at: r.get("updated_at"),
    }
}

fn test(r: &PgRow) -> OnboardingTest {
    OnboardingTest {
        id: r.get("id"),
        domain: r.get("domain"),
        pool: r.get("pool"),
        sender: r.get("sender"),
        recipient: r.get("recipient"),
        node: r.get("node"),
        sent_by: r.get("sent_by"),
        sent_at: r.get("sent_at"),
    }
}

fn missing() -> DomainError {
    DomainError::not_found("this domain is not being set up")
}

#[async_trait]
impl OnboardingRepository for PgOnboardingRepository {
    async fn list(&self) -> DomainResult<Vec<Onboarding>> {
        let rows = sqlx::query("SELECT * FROM domain_onboardings ORDER BY updated_at DESC")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(onboarding).collect())
    }

    async fn get(&self, domain: &str) -> DomainResult<Option<Onboarding>> {
        let row = sqlx::query("SELECT * FROM domain_onboardings WHERE domain = $1")
            .bind(domain)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(row.as_ref().map(onboarding))
    }

    async fn start(
        &self,
        domain: &str,
        by: &str,
        token: &str,
        created_dkim: bool,
    ) -> DomainResult<(Onboarding, bool)> {
        // One that is in progress or active stays as it is; an abandoned one starts again,
        // without the tests of the earlier try. A key that the wizard made stays its own.
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "INSERT INTO domain_onboardings (domain, started_by, test_token, created_dkim)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (domain) DO UPDATE SET state = 'in_progress', started_by = $2,
                 test_token = $3, created_dkim = domain_onboardings.created_dkim OR $4,
                 started_at = now(), updated_at = now(),
                 activated_by = NULL, activated_at = NULL
             WHERE domain_onboardings.state = 'abandoned'
             RETURNING *, (xmax <> 0) AS again",
        )
        .bind(domain)
        .bind(by)
        .bind(token)
        .bind(created_dkim)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if row.as_ref().is_some_and(|r| r.get("again")) {
            sqlx::query("DELETE FROM onboarding_tests WHERE domain = $1")
                .bind(domain)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        match row {
            Some(row) => Ok((onboarding(&row), true)),
            None => Ok((self.get(domain).await?.ok_or_else(missing)?, false)),
        }
    }

    async fn choose(&self, domain: &str, c: Choices) -> DomainResult<Onboarding> {
        let row = sqlx::query(
            "UPDATE domain_onboardings SET pool = coalesce($2, pool),
                 listeners = coalesce($3, listeners),
                 test_recipient = coalesce($4, test_recipient),
                 skipped = coalesce($5, skipped), updated_at = now()
             WHERE domain = $1 AND state <> 'abandoned' RETURNING *",
        )
        .bind(domain)
        .bind(c.pool)
        .bind(c.listeners)
        .bind(c.test_recipient)
        .bind(c.skipped)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        row.as_ref().map(onboarding).ok_or_else(missing)
    }

    async fn set_rule(&self, domain: &str, pool: &str) -> DomainResult<Uuid> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let own: Option<Uuid> = sqlx::query_scalar(
            "SELECT created_rule FROM domain_onboardings WHERE domain = $1 FOR UPDATE",
        )
        .bind(domain)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(missing)?;
        let id = match own {
            Some(id) => {
                sqlx::query(
                    "UPDATE routing_rules SET egress_pool = $2, updated_at = now() WHERE id = $1",
                )
                .bind(id)
                .bind(pool)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
                id
            }
            None => {
                // Before the rules that exist: the test message is routed before all of
                // them, and what was tested must be what happens to the mail afterwards.
                let id: Uuid = sqlx::query_scalar(
                    "INSERT INTO routing_rules (priority, match_type, match_conditions,
                         match_sender_domain, mailclass, egress_pool, enabled, name)
                     SELECT greatest(coalesce(min(priority), 100) - 10, 1), 'sender_domain',
                         '{}'::jsonb, $1, 'default', $2, false, $3
                     FROM routing_rules RETURNING id",
                )
                .bind(domain)
                .bind(pool)
                .bind(format!("From {domain}"))
                .fetch_one(&mut *tx)
                .await
                .map_err(map_sqlx)?;
                sqlx::query("UPDATE domain_onboardings SET created_rule = $2 WHERE domain = $1")
                    .bind(domain)
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(map_sqlx)?;
                id
            }
        };
        tx.commit().await.map_err(map_sqlx)?;
        Ok(id)
    }

    async fn reserve_test(
        &self,
        new: NewOnboardingTest<'_>,
        limit: i64,
    ) -> DomainResult<OnboardingTest> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // The lock makes counting and writing one step.
        sqlx::query("SELECT 1 FROM domain_onboardings WHERE domain = $1 FOR UPDATE")
            .bind(new.domain)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(missing)?;
        let recent: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM onboarding_tests
             WHERE domain = $1 AND sent_at > now() - interval '1 hour'",
        )
        .bind(new.domain)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if recent >= limit {
            let text = format!("{limit} tests an hour are enough: try again later");
            return Err(DomainError::new(
                ErrorKind::Rejected,
                "TOO_MANY_TESTS",
                text,
            ));
        }
        let row = sqlx::query(
            "INSERT INTO onboarding_tests (domain, sender, recipient, node, sent_by, pool)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING *",
        )
        .bind(new.domain)
        .bind(new.sender)
        .bind(new.recipient)
        .bind(new.node)
        .bind(new.by)
        .bind(new.pool)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        sqlx::query(
            "DELETE FROM onboarding_tests WHERE domain = $1 AND id NOT IN
                 (SELECT id FROM onboarding_tests WHERE domain = $1
                  ORDER BY sent_at DESC LIMIT $2)",
        )
        .bind(new.domain)
        .bind(KEPT_TESTS)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(test(&row))
    }

    async fn tests(&self, domain: &str, limit: i64) -> DomainResult<Vec<OnboardingTest>> {
        let rows = sqlx::query(
            "SELECT * FROM onboarding_tests WHERE domain = $1 ORDER BY sent_at DESC LIMIT $2",
        )
        .bind(domain)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.iter().map(test).collect())
    }

    async fn fate(&self, sender: &str, since: DateTime<Utc>) -> DomainResult<TestFate> {
        // The sender is unique for the test. The end of a message counts before an
        // attempt that failed, and that before its reception.
        let row = sqlx::query(
            "SELECT type, response, cause, egress_source, occurred_at FROM (
                 SELECT type, response, cause, egress_source, occurred_at FROM mail_records
                 WHERE lower(sender) = $1 AND occurred_at >= $2
                 UNION ALL
                 SELECT type, response, cause, egress_source, occurred_at FROM mail_events
                 WHERE lower(sender) = $1 AND occurred_at >= $2
             ) seen
             ORDER BY CASE type WHEN 'Delivery' THEN 0 WHEN 'Bounce' THEN 0
                          WHEN 'Expiration' THEN 0 WHEN 'TransientFailure' THEN 1 ELSE 2 END,
                      occurred_at DESC
             LIMIT 1",
        )
        .bind(sender.to_lowercase())
        .bind(since - chrono::Duration::seconds(5))
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let Some(row) = row else {
            return Ok(TestFate {
                status: "unknown".into(),
                ..TestFate::default()
            });
        };
        let status = match row.get::<String, _>("type").as_str() {
            "Delivery" => "delivered",
            "Bounce" => "bounced",
            "Expiration" => "expired",
            "TransientFailure" => "deferred",
            _ => "accepted",
        };
        Ok(TestFate {
            status: status.into(),
            answer: row.get("response"),
            cause: row.get("cause"),
            source: row.get("egress_source"),
            at: row.get("occurred_at"),
        })
    }

    async fn activate(&self, domain: &str, by: &str) -> DomainResult<Activated> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query("SELECT * FROM domain_onboardings WHERE domain = $1 FOR UPDATE")
            .bind(domain)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(missing)?;
        let o = onboarding(&row);
        if o.state == OnboardingState::Abandoned {
            return Err(DomainError::conflict(
                "this setup was abandoned; start it again",
            ));
        }
        if let Some(rule) = o.created_rule {
            sqlx::query(
                "UPDATE routing_rules SET enabled = true, updated_at = now() WHERE id = $1",
            )
            .bind(rule)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        // A listener without a list accepts every domain already.
        let listeners: Vec<String> = sqlx::query_scalar(
            "UPDATE listeners SET allowed_from_domains = array_append(allowed_from_domains, $1),
                 updated_at = now()
             WHERE id = ANY($2) AND cardinality(allowed_from_domains) > 0
               AND NOT ($1 = ANY(allowed_from_domains))
             RETURNING name",
        )
        .bind(domain)
        .bind(&o.listeners)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        sqlx::query(
            "UPDATE domain_onboardings SET state = 'active', activated_by = $2,
                 activated_at = now(), updated_at = now() WHERE domain = $1",
        )
        .bind(domain)
        .bind(by)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        Ok(Activated {
            rule: o.created_rule,
            listeners,
        })
    }

    async fn abandon(&self, domain: &str, remove_rule: bool) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let rule: Option<Uuid> = sqlx::query_scalar(
            "UPDATE domain_onboardings SET state = 'abandoned', updated_at = now()
             WHERE domain = $1 AND state <> 'active' RETURNING created_rule",
        )
        .bind(domain)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| {
            DomainError::conflict("this domain is not being set up, or it is active already")
        })?;
        if let (Some(rule), true) = (rule, remove_rule) {
            sqlx::query("DELETE FROM routing_rules WHERE id = $1")
                .bind(rule)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        Ok(())
    }
}
