//! What alert rules ask (spec 015 D2). Texts never contain addresses of recipients or
//! error messages, because they are sent to other systems.

use std::collections::HashSet;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iris_core::alert::{AlertKind, Bad, Findings, Params, RateBy};
use iris_core::analytics::{AnalyticsRepository, Dimension, GroupCounts, StatsFilter};
use iris_core::{AlertConditions, DomainResult};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

use super::{map_sqlx, PgAnalyticsRepository};

/// More say nothing new.
const MAX_SUBJECTS: i64 = 200;
/// Reports older than this say nothing about now.
const SILENT_SECS: i32 = 60;
/// A worker that failed must run for so long to count as working again.
const WORKS_AFTER_SECS: i32 = 60;
/// Statistics are counted every minute.
const STATISTICS_LATE: Duration = Duration::minutes(10);
/// Blocklists are asked every few hours.
const LISTING_VALID_HOURS: i32 = 24;
const MIN_SUPPRESSIONS: i64 = 50;

/// Nodes that report now.
const ALIVE: &str = "SELECT node_id FROM worker_status
    WHERE heartbeat_at > now() - make_interval(secs => $1::int)";

#[derive(Debug, Clone)]
pub struct PgAlertConditions {
    pool: PgPool,
}

fn time(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M UTC").to_string()
}

fn about_node(r: &PgRow, subject: String, text: String) -> Bad {
    Bad {
        subject,
        value: None,
        text,
        node: r.get("node_id"),
    }
}

/// There may be more than these.
fn is_cut(bad: &[Bad]) -> bool {
    i64::try_from(bad.len()).unwrap_or(i64::MAX) >= MAX_SUBJECTS
}

fn found(bad: Vec<Bad>) -> Findings {
    Findings {
        bad,
        ..Findings::default()
    }
}

/// The rate of one provider or source, in percent, if it is known, and of how many.
fn rate(kind: AlertKind, group: &GroupCounts, deferrals_known: bool) -> (Option<f64>, i64) {
    let counts = &group.counts;
    let rates = counts.rates(deferrals_known, group.complaints_known);
    let finished = counts.delivered + counts.bounced + counts.expired;
    let (rate, of) = match kind {
        AlertKind::DeferralRate => (rates.deferral_rate, counts.deferred + counts.attempts_since),
        AlertKind::ComplaintRate => (rates.complaint_rate, counts.delivered),
        _ => (
            rates.delivery_rate.map(|delivered| 1.0 - delivered),
            finished,
        ),
    };
    (rate.map(|r| r * 100.0), of)
}

fn group_name(group: &GroupCounts) -> String {
    if group.key.is_empty() {
        "(none)".into()
    } else {
        group.key.clone()
    }
}

impl PgAlertConditions {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn workers(&self) -> sqlx::Result<Findings> {
        // The workers of a node that is silent are one problem, with a rule of its own.
        let rows = sqlx::query(&format!(
            "SELECT node_id, worker, state, heartbeat_at,
                    heartbeat_at < now() - make_interval(secs => $1::int) AS silent,
                    node_id IN ({ALIVE}) AS alive
             FROM worker_status
             WHERE state <> 'stopped'
               AND (state = 'waiting' OR heartbeat_at < now() - make_interval(secs => $1::int)
                    OR (restarts > 0 AND started_at > now() - make_interval(secs => $2::int)))
             ORDER BY heartbeat_at, node_id, worker"
        ))
        .bind(SILENT_SECS)
        .bind(WORKS_AFTER_SECS)
        .fetch_all(&self.pool)
        .await?;
        let name = |r: &PgRow| {
            format!(
                "{} on {}",
                r.get::<String, _>("worker"),
                r.get::<String, _>("node_id")
            )
        };
        // One that was just started again may fail again.
        let (sure, unsure): (Vec<_>, Vec<_>) = rows.iter().partition(|r| {
            r.get("alive") && (r.get("silent") || r.get::<&str, _>("state") == "waiting")
        });
        let bad = sure.into_iter().map(|r| {
            let text = if r.get("silent") {
                format!("It has done nothing since {}.", time(r.get("heartbeat_at")))
            } else {
                "It fails again and again. System Status shows the error.".into()
            };
            about_node(r, name(r), text)
        });
        Ok(Findings {
            bad: bad.collect(),
            unknown: unsure.into_iter().map(name).collect(),
            incomplete: false,
        })
    }

