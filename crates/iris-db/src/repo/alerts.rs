//! Alert rules, incidents, silences and the outbox (spec 015).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iris_core::alert::{
    next_steps, AlertKind, AlertRule, AlertRuleSettings, Bad, ContextEntry, Course, Findings,
    Incident, IncidentEvent, IncidentState, NewSilence, Next, Params, Severity, Silence,
    INCIDENTS_KEPT_DAYS,
};
use iris_core::{
    AlertRepository, AlertSummary, Delivery, DomainError, DomainResult, IncidentFilter,
};
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

const MAX_CONTEXT: i64 = 100;
const MAX_EVENT_CHARS: usize = 1_000;
const MAX_SUBJECT_CHARS: usize = 500;
const MAX_EVENTS: i64 = 500;

#[derive(Debug, Clone)]
pub struct PgAlertRepository {
    pool: PgPool,
}

impl PgAlertRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn stored<T>(value: Option<T>, what: &str) -> DomainResult<T> {
    value.ok_or_else(|| DomainError::internal(format!("unknown {what} in the database")))
}

fn rule(r: &PgRow) -> DomainResult<AlertRule> {
    Ok(AlertRule {
        id: r.get("id"),
        settings: AlertRuleSettings {
            name: r.get("name"),
            kind: stored(AlertKind::parse(r.get("kind")), "alert kind")?,
            params: r.get::<Json<Params>, _>("params").0,
            severity: stored(Severity::parse(r.get("severity")), "severity")?,
            for_secs: r.get("for_secs"),
            repeat_secs: r.get("repeat_secs"),
            channels: r.get("channels"),
            enabled: r.get("enabled"),
        },
    })
}

fn incident(r: &PgRow) -> DomainResult<Incident> {
    Ok(Incident {
        id: r.get("id"),
        rule_id: r.get("rule_id"),
        rule: r.get("rule_name"),
        subject: r.get("subject"),
        state: stored(IncidentState::parse(r.get("state")), "incident state")?,
        severity: stored(Severity::parse(r.get("severity")), "severity")?,
        summary: r.get("summary"),
        value: r.get("value"),
        started_at: r.get("started_at"),
        opened_at: r.get("opened_at"),
        resolved_at: r.get("resolved_at"),
        acknowledged_by: r.get("acknowledged_by"),
        acknowledged_at: r.get("acknowledged_at"),
        silenced: r.get("silenced"),
    })
}

fn silence(r: &PgRow) -> Silence {
    Silence {
        id: r.get("id"),
        rule_id: r.get("rule_id"),
        subject: r.get("subject"),
        until: r.get("until"),
        reason: r.get("reason"),
        created_by: r.get("created_by"),
        created_at: r.get("created_at"),
    }
}

fn no_rule() -> DomainError {
    DomainError::not_found("no such alert rule")
}

fn no_incident() -> DomainError {
    DomainError::not_found("no such incident")
}

fn name_taken(e: sqlx::Error) -> DomainError {
    match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            DomainError::conflict("there already is a rule with this name")
        }
        _ => map_sqlx(e),
    }
}

fn cut(text: &str, max: usize) -> String {
    text.chars().filter(|c| *c != '\0').take(max).collect()
}

async fn event(
    tx: &mut PgConnection,
    incident: i64,
    kind: &str,
    actor: Option<&str>,
    text: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO alert_events (incident_id, kind, actor, text) VALUES ($1, $2, $3, $4)",
    )
    .bind(incident)
    .bind(kind)
    .bind(actor)
    .bind(cut(text, MAX_EVENT_CHARS))
    .execute(tx)
    .await?;
    Ok(())
}

