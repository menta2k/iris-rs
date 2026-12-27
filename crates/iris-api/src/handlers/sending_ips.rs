//! What is known about each sending address (spec 016 US2).

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use iris_core::analytics::{Dimension, Period, StatsFilter, StatsTable};
use iris_core::entity::Vmta;
use iris_core::ip_health::{assess, IpHealth};
use iris_core::{DomainError, Permission, Provider, WarmupSchedule, WarmupSource, WarmupStatus};
use iris_workers::warmup_signals;
use serde::Deserialize;
use serde_json::{json, Value};

use super::analytics::row;
use super::outbound::id;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const EVENTS: i64 = 50;

/// What all addresses need, read once.
struct Known {
    vmtas: Vec<Vmta>,
    health: Vec<IpHealth>,
    warmups: Vec<WarmupSchedule>,
    applied: Vec<WarmupSource>,
    day: StatsTable,
}

impl Known {
    async fn read(svc: &Services, now: DateTime<Utc>) -> Result<Self, DomainError> {
        let since = now - Duration::days(1);
        let all = StatsFilter::default();
        Ok(Self {
            vmtas: svc.outbound.list_vmtas().await?,
            health: svc.ip_health.list().await?,
            warmups: svc.warmups.list().await?,
            applied: super::warmup::applied(svc).await?,
            day: svc.analytics.table(Dimension::Source, since, &all).await?,
        })
    }

    /// Until a new name is applied, mail is counted under the old one. That is only known
    /// during a warm-up.
    fn source<'a>(&'a self, vmta: &'a Vmta) -> &'a str {
        let applied = self.applied.iter().find(|a| a.id == vmta.id);
        applied.map_or(&vmta.name, |a| &a.name)
    }

    /// The one that is not completed, or else the last one.
    fn warmup(&self, vmta: &Vmta) -> Option<&WarmupSchedule> {
        self.warmups.iter().find(|w| w.vmta_id == Some(vmta.id))
    }

    fn view(&self, svc: &Services, vmta: &Vmta) -> Value {
        let asked = svc.ip_checks.asks_lists(&vmta.ip_address);
        let health = self.health.iter().find(|h| h.ip == vmta.ip_address);
        let warmup = self.warmup(vmta);
        let signals = warmup_signals(&self.day, health, self.source(vmta));
        let limits = warmup
            .filter(|w| w.status != WarmupStatus::Completed)
            .map(|w| w.limits)
            .unwrap_or_default();
        let dns = health.and_then(|h| h.reverse_dns.as_ref());
        let (state, reasons) = assess(&signals, &limits, dns);
        json!({
            "vmta_id": vmta.id, "name": vmta.name, "ip": vmta.ip_address,
            "ehlo_domain": vmta.ehlo_domain, "enabled": vmta.enabled,
            "state": state, "reasons": reasons, "limits": limits,
            "day": row(&signals.counts, signals.deferrals_known, signals.complaints_known),
            "lists_asked": asked,
            "listed_on": health.filter(|_| asked).map(|h| &h.listed_on),
            "unknown_lists": health.filter(|_| asked).map(|h| &h.unknown_lists),
            "reverse_dns": dns, "checked_at": health.map(|h| h.checked_at),
            "warmup": warmup.map(|w| json!({
                "id": w.id, "status": w.status, "stage": w.stage, "days": w.plan.len(),
                "daily_limit": w.daily_limit(), "pause_reason": w.pause_reason,
            })),
        })
    }

    fn vmta(&self, text: &str) -> Result<&Vmta, DomainError> {
        let id = id(text)?;
        let vmta = self.vmtas.iter().find(|v| v.id == id);
        vmta.ok_or_else(|| DomainError::not_found("there is no such VMTA"))
    }
}

#[utoipa::path(get, path = "/api/v1/sending-ips", responses(
    (status = 200, description = "Per VMTA: `state` (`good`, `watch`, `bad` or `unknown`) and \
        `reasons`; numbers and rates of the last 24 hours in `day`; `listed_on` with `zone`, \
        `since` and `detail`, or null if it was not checked yet; `lists_asked` is false if no \
        blocklist is configured or the address is not public; `reverse_dns`; `warmup`"),
    (status = 403, description = "`vmta:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let known = Known::read(svc, Utc::now()).await?;
    let data: Vec<Value> = known.vmtas.iter().map(|v| known.view(svc, v)).collect();
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct SendingIpQuery {
    /// Of the numbers per provider: `24h`, `7d` (default), `30d` or `90d`.
    pub period: Option<String>,
}

async fn details(svc: &Services, pid: &str, period: Period) -> Result<Value, DomainError> {
    let now = Utc::now();
    let known = Known::read(svc, now).await?;
    let vmta = known.vmta(pid)?;
    let filter = StatsFilter {
        source: Some(known.source(vmta).to_string()),
        ..StatsFilter::default()
    };
    let table = svc
        .analytics
        .table(Dimension::Provider, period.start(now), &filter)
        .await?;
    let deferrals = table.deferrals_since.is_some();
    let providers: Vec<Value> = table
        .groups
        .iter()
        .map(|g| {
            let mut row = row(&g.counts, deferrals, g.complaints_known);
            let name = Provider::from_key(&g.key).map_or(g.key.as_str(), |p| p.name());
            row["provider"] = json!(g.key);
            row["name"] = json!(name);
            row
        })
        .collect();
    let mut view = known.view(svc, vmta);
    view["providers"] = json!(providers);
    view["deferrals_since"] = json!(table.deferrals_since);
    view["events"] = match known.warmup(vmta) {
        Some(w) => json!(svc.warmups.events(w.id, EVENTS).await?),
        None => json!([]),
    };
    Ok(view)
}

#[utoipa::path(get, path = "/api/v1/sending-ips/{vmta_id}", params(SendingIpQuery), responses(
    (status = 200, description = "As in the list, with `providers` (numbers and rates of the \
        period) and `events` of its warm-up, newest first"),
    (status = 400, description = "Unknown period"),
    (status = 403, description = "`vmta:read` is missing"),
    (status = 404, description = "No such VMTA"),
))]
pub async fn get(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(q): Query<SendingIpQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let period = Period::parse(q.period.as_deref().unwrap_or("7d"))?;
    let data = details(s.services()?, &pid, period).await?;
    Ok(Json(json!({ "data": data })))
}

#[utoipa::path(post, path = "/api/v1/sending-ips/{vmta_id}/check", params(SendingIpQuery), responses(
    (status = 200, description = "Asked the blocklists and DNS now; the same as reading it"),
    (status = 403, description = "`vmta:write` is missing"),
    (status = 404, description = "No such VMTA"),
))]
pub async fn check(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
    Query(q): Query<SendingIpQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let period = Period::parse(q.period.as_deref().unwrap_or("7d"))?;
    let svc = s.services()?;
    let vmta_id = id(&pid)?;
    let vmtas = svc.outbound.list_vmtas().await?;
    let vmta = vmtas.iter().find(|v| v.id == vmta_id);
    let vmta = vmta.ok_or_else(|| DomainError::not_found("there is no such VMTA"))?;
    svc.ip_checks.check(&vmta.ip_address).await?;
    let detail = json!({ "ip": vmta.ip_address });
    record_action(
        svc,
        &u,
        "sending_ip.check",
        ("vmta", pid.clone()),
        true,
        detail,
    )
    .await;
    Ok(Json(json!({ "data": details(svc, &pid, period).await? })))
}