    async fn nodes(&self) -> sqlx::Result<Findings> {
        // Outside a cluster, Iris itself cannot notice that it is gone.
        let rows = sqlx::query(
            "SELECT n.node_id, true AS iris, max(w.heartbeat_at) AS last
             FROM cluster_nodes n LEFT JOIN worker_status w ON w.node_id = n.node_id
             GROUP BY n.node_id
             HAVING coalesce(max(w.heartbeat_at), '-infinity')
                    < now() - make_interval(secs => $1::int)
             UNION ALL
             SELECT node_id, false, seen_at FROM node_queue_state
             WHERE tried_at > now() - make_interval(secs => $1::int)
               AND coalesce(seen_at, '-infinity') < now() - make_interval(secs => $1::int)
             ORDER BY node_id",
        )
        .bind(SILENT_SECS)
        .fetch_all(&self.pool)
        .await?;
        let bad = rows.iter().map(|r| {
            let what = if r.get("iris") {
                "Iris on it does not report"
            } else {
                "Its KumoMTA does not answer Iris"
            };
            let last: Option<DateTime<Utc>> = r.get("last");
            let since = last.map_or("; it never did".into(), |at| format!(" since {}", time(at)));
            about_node(r, r.get("node_id"), format!("{what}{since}."))
        });
        Ok(found(bad.collect()))
    }