/// Ends an incident. Channels that were told about the start are told about the end.
async fn resolve(tx: &mut PgConnection, id: i64, text: &str) -> sqlx::Result<()> {
    sqlx::query("UPDATE alert_incidents SET state = 'resolved', resolved_at = now() WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO alert_outbox (incident_id, channel_id, event)
         SELECT DISTINCT incident_id, channel_id, 'resolved' FROM alert_outbox
         WHERE incident_id = $1 AND NOT gave_up
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    event(tx, id, "resolved", None, text).await
}

/// Ends everything of a rule.
async fn end_all(tx: &mut PgConnection, rule: Uuid, text: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM alert_incidents WHERE rule_id = $1 AND state = 'pending'")
        .bind(rule)
        .execute(&mut *tx)
        .await?;
    let open: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM alert_incidents WHERE rule_id = $1 AND state = 'open'")
            .bind(rule)
            .fetch_all(&mut *tx)
            .await?;
    for id in open {
        resolve(tx, id, text).await?;
    }
    Ok(())
}

async fn start(tx: &mut PgConnection, rule: &AlertRule, bad: &Bad, open: bool) -> sqlx::Result<()> {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO alert_incidents (rule_id, rule_name, subject, node_id, state, severity,
                                      summary, value, opened_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, CASE WHEN $5 = 'open' THEN now() END)
         RETURNING id",
    )
    .bind(rule.id)
    .bind(&rule.settings.name)
    .bind(&bad.subject)
    .bind(&bad.node)
    .bind(if open { "open" } else { "pending" })
    .bind(rule.settings.severity.as_str())
    .bind(&bad.text)
    .bind(bad.value)
    .fetch_one(&mut *tx)
    .await?;
    if open {
        event(tx, id, "opened", None, &bad.text).await?;
    }
    Ok(())
}

async fn step(
    tx: &mut PgConnection,
    rule: &AlertRule,
    next: &Next,
    id: Option<i64>,
) -> sqlx::Result<()> {
    match (next, id) {
        (Next::Start { bad, open }, _) => start(tx, rule, bad, *open).await,
        (Next::Open(bad) | Next::Update(bad), Some(id)) => {
            let opens = matches!(next, Next::Open(_));
            sqlx::query(
                "UPDATE alert_incidents SET summary = $2, value = $3, node_id = $4,
                        good_since = NULL, bad_at = now(), severity = $5, rule_name = $6,
                        state = CASE WHEN $7 THEN 'open' ELSE state END,
                        opened_at = CASE WHEN $7 THEN now() ELSE opened_at END
                 WHERE id = $1",
            )
            .bind(id)
            .bind(&bad.text)
            .bind(bad.value)
            .bind(&bad.node)
            .bind(rule.settings.severity.as_str())
            .bind(&rule.settings.name)
            .bind(opens)
            .execute(&mut *tx)
            .await?;
            if opens {
                event(tx, id, "opened", None, &bad.text).await?;
            }
            Ok(())
        }
        (Next::Good(_), Some(id)) => {
            sqlx::query("UPDATE alert_incidents SET good_since = now() WHERE id = $1")
                .bind(id)
                .execute(tx)
                .await?;
            Ok(())
        }
        (Next::Resolve(_), Some(id)) => resolve(tx, id, "The problem is over.").await,
        (Next::Forget(_), Some(id)) => {
            sqlx::query("DELETE FROM alert_incidents WHERE id = $1")
                .bind(id)
                .execute(tx)
                .await?;
            Ok(())
        }
        (_, None) => Ok(()),
    }
}

/// Notes which open incidents are silenced now, by an operator or because their node is
/// in maintenance.
async fn note_silences(tx: &mut PgConnection, rule: Uuid) -> sqlx::Result<()> {
    let changed = sqlx::query(
        "WITH found AS (
             SELECT i.id, coalesce(
                 (SELECT 'Silenced by ' || s.created_by || ': ' || s.reason
                  FROM alert_silences s
                  WHERE s.until > now() AND (s.rule_id IS NULL OR s.rule_id = i.rule_id)
                    AND (s.subject IS NULL OR s.subject = i.subject)
                  ORDER BY s.until DESC LIMIT 1),
                 (SELECT 'The node is in maintenance.' FROM cluster_nodes n
                  WHERE n.node_id = i.node_id AND n.maintenance_since IS NOT NULL)) AS why
             FROM alert_incidents i WHERE i.rule_id = $1 AND i.state = 'open')
         UPDATE alert_incidents i SET silenced = f.why IS NOT NULL
         FROM found f WHERE f.id = i.id AND i.silenced <> (f.why IS NOT NULL)
         RETURNING i.id, f.why",
    )
    .bind(rule)
    .fetch_all(&mut *tx)
    .await?;
    for r in &changed {
        let why: Option<String> = r.get("why");
        let text = why.unwrap_or_else(|| "Not silenced any more.".into());
        event(tx, r.get("id"), "silenced", None, &text).await?;
    }
    Ok(())
}

