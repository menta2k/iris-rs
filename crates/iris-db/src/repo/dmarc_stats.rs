//! The DMARC aggregate reports counted together (see `iris_core::dmarc_stats`).

use iris_core::dmarc_stats::{DmarcCount, DmarcFilter, DmarcShare, DmarcSource, DmarcStats};
use iris_core::DomainResult;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

use super::map_sqlx;

/// Rows shown per list. A domain that many others forge has thousands of addresses.
const MOST_SOURCES: i64 = 25;
const MOST_NAMES: i64 = 100;
const MOST_DAYS: i64 = 180;

/// A message passes DMARC when DKIM or SPF passed in the name of the domain.
const PASS: &str = "(r.dkim_result = 'pass' OR r.spf_result = 'pass')";
/// Old reports were kept without their period: those count by the day they came.
const BEGAN: &str = "COALESCE(rep.date_begin, rep.received_at)";
/// `$1` domain, `$2` begin of the period, `$3` reporter; a null one does not narrow.
const ANY_REPORTER: &str = "FROM dmarc_records r JOIN dmarc_reports rep ON rep.id = r.report_id
     WHERE ($1::text IS NULL OR lower(rtrim(rep.domain, '.')) = $1)
       AND ($2::timestamptz IS NULL OR COALESCE(rep.date_begin, rep.received_at) >= $2)
       AND ($3::text IS NULL OR true)";
const ONE_REPORTER: &str = "FROM dmarc_records r JOIN dmarc_reports rep ON rep.id = r.report_id
     WHERE ($1::text IS NULL OR lower(rtrim(rep.domain, '.')) = $1)
       AND ($2::timestamptz IS NULL OR COALESCE(rep.date_begin, rep.received_at) >= $2)
       AND ($3::text IS NULL OR rep.org_name = $3)";

async fn rows(pool: &PgPool, sql: &str, filter: &DmarcFilter) -> DomainResult<Vec<PgRow>> {
    sqlx::query(sql)
        .bind(&filter.domain)
        .bind(filter.from)
        .bind(&filter.reporter)
        .fetch_all(pool)
        .await
        .map_err(map_sqlx)
}

/// Messages and passing messages by `name`, the largest first.
async fn shares(
    pool: &PgPool,
    name: &str,
    scope: &str,
    filter: &DmarcFilter,
) -> DomainResult<Vec<DmarcShare>> {
    let sql = format!(
        "SELECT COALESCE({name}, '') AS name, COALESCE(sum(r.count), 0)::bigint AS messages,
                COALESCE(sum(r.count) FILTER (WHERE {PASS}), 0)::bigint AS pass
         {scope} GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT {MOST_NAMES}"
    );
    let share = |r: &PgRow| DmarcShare {
        name: r.get("name"),
        messages: r.get("messages"),
        pass: r.get("pass"),
    };
    Ok(rows(pool, &sql, filter).await?.iter().map(share).collect())
}

async fn series(pool: &PgPool, filter: &DmarcFilter) -> DomainResult<Vec<DmarcShare>> {
    let sql = format!(
        "SELECT to_char({BEGAN} AT TIME ZONE 'UTC', 'YYYY-MM-DD') AS name,
                COALESCE(sum(r.count), 0)::bigint AS messages,
                COALESCE(sum(r.count) FILTER (WHERE {PASS}), 0)::bigint AS pass
         {ONE_REPORTER} GROUP BY 1 ORDER BY 1 DESC LIMIT {MOST_DAYS}"
    );
    let day = |r: &PgRow| DmarcShare {
        name: r.get("name"),
        messages: r.get("messages"),
        pass: r.get("pass"),
    };
    let newest_first = rows(pool, &sql, filter).await?;
    Ok(newest_first.iter().rev().map(day).collect())
}

async fn sources(pool: &PgPool, filter: &DmarcFilter) -> DomainResult<Vec<DmarcSource>> {
    let sql = format!(
        "SELECT COALESCE(r.source_ip, '') AS ip, COALESCE(sum(r.count), 0)::bigint AS total,
                COALESCE(sum(r.count) FILTER (WHERE {PASS}), 0)::bigint AS pass
         {ONE_REPORTER} GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT {MOST_SOURCES}"
    );
    let source = |r: &PgRow| {
        let (total, pass): (i64, i64) = (r.get("total"), r.get("pass"));
        DmarcSource {
            ip: r.get("ip"),
            total,
            pass,
            fail: total - pass,
        }
    };
    Ok(rows(pool, &sql, filter).await?.iter().map(source).collect())
}

pub(super) async fn stats(pool: &PgPool, filter: &DmarcFilter) -> DomainResult<DmarcStats> {
    let totals = format!(
        "SELECT COALESCE(sum(r.count), 0)::bigint AS total,
                COALESCE(sum(r.count) FILTER (WHERE {PASS}), 0)::bigint AS dmarc,
                COALESCE(sum(r.count) FILTER (WHERE r.spf_result = 'pass'), 0)::bigint AS spf,
                COALESCE(sum(r.count) FILTER (WHERE r.dkim_result = 'pass'), 0)::bigint AS dkim
         {ONE_REPORTER}"
    );
    let totals = rows(pool, &totals, filter).await?;
    let total = |column: &str| totals.first().map_or(0, |r| r.get::<i64, _>(column));
    let dispositions = format!(
        "SELECT COALESCE(NULLIF(lower(r.disposition), ''), 'none') AS label,
                COALESCE(sum(r.count), 0)::bigint AS count
         {ONE_REPORTER} GROUP BY 1 ORDER BY 2 DESC, 1"
    );
    let disposition = |r: &PgRow| DmarcCount {
        label: r.get("label"),
        count: r.get("count"),
    };
    let dispositions = rows(pool, &dispositions, filter).await?;
    Ok(DmarcStats {
        total_messages: total("total"),
        dmarc_pass: total("dmarc"),
        spf_pass: total("spf"),
        dkim_pass: total("dkim"),
        dispositions: dispositions.iter().map(disposition).collect(),
        top_sources: sources(pool, filter).await?,
        domains: shares(pool, "lower(rtrim(rep.domain, '.'))", ONE_REPORTER, filter).await?,
        reporters: shares(pool, "rep.org_name", ANY_REPORTER, filter).await?,
        series: series(pool, filter).await?,
    })
}
