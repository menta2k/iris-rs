//! Shared SQL for the admin lists. The source must have one row per item.
//! Only repository-owned SQL fragments are interpolated. Every value is bound.
use iris_core::{model::Search, DomainResult};
use sqlx::{postgres::PgRow, PgPool, Postgres, QueryBuilder};

use super::map_sqlx;

/// Search individual fields, so a match cannot span adjacent columns.
/// Timestamps use chrono's RFC3339 output with AutoSi fractional precision.
pub(super) fn predicate(fields: &[&str], time: Option<&str>) -> String {
    let mut clauses: Vec<_> = fields
        .iter()
        .map(|column| format!("strpos(lower({column}), needle) > 0"))
        .collect();
    if let Some(time) = time {
        let utc = format!("({time} AT TIME ZONE 'UTC')");
        clauses.push(format!(
            r#"strpos(lower(
            to_char({utc}, 'YYYY-MM-DD"T"HH24:MI:SS') ||
            CASE WHEN date_trunc('second', {utc}) = {utc} THEN ''
                 WHEN date_trunc('milliseconds', {utc}) = {utc} THEN to_char({utc}, '.MS')
                 ELSE to_char({utc}, '.US') END || '+00:00'
        ), needle) > 0"#
        ));
    }
    clauses.join(" OR ")
}

/// The scope closure adds AND predicates (e.g. account ID) to both queries.
/// A separate count preserves the total for an out-of-range page.
pub(super) async fn rows(
    pool: &PgPool,
    search: &Search,
    source: &str,
    fields: &[&str],
    time: Option<&str>,
    scope: impl Fn(&mut QueryBuilder<'_, Postgres>),
) -> DomainResult<(u64, Vec<PgRow>)> {
    let base = |select: &str| {
        let mut query = QueryBuilder::new(format!("SELECT {select} FROM ({source}) AS entry "));
        if let Some(q) = search.query() {
            query
                .push("CROSS JOIN (SELECT lower(")
                .push_bind(q)
                .push("::text) AS needle) AS search WHERE (")
                .push(predicate(fields, time))
                .push(")");
        } else {
            query.push("WHERE true");
        }
        scope(&mut query);
        query
    };
    let total: i64 = base("count(*)")
        .build_query_scalar()
        .fetch_one(pool)
        .await
        .map_err(map_sqlx)?;
    let order = time.map_or_else(|| "email, id".to_owned(), |t| format!("{t} DESC, id DESC"));
    let page = search.page();
    let rows = base("entry.*")
        .push(" ORDER BY ")
        .push(order)
        .push(" LIMIT ")
        .push_bind(page.limit() as i64)
        .push(" OFFSET ")
        .push_bind(page.offset() as i64)
        .build()
        .fetch_all(pool)
        .await
        .map_err(map_sqlx)?;
    Ok((total as u64, rows))
}