/// Puts what is due now into the outbox: reminders, and starts for every channel that has
/// not heard of an incident, also one that was added to the rule later.
async fn announce(tx: &mut PgConnection, rule: &AlertRule) -> sqlx::Result<()> {
    sqlx::query(
        "WITH due AS (
             UPDATE alert_incidents
             SET last_notified_at = now(), reminders = reminders + 1
             WHERE rule_id = $1 AND state = 'open' AND NOT silenced
               AND acknowledged_at IS NULL AND good_since IS NULL
               AND last_notified_at <= now() - make_interval(secs => $3::int)
             RETURNING id, reminders)
         INSERT INTO alert_outbox (incident_id, channel_id, event)
         SELECT d.id, c.id, 'reminder-' || d.reminders
         FROM due d JOIN alert_outbox o ON o.incident_id = d.id AND o.event = 'opened'
              AND (o.sent_at IS NOT NULL OR o.gave_up)
         JOIN notification_channels c ON c.id = o.channel_id AND c.enabled AND c.id = ANY($2)
         ON CONFLICT DO NOTHING",
    )
    .bind(rule.id)
    .bind(&rule.settings.channels)
    .bind(rule.settings.repeat_secs)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "WITH new AS (
             INSERT INTO alert_outbox (incident_id, channel_id, event)
             SELECT i.id, c.id, 'opened' FROM alert_incidents i
             JOIN notification_channels c ON c.enabled AND c.id = ANY($2)
             WHERE i.rule_id = $1 AND i.state = 'open' AND NOT i.silenced
             ON CONFLICT DO NOTHING RETURNING incident_id)
         UPDATE alert_incidents SET last_notified_at = coalesce(last_notified_at, now())
         WHERE id IN (SELECT incident_id FROM new)",
    )
    .bind(rule.id)
    .bind(&rule.settings.channels)
    .execute(tx)
    .await?;
    Ok(())
}

#[async_trait]
impl AlertRepository for PgAlertRepository {
    async fn rules(&self) -> DomainResult<Vec<AlertRule>> {
        let rows = sqlx::query("SELECT * FROM alert_rules ORDER BY lower(name), id")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        rows.iter().map(rule).collect()
    }

