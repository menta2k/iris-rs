//! Statistics by mailbox provider and source (spec 013).

use axum::extract::{Query, State};
use axum::Json;
use chrono::{DateTime, Duration, DurationRound, Utc};
use iris_core::analytics::{Counts, Dimension, Period, StatsFilter};
use iris_core::{DomainError, Permission, Provider};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

/// Reasons are read from raw records, which are many.
const MAX_REASON_DAYS: i64 = 30;

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct AnalyticsQuery {
    /// `24h`, `7d` (default), `30d` or `90d`.
    pub period: Option<String>,
    /// Key of a provider, such as `google`.
    pub provider: Option<String>,
    /// Name of the VMTA that sent it.
    pub source: Option<String>,
}

impl AnalyticsQuery {
    fn checked(self) -> Result<(Period, StatsFilter), DomainError> {
        let period = Period::parse(self.period.as_deref().unwrap_or("7d"))?;
        let given = |v: Option<String>| v.filter(|v| !v.is_empty());
        let filter = StatsFilter {
            provider: given(self.provider),
            source: given(self.source),
        };
        if let Some(key) = &filter.provider {
            Provider::from_key(key)
                .filter(|p| !p.is_internal())
                .ok_or_else(|| DomainError::validation("unknown provider"))?;
        }
        if filter.source.as_ref().is_some_and(|s| s.contains('\0')) {
            return Err(DomainError::validation("invalid source"));
        }
        Ok((period, filter))
    }
}

pub(super) fn row(counts: &Counts, deferrals_known: bool, complaints_known: bool) -> Value {
    let mut row = json!(counts);
    let rates = json!(counts.rates(deferrals_known, complaints_known));
    if let (Some(row), Value::Object(rates)) = (row.as_object_mut(), rates) {
        row.extend(rates);
    }
    row
}

async fn table(
    s: &AppState,
    u: &AuthUser,
    by: Dimension,
    q: AnalyticsQuery,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let (period, filter) = q.checked()?;
    let since = period.start(Utc::now());
    let table = s.services()?.analytics.table(by, since, &filter).await?;
    let deferrals = table.deferrals_since.is_some();
    let rows: Vec<Value> = table
        .groups
        .iter()
        .map(|g| {
            let mut row = row(&g.counts, deferrals, g.complaints_known);
            match by {
                Dimension::Provider => {
                    let name = Provider::from_key(&g.key).map_or(g.key.as_str(), |p| p.name());
                    row["provider"] = json!(g.key);
                    row["name"] = json!(name);
                }
                Dimension::Source => row["source"] = json!(g.key),
            }
            row
        })
        .collect();
    let total = table
        .groups
        .iter()
        .fold(Counts::default(), |sum, g| sum + g.counts);
    let complaints = table.groups.iter().any(|g| g.complaints_known);
    Ok(Json(json!({ "data": {
        "rows": rows,
        "total": row(&total, deferrals, complaints),
        "deferrals_since": table.deferrals_since,
        "deferrals_partial": deferrals && total.deferrals_partial(),
        "updated_at": table.updated_at,
        "counted_from": table.counted_from,
    } })))
}

#[utoipa::path(get, path = "/api/v1/analytics/providers", params(AnalyticsQuery), responses(
    (status = 200, description = "Numbers and rates per mailbox provider, most mail first. Rates \
        are from 0 to 1, or null if they cannot be known; `few` marks fewer than 100 messages. \
        `deferrals_since`: \
        first record of failed attempts in the period; `deferrals_partial`: they were recorded for \
        only a part of it, which the rate is based on. `counted_from`: older mail is \
        still being counted"),
    (status = 400, description = "Unknown period or provider"),
    (status = 403, description = "`dashboard:read` is missing"),
))]
pub async fn providers(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    table(&s, &u, Dimension::Provider, q).await
}