    async fn configuration(&self) -> sqlx::Result<Findings> {
        let deploying: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM deployments WHERE state IN ('running', 'stopped'))",
        )
        .fetch_one(&self.pool)
        .await?;
        if deploying {
            return Ok(Findings::not_known());
        }
        let rows = sqlx::query(&format!(
            "SELECT n.node_id, n.node_id IN ({ALIVE}) AS alive, c.version
             FROM cluster_nodes n CROSS JOIN config_state c
             WHERE c.checksum <> ''
               AND (n.adopted_epoch < c.epoch OR n.adopted_checksum <> c.checksum)
             ORDER BY n.node_id"
        ))
        .bind(SILENT_SECS)
        .fetch_all(&self.pool)
        .await?;
        let (alive, dead): (Vec<_>, Vec<_>) = rows.iter().partition(|r| r.get("alive"));
        let bad = alive.into_iter().map(|r| {
            let version: Option<i64> = r.get("version");
            let version = version.map_or(String::new(), |v| format!(", version {v}"));
            let text = format!("It does not run the published configuration{version}.");
            about_node(r, r.get("node_id"), text)
        });
        Ok(Findings {
            bad: bad.collect(),
            unknown: dead.into_iter().map(|r| r.get("node_id")).collect(),
            incomplete: false,
        })
    }

    async fn deployments(&self) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT d.id, d.version,
                    (SELECT string_agg(n.node_id, ', ' ORDER BY n.position)
                     FROM deployment_nodes n
                     WHERE n.deployment_id = d.id AND n.state = 'failed') AS failed
             FROM deployments d WHERE d.state = 'stopped'",
        )
        .fetch_all(&self.pool)
        .await?;
        let bad = rows.iter().map(|r| {
            let failed: Option<String> = r.get("failed");
            let at = failed.map_or(String::new(), |nodes| format!(" at {nodes}"));
            let version: i64 = r.get("version");
            Bad {
                subject: format!("deployment {}", r.get::<i64, _>("id")),
                value: None,
                text: format!(
                    "The deployment of version {version} stopped{at} and waits for a decision."
                ),
                node: None,
            }
        });
        Ok(found(bad.collect()))
    }

    /// Whether the queues of a node are not known now.
    async fn queues_missing(&self) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM node_queue_state q
                 WHERE q.tried_at > now() - make_interval(secs => $1::int)
                   AND coalesce(q.seen_at, '-infinity') < now() - make_interval(secs => $1::int))
             OR EXISTS (
                 SELECT 1 FROM cluster_nodes n
                 WHERE NOT EXISTS (
                     SELECT 1 FROM node_queue_state q WHERE q.node_id = n.node_id
                       AND q.seen_at > now() - make_interval(secs => $1::int)))
             OR NOT EXISTS (
                 SELECT 1 FROM node_queue_state
                 WHERE seen_at > now() - make_interval(secs => $1::int))",
        )
        .bind(SILENT_SECS)
        .fetch_one(&self.pool)
        .await
    }

    /// KumoMTA is asked for the age of some queues at a time only.
    async fn queues_without_age(&self) -> sqlx::Result<HashSet<String>> {
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT queue FROM node_queues WHERE messages > 0 AND oldest_at IS NULL",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(names.into_iter().collect())
    }

    async fn queues(&self, kind: AlertKind, limit: f64) -> sqlx::Result<Findings> {
        let (value, text): (&str, fn(f64) -> String) = if kind == AlertKind::QueueSize {
            ("sum(q.messages)::float8", |v| {
                format!("{v:.0} messages wait in it.")
            })
        } else {
            (
                "extract(epoch FROM now() - min(q.oldest_at))::float8 / 3600",
                |v| format!("Its oldest message has waited {v:.1} hours."),
            )
        };
        let rows = sqlx::query(&format!(
            "SELECT q.queue, {value} AS value FROM node_queues q
             JOIN node_queue_state s ON s.node_id = q.node_id
             WHERE q.messages > 0 AND s.seen_at > now() - make_interval(secs => $1::int)
             GROUP BY q.queue HAVING {value} > $2 ORDER BY 2 DESC, 1 LIMIT $3"
        ))
        .bind(SILENT_SECS)
        .bind(limit)
        .bind(MAX_SUBJECTS)
        .fetch_all(&self.pool)
        .await?;
        let bad: Vec<_> = rows
            .iter()
            .map(|r| {
                let value: f64 = r.get("value");
                Bad {
                    subject: r.get("queue"),
                    value: Some(value),
                    text: text(value),
                    node: None,
                }
            })
            .collect();
        let unknown = if kind == AlertKind::QueueAge {
            self.queues_without_age().await?
        } else {
            HashSet::new()
        };
        Ok(Findings {
            incomplete: is_cut(&bad) || self.queues_missing().await?,
            bad,
            unknown,
        })
    }

    async fn rates(&self, kind: AlertKind, p: &Params) -> DomainResult<Findings> {
        let now = Utc::now();
        // Whole hours, so one to two of them. In the wider window, a group that has too
        // few messages now but had enough before is "not known": sending less is no cure.
        let (hours, wider) = if kind == AlertKind::ComplaintRate {
            (24, 48)
        } else {
            (1, 24)
        };
        let filter = StatsFilter {
            provider: p.provider.clone(),
            source: p.source.clone(),
        };
        let by = match p.by {
            Some(RateBy::Source) => Dimension::Source,
            _ => Dimension::Provider,
        };
        let statistics = PgAnalyticsRepository::new(self.pool.clone());
        let table = statistics
            .table(by, now - Duration::hours(hours), &filter)
            .await?;
        if table.updated_at.is_none_or(|at| now - at > STATISTICS_LATE) {
            return Ok(Findings::not_known());
        }
        let before = statistics
            .table(by, now - Duration::hours(wider), &filter)
            .await?;
        let limit = p.limit.unwrap_or_default();
        let least = p.min_messages.unwrap_or_default();
        let name = match kind {
            AlertKind::DeferralRate => "attempts were put off",
            AlertKind::ComplaintRate => "delivered messages were complained about",
            _ => "messages were refused or expired",
        };
        let known = table.deferrals_since.is_some();
        let mut unknown: HashSet<String> = before
            .groups
            .iter()
            .filter(|g| rate(kind, g, known).1 >= least)
            .map(group_name)
            .collect();
        let mut bad: Vec<(f64, Bad)> = vec![];
        for group in &table.groups {
            let (Some(value), of) = rate(kind, group, known) else {
                continue;
            };
            if of < least {
                continue;
            }
            let subject = group_name(group);
            unknown.remove(&subject);
            if value > limit {
                let found = Bad {
                    subject,
                    value: Some(value),
                    text: format!("{value:.2}% of {of} {name}."),
                    node: None,
                };
                bad.push((value, found));
            }
        }
        bad.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(Findings {
            bad: bad.into_iter().map(|(_, b)| b).collect(),
            unknown,
            incomplete: false,
        })
    }

    async fn certificates(&self, days: i64) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT domain, expires_at, extract(epoch FROM expires_at - now())::float8 / 86400
                    AS value
             FROM acme_certificates
             WHERE status <> 'simulated'
               AND expires_at < now() + make_interval(days => $1::int)
             ORDER BY expires_at LIMIT $2",
        )
        .bind(i32::try_from(days).unwrap_or(i32::MAX))
        .bind(MAX_SUBJECTS)
        .fetch_all(&self.pool)
        .await?;
        let bad: Vec<_> = rows
            .iter()
            .map(|r| {
                let value: f64 = r.get("value");
                let verb = if value < 0.0 { "expired" } else { "expires" };
                Bad {
                    subject: r.get("domain"),
                    value: Some(value),
                    text: format!("Its certificate {verb} on {}.", time(r.get("expires_at"))),
                    node: None,
                }
            })
            .collect();
        Ok(Findings {
            incomplete: is_cut(&bad),
            ..found(bad)
        })
    }

    async fn domains(&self) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT domain, status,
                    (SELECT string_agg(r ->> 'check', ', ') FROM jsonb_array_elements(results) r
                     WHERE 'failing' IN (r ->> 'status', r ->> 'last_known')) AS checks
             FROM domain_health WHERE status IN ('failing', 'unknown') ORDER BY domain",
        )
        .fetch_all(&self.pool)
        .await?;
        let (failing, unknown): (Vec<_>, Vec<_>) = rows
            .iter()
            .partition(|r| r.get::<String, _>("status") == "failing");
        let bad = failing.into_iter().map(|r| {
            let checks: Option<String> = r.get("checks");
            Bad {
                subject: r.get("domain"),
                value: None,
                text: format!("Failing checks: {}.", checks.unwrap_or_default()),
                node: None,
            }
        });
        Ok(Findings {
            bad: bad.collect(),
            unknown: unknown.into_iter().map(|r| r.get("domain")).collect(),
            incomplete: false,
        })
    }

    async fn listings(&self) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT ip, (SELECT string_agg(l ->> 'zone', ', ')
                         FROM jsonb_array_elements(listed_on) l) AS lists,
                    checked_at < now() - make_interval(hours => $1::int) AS late
             FROM ip_health
             WHERE jsonb_array_length(listed_on) > 0
                OR checked_at < now() - make_interval(hours => $1::int)
             ORDER BY ip",
        )
        .bind(LISTING_VALID_HOURS)
        .fetch_all(&self.pool)
        .await?;
        let mut unknown = HashSet::new();
        let mut bad = vec![];
        for r in &rows {
            let (ip, lists): (String, Option<String>) = (r.get("ip"), r.get("lists"));
            match lists {
                Some(lists) if !r.get::<bool, _>("late") => bad.push(Bad {
                    subject: ip,
                    value: None,
                    text: format!("It is on {lists}."),
                    node: None,
                }),
                _ => {
                    unknown.insert(ip);
                }
            }
        }
        Ok(Findings {
            bad,
            unknown,
            incomplete: false,
        })
    }

    /// One problem per proxy, whoever needs it.
    async fn proxy_routes(&self) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT coalesce(nullif(endpoint, ''), owner_node) AS subject, max(endpoint) AS endpoint,
                    string_agg(DISTINCT owner_node, ', ' ORDER BY owner_node)
                        FILTER (WHERE failing) AS owners,
                    string_agg(DISTINCT node_id, ', ' ORDER BY node_id) FILTER (WHERE failing)
                        AS nodes,
                    count(DISTINCT ip) FILTER (WHERE failing) AS ips,
                    bool_or(NOT known) AS partly
             FROM (SELECT *, fresh AND state NOT IN ('works', 'unknown') AS failing,
                          fresh AND state <> 'unknown' AS known
                   FROM (SELECT *, checked_at > now() - make_interval(secs => $1::int) AS fresh
                         FROM proxy_route_checks) c) r
             WHERE (endpoint <> '' OR state = 'no_proxy')
               AND in_use AND (fresh OR node_id IN (SELECT node_id FROM cluster_nodes))
             GROUP BY 1 ORDER BY 1",
        )
        .bind(iris_core::proxy_route::STALE_AFTER_SECS)
        .fetch_all(&self.pool)
        .await?;
        let (bad, rest): (Vec<_>, Vec<_>) = rows.iter().partition(|r| r.get::<i64, _>("ips") > 0);
        let unknown = rest.into_iter().filter(|r| r.get("partly"));
        let text = |r: &PgRow| {
            let nodes: String = r.get("nodes");
            let ips: i64 = r.get("ips");
            let addresses = if ips == 1 { "address" } else { "addresses" };
            let owner: Option<String> = r.get("owners");
            let of = owner.map_or(String::new(), |o| format!(" of {o}"));
            let why = if r.get::<&str, _>("endpoint").is_empty() {
                "that node has no proxy"
            } else {
                "the proxy there does not work for them"
            };
            format!("{nodes} cannot send from {ips} {addresses}{of}: {why}. Self Test shows more.")
        };
        Ok(Findings {
            bad: bad
                .into_iter()
                .map(|r| Bad {
                    subject: r.get("subject"),
                    value: None,
                    text: text(r),
                    // Only if it is one.
                    node: r
                        .get::<Option<String>, _>("owners")
                        .filter(|o| !o.contains(',')),
                })
                .collect(),
            unknown: unknown.map(|r| r.get("subject")).collect(),
            incomplete: false,
        })
    }

    /// Spec 033. The problem of a repair is not in the text, because it may name files.
    async fn database(&self) -> sqlx::Result<Findings> {
        let moved = sqlx::query(
            "SELECT number, server, switched_at FROM database_switches
             WHERE switched_at > now() - interval '1 hour' ORDER BY number",
        )
        .fetch_all(&self.pool)
        .await?;
        let failed = sqlx::query(
            "SELECT server, node_id, tried_at FROM database_repairs
             WHERE problem <> '' ORDER BY server",
        )
        .fetch_all(&self.pool)
        .await?;
        let moved = moved.iter().map(|r| {
            let server: String = r.get("server");
            Bad {
                subject: format!("switch {}", r.get::<i64, _>("number")),
                value: None,
                text: format!(
                    "{server} is the primary since {}.",
                    time(r.get("switched_at"))
                ),
                node: None,
            }
        });
        let failed = failed.iter().map(|r| {
            let text = format!(
                "It does not follow the primary, and the repair failed at {}. The log of Iris on \
                 this node shows why.",
                time(r.get("tried_at"))
            );
            about_node(r, r.get("server"), text)
        });
        Ok(found(moved.chain(failed).collect()))
    }

    async fn warmups(&self) -> sqlx::Result<Findings> {
        let rows = sqlx::query(
            "SELECT v.name, w.pause_reason FROM warmup_schedules w JOIN vmtas v ON v.id = w.vmta_id
             WHERE w.status = 'paused' AND w.paused_by_iris ORDER BY v.name",
        )
        .fetch_all(&self.pool)
        .await?;
        let bad = rows.iter().map(|r| Bad {
            subject: r.get("name"),
            value: None,
            text: r
                .get::<Option<String>, _>("pause_reason")
                .unwrap_or_default(),
            node: None,
        });
        Ok(found(bad.collect()))
    }

    async fn suppressions(&self, times: f64) -> sqlx::Result<Findings> {
        let row = sqlx::query(
            "SELECT count(*) FILTER (WHERE created_at > now() - interval '1 hour') AS last_hour,
                    count(*) FILTER (WHERE created_at <= now() - interval '1 hour')::float8
                        / (7 * 24) AS average
             FROM suppression_entries
             WHERE created_at > now() - interval '7 days 1 hour'
               AND source NOT IN ('manual', 'import', 'log-import')",
        )
        .fetch_one(&self.pool)
        .await?;
        let (last, average): (i64, f64) = (row.get("last_hour"), row.get("average"));
        #[allow(clippy::cast_precision_loss)]
        let value = last as f64;
        if last < MIN_SUPPRESSIONS || value <= times * average {
            return Ok(Findings::default());
        }
        Ok(found(vec![Bad {
            subject: "suppressions".into(),
            value: Some(value),
            text: format!(
                "{last} addresses in the last hour; the average of 7 days is {average:.1}."
            ),
            node: None,
        }]))
    }
}

#[async_trait]
impl AlertConditions for PgAlertConditions {
    async fn find(&self, kind: AlertKind, params: &Params) -> DomainResult<Findings> {
        let limit = params.limit.unwrap_or_default();
        match kind {
            AlertKind::WorkerStalled => self.workers().await,
            AlertKind::NodeSilent => self.nodes().await,
            AlertKind::ConfigNotTaken => self.configuration().await,
            AlertKind::DeploymentStopped => self.deployments().await,
            AlertKind::QueueSize | AlertKind::QueueAge => self.queues(kind, limit).await,
            AlertKind::BounceRate | AlertKind::DeferralRate | AlertKind::ComplaintRate => {
                return self.rates(kind, params).await
            }
            AlertKind::CertificateExpiry => {
                self.certificates(params.days.unwrap_or_default()).await
            }
            AlertKind::DomainFailing => self.domains().await,
            AlertKind::IpListed => self.listings().await,
            AlertKind::WarmupPaused => self.warmups().await,
            AlertKind::ProxyRouteFailing => self.proxy_routes().await,
            AlertKind::DatabaseMoved => self.database().await,
            AlertKind::SuppressionsRising => self.suppressions(limit).await,
        }
        .map_err(map_sqlx)
    }
}