    async fn create_rule(&self, new: &AlertRuleSettings) -> DomainResult<AlertRule> {
        let row = sqlx::query(
            "INSERT INTO alert_rules (name, kind, params, severity, for_secs, repeat_secs,
                                      channels, enabled)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING *",
        )
        .bind(&new.name)
        .bind(new.kind.as_str())
        .bind(Json(&new.params))
        .bind(new.severity.as_str())
        .bind(new.for_secs)
        .bind(new.repeat_secs)
        .bind(&new.channels)
        .bind(new.enabled)
        .fetch_one(&self.pool)
        .await
        .map_err(name_taken)?;
        rule(&row)
    }

    async fn update_rule(
        &self,
        id: Uuid,
        old: &AlertRuleSettings,
        new: &AlertRuleSettings,
    ) -> DomainResult<AlertRule> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query("SELECT * FROM alert_rules WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        if rule(&row.ok_or_else(no_rule)?)?.settings != *old {
            return Err(DomainError::conflict(
                "somebody else has changed this rule; load it again",
            ));
        }
        let row = sqlx::query(
            "UPDATE alert_rules SET name = $2, params = $3, severity = $4, for_secs = $5,
                    repeat_secs = $6, channels = $7, enabled = $8, updated_at = now()
             WHERE id = $1 RETURNING *",
        )
        .bind(id)
        .bind(&new.name)
        .bind(Json(&new.params))
        .bind(new.severity.as_str())
        .bind(new.for_secs)
        .bind(new.repeat_secs)
        .bind(&new.channels)
        .bind(new.enabled)
        .fetch_one(&mut *tx)
        .await
        .map_err(name_taken)?;
        if !new.enabled {
            end_all(&mut tx, id, "The rule was turned off.")
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        rule(&row)
    }

    async fn delete_rule(&self, id: Uuid) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // The same order as `apply`: the rule first.
        sqlx::query("SELECT 1 FROM alert_rules WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?
            .ok_or_else(no_rule)?;
        end_all(&mut tx, id, "The rule was deleted.")
            .await
            .map_err(map_sqlx)?;
        sqlx::query("DELETE FROM alert_rules WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn apply(&self, id: Uuid, findings: &Findings) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        // Another leader waits here, and then sees what this one has done.
        let row = sqlx::query("SELECT * FROM alert_rules WHERE id = $1 AND enabled FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        let Some(row) = row else {
            return Ok(());
        };
        let rule = rule(&row)?;
        let rows = sqlx::query(
            "SELECT id, subject, state, started_at, good_since, bad_at, now() AS now
             FROM alert_incidents
             WHERE rule_id = $1 AND state <> 'resolved'",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let current: Vec<Course> = rows
            .iter()
            .map(|r| {
                Ok(Course {
                    subject: r.get("subject"),
                    state: stored(IncidentState::parse(r.get("state")), "incident state")?,
                    started_at: r.get("started_at"),
                    good_since: r.get("good_since"),
                    bad_at: r.get("bad_at"),
                })
            })
            .collect::<DomainResult<_>>()?;
        let findings = Findings {
            bad: findings
                .bad
                .iter()
                .map(|b| Bad {
                    subject: cut(&b.subject, MAX_SUBJECT_CHARS),
                    ..b.clone()
                })
                .collect(),
            ..findings.clone()
        };
        // The clock of the database, on which the times above are based.
        let now = rows.first().map_or_else(Utc::now, |r| r.get("now"));
        for next in next_steps(rule.settings.for_secs, &findings, &current, now) {
            let subject = match &next {
                Next::Start { bad, .. } | Next::Open(bad) | Next::Update(bad) => &bad.subject,
                Next::Good(s) | Next::Resolve(s) | Next::Forget(s) => s,
            };
            let known = rows
                .iter()
                .find(|r| r.get::<&str, _>("subject") == subject)
                .map(|r| r.get("id"));
            step(&mut tx, &rule, &next, known).await.map_err(map_sqlx)?;
        }
        note_silences(&mut tx, id).await.map_err(map_sqlx)?;
        announce(&mut tx, &rule).await.map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    async fn clean_up(&self) -> DomainResult<()> {
        for sql in [
            "DELETE FROM alert_incidents WHERE resolved_at < now() - make_interval(days => $1)",
            "DELETE FROM alert_silences WHERE until < now() - make_interval(days => $1)",
        ] {
            sqlx::query(sql)
                .bind(INCIDENTS_KEPT_DAYS)
                .execute(&self.pool)
                .await
                .map_err(map_sqlx)?;
        }
        Ok(())
    }

    async fn incidents(&self, filter: &IncidentFilter) -> DomainResult<(Vec<Incident>, i64)> {
        const SELECTED: &str = "FROM alert_incidents
             WHERE CASE WHEN $1::text IS NULL THEN state <> 'pending' ELSE state = $1 END
               AND ($2::text IS NULL OR severity = $2)";
        let state = filter.state.map(IncidentState::as_str);
        let severity = filter.severity.map(Severity::as_str);
        let total = sqlx::query_scalar(&format!("SELECT count(*) {SELECTED}"))
            .bind(state)
            .bind(severity)
            .fetch_one(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let rows = sqlx::query(&format!(
            "SELECT * {SELECTED} ORDER BY state = 'resolved', started_at DESC, id DESC
             LIMIT $3 OFFSET $4"
        ))
        .bind(state)
        .bind(severity)
        .bind(filter.limit)
        .bind(filter.offset)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let items = rows.iter().map(incident).collect::<DomainResult<_>>()?;
        Ok((items, total))
    }

    async fn incident(&self, id: i64) -> DomainResult<Option<Incident>> {
        let row = sqlx::query("SELECT * FROM alert_incidents WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx)?;
        row.as_ref().map(incident).transpose()
    }

    async fn events(&self, id: i64) -> DomainResult<Vec<IncidentEvent>> {
        let rows = sqlx::query(
            "SELECT * FROM (SELECT * FROM alert_events WHERE incident_id = $1
                            ORDER BY id DESC LIMIT $2) latest ORDER BY id",
        )
        .bind(id)
        .bind(MAX_EVENTS)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| IncidentEvent {
                at: r.get("at"),
                kind: r.get("kind"),
                actor: r.get("actor"),
                text: r.get("text"),
            })
            .collect())
    }

    async fn context(
        &self,
        from: DateTime<Utc>,
        around: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> DomainResult<Vec<ContextEntry>> {
        let rows = sqlx::query(
            "SELECT * FROM (SELECT * FROM (
                 SELECT created_at AS at, 'config_version' AS kind, version,
                        'Version ' || version || ' was applied by ' || author
                            || coalesce(': ' || note, '') AS text
                 FROM config_versions WHERE created_at BETWEEN $1 AND $2
                 UNION ALL
                 SELECT created_at, 'deployment', version,
                        'Deployment ' || id || ' of version ' || version || ' was started by '
                            || created_by
                 FROM deployments WHERE created_at BETWEEN $1 AND $2
                 UNION ALL
                 SELECT finished_at, 'deployment', version,
                        'Deployment ' || id || ' of version ' || version
                            || CASE state WHEN 'done' THEN ' was finished'
                                          ELSE ' was cancelled' END
                 FROM deployments WHERE finished_at BETWEEN $1 AND $2
                 UNION ALL
                 SELECT occurred_at, 'maintenance', NULL,
                        coalesce(target_id, '')
                            || CASE action WHEN 'cluster_node.maintenance_start'
                                           THEN ' was put in maintenance by '
                                           ELSE ' was put back in service by ' END
                            || coalesce(actor_email, 'unknown')
                 FROM audit_entries
                 WHERE occurred_at BETWEEN $1 AND $2 AND success
                   AND action IN ('cluster_node.maintenance_start', 'cluster_node.maintenance_end')
                 ) entries
                 ORDER BY abs(extract(epoch FROM at - $4)) LIMIT $3) nearest
             ORDER BY at",
        )
        .bind(from)
        .bind(to)
        .bind(MAX_CONTEXT)
        .bind(around)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows
            .iter()
            .map(|r| ContextEntry {
                at: r.get("at"),
                kind: r.get("kind"),
                text: r.get("text"),
                version: r.get("version"),
            })
            .collect())
    }

    async fn summary(&self) -> DomainResult<AlertSummary> {
        let r = sqlx::query(
            "SELECT count(*) FILTER (WHERE severity = 'critical') AS critical,
                    count(*) FILTER (WHERE severity = 'warning') AS warning,
                    count(*) FILTER (WHERE severity = 'info') AS info,
                    count(*) FILTER (WHERE acknowledged_at IS NULL) AS unacknowledged
             FROM alert_incidents WHERE state = 'open'",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(AlertSummary {
            critical: r.get("critical"),
            warning: r.get("warning"),
            info: r.get("info"),
            unacknowledged: r.get("unacknowledged"),
        })
    }

    async fn acknowledge(&self, id: i64, by: &str) -> DomainResult<Incident> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "UPDATE alert_incidents SET acknowledged_by = $2, acknowledged_at = now()
             WHERE id = $1 AND state = 'open' AND acknowledged_at IS NULL RETURNING *",
        )
        .bind(id)
        .bind(by)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        let Some(row) = row else {
            drop(tx);
            let current = self.incident(id).await?.ok_or_else(no_incident)?;
            return Err(DomainError::conflict(match current.acknowledged_by {
                Some(by) => format!("{by} has already acknowledged it"),
                None => "it is not open".into(),
            }));
        };
        event(&mut tx, id, "acknowledged", Some(by), "Acknowledged.")
            .await
            .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)?;
        incident(&row)
    }

    async fn note(&self, id: i64, by: &str, text: &str) -> DomainResult<()> {
        self.incident(id).await?.ok_or_else(no_incident)?;
        let mut connection = self.pool.acquire().await.map_err(map_sqlx)?;
        event(&mut connection, id, "note", Some(by), text)
            .await
            .map_err(map_sqlx)
    }

    async fn silences(&self) -> DomainResult<Vec<Silence>> {
        let rows = sqlx::query("SELECT * FROM alert_silences WHERE until > now() ORDER BY until")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(silence).collect())
    }

    async fn silence(&self, new: &NewSilence, by: &str) -> DomainResult<Silence> {
        let row = sqlx::query(
            "INSERT INTO alert_silences (rule_id, subject, until, reason, created_by)
             VALUES ($1, $2, $3, $4, $5) RETURNING *",
        )
        .bind(new.rule_id)
        .bind(&new.subject)
        .bind(new.until)
        .bind(&new.reason)
        .bind(by)
        .fetch_one(&self.pool)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(db) if db.is_foreign_key_violation() => no_rule(),
            _ => map_sqlx(e),
        })?;
        Ok(silence(&row))
    }

    async fn end_silence(&self, id: Uuid) -> DomainResult<()> {
        let done =
            sqlx::query("UPDATE alert_silences SET until = now() WHERE id = $1 AND until > now()")
                .bind(id)
                .execute(&self.pool)
                .await
                .map_err(map_sqlx)?;
        if done.rows_affected() == 0 {
            return Err(DomainError::not_found("no such silence"));
        }
        Ok(())
    }

    async fn claim(&self, limit: i64) -> DomainResult<Vec<Delivery>> {
        // The end is not sent before the start.
        let rows = sqlx::query(
            "WITH due AS (
                 SELECT o.id FROM alert_outbox o
                 WHERE o.sent_at IS NULL AND NOT o.gave_up AND o.next_at <= now()
                   AND (o.leased_until IS NULL OR o.leased_until < now())
                   AND NOT EXISTS (
                       SELECT 1 FROM alert_outbox e
                       WHERE e.incident_id = o.incident_id AND e.channel_id = o.channel_id
                         AND e.seq < o.seq AND e.sent_at IS NULL AND NOT e.gave_up)
                 ORDER BY o.seq LIMIT $1 FOR UPDATE SKIP LOCKED),
             taken AS (
                 UPDATE alert_outbox o
                 SET attempts = attempts + 1, leased_until = now() + interval '2 minutes'
                 FROM due WHERE o.id = due.id
                 RETURNING o.id AS outbox_id, o.seq, o.channel_id, o.event, o.incident_id)
             SELECT t.outbox_id, t.channel_id, t.event, i.*,
                    (SELECT text FROM alert_events e
                     WHERE e.incident_id = i.id AND e.kind = 'resolved'
                     ORDER BY e.id DESC LIMIT 1) AS ended
             FROM taken t JOIN alert_incidents i ON i.id = t.incident_id ORDER BY t.seq",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        rows.iter()
            .map(|r| {
                Ok(Delivery {
                    id: r.get("outbox_id"),
                    channel_id: r.get("channel_id"),
                    event: r.get("event"),
                    end: r.get("ended"),
                    incident: incident(r)?,
                })
            })
            .collect()
    }

    async fn sent(&self, id: Uuid, text: &str) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let incident: Option<i64> = sqlx::query_scalar(
            "UPDATE alert_outbox SET sent_at = now(), leased_until = NULL, error = NULL
             WHERE id = $1 AND sent_at IS NULL RETURNING incident_id",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if let Some(incident) = incident {
            event(&mut tx, incident, "notified", None, text)
                .await
                .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)
    }

    async fn failed(&self, id: Uuid, text: &str, give_up: bool) -> DomainResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row = sqlx::query(
            "UPDATE alert_outbox SET leased_until = NULL, error = $2,
                    gave_up = $3 OR created_at < now() - interval '1 hour',
                    next_at = now() + make_interval(secs => least(
                        600, 15 * power(2, least(attempts, 10))))
             WHERE id = $1 AND sent_at IS NULL
             RETURNING incident_id, channel_id, attempts, gave_up",
        )
        .bind(id)
        .bind(cut(text, MAX_EVENT_CHARS))
        .bind(give_up)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        if let Some(r) = row {
            // The attempts in between say nothing new.
            let gave_up: bool = r.get("gave_up");
            if gave_up {
                // Who never heard of the problem need not hear that it is over.
                sqlx::query(
                    "UPDATE alert_outbox o SET gave_up = true
                     WHERE incident_id = $1 AND channel_id = $2 AND event = 'resolved'
                       AND sent_at IS NULL
                       AND NOT EXISTS (
                           SELECT 1 FROM alert_outbox e
                           WHERE e.incident_id = $1 AND e.channel_id = $2
                             AND e.event <> 'resolved' AND NOT e.gave_up)",
                )
                .bind(r.get::<i64, _>("incident_id"))
                .bind(r.get::<Uuid, _>("channel_id"))
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
            }
            if gave_up || r.get::<i32, _>("attempts") == 1 {
                let text = if gave_up {
                    format!("Gave up. {text}")
                } else {
                    format!("{text} Iris tries again for an hour.")
                };
                event(&mut tx, r.get("incident_id"), "failed", None, &text)
                    .await
                    .map_err(map_sqlx)?;
            }
        }
        tx.commit().await.map_err(map_sqlx)
    }
}