#[utoipa::path(get, path = "/api/v1/analytics/sources", params(AnalyticsQuery), responses(
    (status = 200, description = "The same per sending VMTA"),
    (status = 400, description = "Unknown period or provider"),
    (status = 403, description = "`dashboard:read` is missing"),
))]
pub async fn sources(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    table(&s, &u, Dimension::Source, q).await
}

#[utoipa::path(get, path = "/api/v1/analytics/timeline", params(AnalyticsQuery), responses(
    (status = 200, description = "The course by hour for `24h`, else by day (UTC). Times without \
        mail are left out"),
    (status = 400, description = "Unknown period or provider"),
    (status = 403, description = "`dashboard:read` is missing"),
))]
pub async fn timeline(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let (period, filter) = q.checked()?;
    let since = period.start(Utc::now());
    let analytics = &s.services()?.analytics;
    let points = analytics.timeline(since, period.by_hour(), &filter).await?;
    Ok(Json(json!({ "data": points })))
}

#[utoipa::path(get, path = "/api/v1/analytics/reasons", params(AnalyticsQuery), responses(
    (status = 200, description = "The 20 most frequent answers among the latest 20,000 bounces and \
        20,000 failed attempts of at most 30 days, without addresses and ids"),
    (status = 400, description = "Unknown period or provider"),
    (status = 403, description = "`mail:read` is missing"),
))]
pub async fn reasons(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AnalyticsQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let (period, filter) = q.checked()?;
    let since = Utc::now() - Duration::days(period.days().min(MAX_REASON_DAYS));
    let reasons = s.services()?.analytics.reasons(since, &filter).await?;
    Ok(Json(json!({ "data": reasons })))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct ActivityQuery {
    /// Number of hourly buckets including the in-progress hour.
    pub hours: u32,
}

impl ActivityQuery {
    /// The end of the running hour.
    fn end(&self) -> Result<DateTime<Utc>, DomainError> {
        if !matches!(self.hours, 1 | 6 | 24 | 168 | 720) {
            return Err(DomainError::validation("Choose 1, 6, 24, 168 or 720 hours"));
        }
        let hour = Duration::hours(1);
        let this = Utc::now().duration_trunc(hour);
        Ok(this.map_err(|_| DomainError::internal("Invalid time"))? + hour)
    }
}

#[utoipa::path(get, path = "/api/v1/analytics/routing-rules", params(ActivityQuery), responses(
    (status = 200, description = "Numbers and rates per routing rule, by the name it had then, most \
        mail first. An empty `rule` is mail that no rule matched. Mail from before rules were \
        recorded is left out"),
    (status = 400, description = "Unsupported range"),
    (status = 403, description = "`dashboard:read` is missing"),
))]
pub async fn routing_rules(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<ActivityQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let since = q.end()? - Duration::hours(i64::from(q.hours));
    let table = s.services()?.analytics.rules(since).await?;
    let deferrals = table.deferrals_since.is_some();
    let rows = table.groups.iter().map(|g| {
        let mut row = row(&g.counts, deferrals, false);
        row["rule"] = json!(g.key);
        row
    });
    Ok(Json(json!({ "data": {
        "rows": rows.collect::<Vec<_>>(),
        "deferrals_since": table.deferrals_since,
        "updated_at": table.updated_at,
    } })))
}

#[utoipa::path(get, path = "/api/v1/dashboard/activity", params(ActivityQuery), responses(
    (status = 200, description = "Hourly activity for the selected and preceding periods. Empty hours are omitted. End is exclusive."),
    (status = 400, description = "Unsupported range"),
    (status = 403, description = "Dashboard access required"),
))]
pub async fn activity(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<ActivityQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::DashboardRead)?;
    let end = q.end()?;
    let since = end - Duration::hours(2 * i64::from(q.hours));
    let points = s
        .services()?
        .analytics
        .timeline(since, true, &StatsFilter::default())
        .await?;
    Ok(Json(json!({"data": points, "end":end})))
}
