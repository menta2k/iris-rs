//! The list of the mail log: the results of mail and, while message details are recorded,
//! what happened before a result. The two are in different tables.

use iris_core::model::Search;
use iris_core::repo::MailRecordFilter;
use iris_core::DomainResult;
use sqlx::{postgres::PgRow, PgPool, Postgres, QueryBuilder};

use super::admin_search::predicate;
use super::map_sqlx;

const RESULTS: &str = "SELECT id, kumo_id, type, recipient, sender, from_header, domain, mailclass,
            classification, egress_source, routing_rule, diagnostic, response, next_attempt,
            occurred_at, size_bytes, cause
     FROM mail_records";
const RESULT_FIELDS: [&str; 7] = [
    "recipient",
    "sender",
    "kumo_id",
    "domain",
    "classification",
    "response",
    "routing_rule",
];

/// An event gets its id from its key, so that it is the same each time.
const EVENTS: &str =
    "SELECT md5(event_key || ' ' || extract(epoch FROM occurred_at)::text)::uuid AS id,
            kumo_id, type, recipient, sender, NULL AS from_header, domain, NULL AS mailclass,
            NULL AS classification, egress_source, routing_rule, NULL AS diagnostic, response,
            NULL::timestamptz AS next_attempt, occurred_at, size_bytes, cause
     FROM mail_events";
const EVENT_FIELDS: [&str; 6] = [
    "recipient",
    "sender",
    "kumo_id",
    "domain",
    "response",
    "routing_rule",
];

/// Events that are not attempts. Listed only if their type is asked for.
const UNASKED: &str =
    "'Reception', 'Delayed', 'AdminRebind', 'DeferredInjectionRebind', 'XferOut', 'XferIn'";

const NEWEST_FIRST: &str = " ORDER BY occurred_at DESC, id DESC";

/// What matches in one of the tables.
fn push_matches(
    sql: &mut QueryBuilder<'_, Postgres>,
    events: bool,
    filter: &MailRecordFilter,
    search: &Search,
) {
    let (source, fields): (&str, &[&str]) = if events {
        (EVENTS, &EVENT_FIELDS)
    } else {
        (RESULTS, &RESULT_FIELDS)
    };
    sql.push(source);
    if let Some(q) = search.query() {
        sql.push(" CROSS JOIN (SELECT lower(")
            .push_bind(q.to_owned())
            .push("::text) AS needle) AS search WHERE (")
            .push(predicate(fields, Some("occurred_at")))
            .push(")");
    } else {
        sql.push(" WHERE true");
    }
    if events && filter.kind.is_none() {
        sql.push(" AND type NOT IN (").push(UNASKED).push(")");
    }
    if let Some(since) = filter.since {
        sql.push(" AND occurred_at >= ").push_bind(since);
    }
    for (column, value) in [
        ("type", &filter.kind),
        ("egress_source", &filter.source),
        ("domain", &filter.domain),
        ("recipient", &filter.recipient),
        ("routing_rule", &filter.routing_rule),
        ("cause", &filter.cause),
    ] {
        if let Some(value) = value {
            sql.push(" AND ")
                .push(column)
                .push(" = ")
                .push_bind(value.clone());
        }
    }
    match &filter.classification {
        // Only a result is classified.
        Some(_) if events => {
            sql.push(" AND false");
        }
        Some(c) => {
            sql.push(" AND classification = ").push_bind(c.clone());
        }
        None => {}
    }
}

/// The number of all that match, and one page of them, the newest first. Each table gives
/// only as many of its newest as the page can need, which its index on the time finds.
pub(super) async fn rows(
    pool: &PgPool,
    filter: &MailRecordFilter,
    search: &Search,
) -> DomainResult<(u64, Vec<PgRow>)> {
    let mut count = QueryBuilder::new("SELECT (SELECT count(*) FROM (");
    push_matches(&mut count, false, filter, search);
    count.push(") AS results) + (SELECT count(*) FROM (");
    push_matches(&mut count, true, filter, search);
    count.push(") AS events)");
    let total: i64 = count
        .build_query_scalar()
        .fetch_one(pool)
        .await
        .map_err(map_sqlx)?;

    let page = search.page();
    let (limit, offset) = (page.limit() as i64, page.offset() as i64);
    let mut list = QueryBuilder::new("SELECT * FROM ((");
    for events in [false, true] {
        if events {
            list.push(") UNION ALL (");
        }
        push_matches(&mut list, events, filter, search);
        list.push(NEWEST_FIRST)
            .push(" LIMIT ")
            .push_bind(offset + limit);
    }
    list.push(")) AS entry")
        .push(NEWEST_FIRST)
        .push(" LIMIT ")
        .push_bind(limit)
        .push(" OFFSET ")
        .push_bind(offset);
    let rows = list.build().fetch_all(pool).await.map_err(map_sqlx)?;
    Ok((total as u64, rows))
}
