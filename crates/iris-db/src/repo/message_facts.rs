//! How messages were handled (spec 041): the filters of the search on it, and the
//! rows of one message with everything recorded.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use iris_core::investigation::{FactRow, Known};
use iris_core::message_event::FilterValues;
use iris_core::message_facts::MessageFacts;
use iris_core::message_filter::MessageFilters;
use iris_core::DomainResult;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, QueryBuilder, Row};

use super::map_sqlx;

/// The conditions of the filters, for the rows of `table`.
pub(super) fn push_filters(
    sql: &mut QueryBuilder<'_, Postgres>,
    table: &'static str,
    f: &MessageFilters,
) {
    let texts = [
        (" AND lower(submitted_by) = lower(", &f.submitted_by, ")"),
        (" AND submitted_via = ", &f.submitted_via, ""),
        (" AND source_address = ", &f.source_address, ""),
        (" AND egress_source = ", &f.vmta, ""),
        (" AND vmta_group = ", &f.group, ""),
        (" AND provider = ", &f.provider, ""),
        (" AND node = ", &f.node, ""),
    ];
    for (condition, value, end) in texts {
        if let Some(value) = value {
            sql.push(condition).push_bind(value.clone()).push(end);
        }
    }
    if let Some(code) = f.response_code {
        let (first, last) = code.range();
        sql.push(" AND response_code BETWEEN ")
            .push_bind(first)
            .push(" AND ")
            .push_bind(last);
    }
    // KumoMTA counts the attempts before the one of a record.
    if f.attempts_min.is_some() || f.attempts_max.is_some() {
        sql.push(" AND type IN ('TransientFailure', 'Delivery', 'Bounce')");
    }
    if let Some(min) = f.attempts_min {
        sql.push(" AND attempt >= ").push_bind(min - 1);
    }
    if let Some(max) = f.attempts_max {
        // An early attempt of a message that went on to more must not match.
        sql.push(" AND attempt <= ").push_bind(max - 1);
        for other in ["mail_events", "mail_records"] {
            sql.push(" AND NOT EXISTS (SELECT 1 FROM ")
                .push(other)
                .push(" later WHERE later.kumo_id = ")
                .push(table)
                .push(".kumo_id AND later.type IN ('TransientFailure', 'Delivery', 'Bounce')")
                .push(" AND later.attempt >= ")
                .push_bind(max)
                .push(")");
        }
    }
    if let Some(version) = f.config_version {
        sql.push(" AND config_version = ").push_bind(version);
    }
}

fn fact_row(r: &PgRow) -> FactRow {
    FactRow {
        at: r.get("occurred_at"),
        record_type: r.get("type"),
        attempt: r.get("attempt"),
        sender: r.get("sender"),
        recipient: r.get("recipient"),
        response: r.get("response"),
        peer: r.get("peer"),
        node: r.get("node"),
        cause: r.get("cause"),
        egress_source: r.get("egress_source"),
        routing_rule: r.get("routing_rule"),
        provider: r.get("provider"),
        next_attempt: r.get("next_attempt"),
        facts: MessageFacts {
            submitted_via: r.get("submitted_via"),
            submitted_by: r.get("submitted_by"),
            client_address: r.get("client_address"),
            submitted_at: r.get("submitted_at"),
            vmta_group: r.get("vmta_group"),
            source_address: r.get("source_address"),
            dkim_identity: r.get("dkim_identity"),
            response_code: r.get("response_code"),
            return_address: r.get("return_address"),
        },
        config_version: r.get("config_version"),
    }
}

/// All rows of a message between two times, in order, the result last among equals.
pub(super) async fn fact_rows(
    pool: &PgPool,
    message_id: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> DomainResult<Vec<FactRow>> {
    const COLUMNS: &str = "occurred_at, type, attempt, sender, recipient, response, peer, node,
         cause, egress_source, routing_rule, provider, submitted_via, submitted_by,
         client_address, submitted_at, vmta_group, source_address, dkim_identity,
         response_code, return_address, config_version";
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS}, NULL::timestamptz AS next_attempt, 0 AS final FROM mail_events
         WHERE kumo_id = $1 AND occurred_at BETWEEN $2 AND $3
         UNION ALL
         SELECT {COLUMNS}, next_attempt, 1 AS final FROM mail_records
         WHERE kumo_id = $1 AND occurred_at BETWEEN $2 AND $3
         ORDER BY occurred_at, final"
    ))
    .bind(message_id)
    .bind(from)
    .bind(to)
    .fetch_all(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(rows.iter().map(fact_row).collect())
}

async fn names(pool: &PgPool, sql: &str) -> DomainResult<Vec<String>> {
    sqlx::query_scalar(sql)
        .fetch_all(pool)
        .await
        .map_err(map_sqlx)
}

/// The names the configuration has now. Whether it notes facts is not known here.
pub(super) async fn known(pool: &PgPool) -> DomainResult<Known> {
    let (rules, groups, vmtas, dkim) = tokio::try_join!(
        names(pool, "SELECT name FROM routing_rules WHERE name <> ''"),
        names(pool, "SELECT name FROM vmta_groups"),
        names(pool, "SELECT name FROM vmtas"),
        names(
            pool,
            "SELECT lower(domain || '/' || selector) FROM dkim_domains WHERE enabled"
        ),
    )?;
    let kept: Vec<i64> = sqlx::query_scalar("SELECT version FROM config_versions")
        .fetch_all(pool)
        .await
        .map_err(map_sqlx)?;
    let current: Option<i64> = sqlx::query_scalar("SELECT version FROM config_state WHERE id = 1")
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx)?
        .flatten();
    Ok(Known {
        rules: rules.into_iter().collect(),
        groups: groups.into_iter().collect(),
        vmtas: vmtas.into_iter().collect(),
        dkim: dkim.into_iter().collect(),
        current_version: current,
        kept_versions: kept.into_iter().collect::<BTreeSet<_>>(),
        records_facts: false,
    })
}

/// What the filters with a choice offer. The nodes are those of recent mail.
pub(super) async fn filter_values(pool: &PgPool) -> DomainResult<FilterValues> {
    let (vmtas, groups, nodes) = tokio::try_join!(
        names(pool, "SELECT name FROM vmtas ORDER BY name"),
        names(pool, "SELECT name FROM vmta_groups ORDER BY name"),
        names(
            pool,
            "SELECT DISTINCT node FROM (SELECT node FROM mail_records
                 WHERE occurred_at > now() - interval '7 days' AND node IS NOT NULL
                 ORDER BY occurred_at DESC LIMIT 20000) recent ORDER BY node"
        ),
    )?;
    let config_versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM config_versions ORDER BY version DESC LIMIT 100")
            .fetch_all(pool)
            .await
            .map_err(map_sqlx)?;
    // The oldest kept version that notes them. The mail tables are too large to ask.
    let facts_since: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT min(created_at) FROM config_versions
         WHERE snapshot -> 'global' ->> 'record_message_facts' = 'true'",
    )
    .fetch_one(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(FilterValues {
        vmtas,
        groups,
        providers: iris_core::Provider::all()
            .map(|p| p.key().to_string())
            .collect(),
        nodes,
        config_versions,
        facts_since,
    })
}
