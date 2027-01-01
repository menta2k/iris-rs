//! Read-only evidence about the configured and adopted limits of one VMTA.

use axum::extract::{Path, Query, State};
use axum::Json;
use chrono::{DateTime, Utc};
use iris_core::effective_limits::{allocation_parts, shares_limits, WarmupRate};
use iris_core::snapshot::ResolvedGlobalSettings;
use iris_core::{DomainError, Permission};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::outbound::id;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct LimitsQuery {
    /// Inspect a named node's recorded policy. Requires cluster:read.
    pub node_id: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Measure {
    key: &'static str,
    unit: &'static str,
    origin: &'static str,
    scope: &'static str,
    configured: Option<f64>,
    applied: Option<f64>,
    reason: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
struct NodeEvidence {
    id: String,
    maintenance: bool,
    adoption: &'static str,
    shared: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Allocation {
    mode: &'static str,
    parts: Option<usize>,
    participants: usize,
    adopted: usize,
    saved_shared: bool,
    published_shared: Option<bool>,
    nodes: Option<Vec<NodeEvidence>>,
}

#[derive(Debug, Serialize, ToSchema)]
struct AllowanceUsage {
    used: u64,
    remaining: u64,
    window_started_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Limits {
    vmta_id: Uuid,
    node_id: Option<String>,
    observed_at: DateTime<Utc>,
    enabled: bool,
    schedule: Option<&'static str>,
    valkey: &'static str,
    limits: Vec<Measure>,
    allocation: Allocation,
    usage: Option<AllowanceUsage>,
    warnings: Vec<&'static str>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LimitsResponse {
    data: Limits,
}

fn positive_number(value: u32) -> Option<f64> {
    (value > 0).then(|| f64::from(value))
}

fn configured_connections(global: &ResolvedGlobalSettings) -> Option<f64> {
    positive_number(global.path_tuning.max_connections_per_source).or_else(|| {
        (global.cluster_throttles && !global.suppression_redis_url.is_empty()).then_some(32.0)
    })
}

fn recorded_connections(snapshot: &Value) -> Option<f64> {
    let global =
        serde_json::from_value::<ResolvedGlobalSettings>(snapshot["global"].clone()).ok()?;
    configured_connections(&global)
}

fn source_enabled(snapshot: &Value, id: Uuid) -> bool {
    let id = id.to_string();
    snapshot["vmtas"].as_array().is_some_and(|sources| {
        sources
            .iter()
            .any(|source| source["id"] == id && source["enabled"] == true)
    })
}

#[utoipa::path(get, path = "/api/v1/sending-ips/{vmta_id}/limits",
    params(("vmta_id" = Uuid, Path), LimitsQuery),
    responses(
        (status = 200, description = "Configured and recorded limits. Live allowance is null when no trustworthy counter exists.", body = LimitsResponse),
        (status = 400, description = "Invalid source ID or node selector"),
        (status = 403, description = "Missing vmta:read, or missing cluster:read for a named node"),
        (status = 404, description = "No such VMTA or node"),
    ))]
pub async fn get(
    State(state): State<AppState>,
    user: AuthUser,
    Path(vmta_id): Path<String>,
    Query(query): Query<LimitsQuery>,
) -> Result<Json<LimitsResponse>, ApiError> {
    user.require(Permission::VmtaRead)?;
    let show_nodes = user.require(Permission::ClusterRead).is_ok();
    if let Some(node) = &query.node_id {
        user.require(Permission::ClusterRead)?;
        if node.trim().is_empty() || node.len() > 255 || node.chars().any(char::is_control) {
            return Err(DomainError::validation("invalid node ID").into());
        }
    }

    let id = id(&vmta_id)?;
    let svc = state.services()?;
    let observed_at = Utc::now();
    let source = svc
        .outbound
        .list_vmtas()
        .await?
        .into_iter()
        .find(|source| source.id == id)
        .ok_or_else(|| DomainError::not_found("there is no such VMTA"))?;
    let (saved, published, schedules) = tokio::try_join!(
        svc.policy.configured_snapshot(),
        svc.policy.active_snapshot(),
        svc.warmups.list(),
    )?;
    let observed = match &svc.node_registry {
        Some(registry) => registry.list_with_adopted().await?,
        None => Vec::new(),
    };
    let selected = match &query.node_id {
        Some(id) => Some(
            observed
                .iter()
                .find(|(node, _)| &node.node_id == id)
                .ok_or_else(|| DomainError::not_found("there is no such node"))?,
        ),
        None => None,
    };
    let clustered = svc.node_registry.is_some();
    let participants = if clustered { observed.len() } else { 1 };
    let published_shared = published.as_ref().map(shares_limits);
    let all_shared = published_shared == Some(true)
        && !observed.is_empty()
        && observed
            .iter()
            .all(|(_, snapshot)| snapshot.as_ref().is_some_and(shares_limits));
    let parts = (participants > 0).then(|| allocation_parts(participants, all_shared));
    let adopted = if clustered {
        observed
            .iter()
            .filter(|(_, s)| s.is_some() && s == &published)
            .count()
    } else {
        usize::from(published.is_some())
    };
    let recorded = if let Some((_, snapshot)) = selected {
        snapshot.as_ref()
    } else if !clustered || participants > 0 && adopted == participants {
        published.as_ref()
    } else {
        None
    };
    let recorded_enabled = recorded.filter(|snapshot| source_enabled(snapshot, id));
    let schedule = schedules
        .iter()
        .find(|schedule| schedule.vmta_id == Some(id));
    let daily = schedule
        .filter(|w| w.status.limits())
        .and_then(|w| w.daily_limit());
    let rate = daily
        .zip(parts)
        .map(|(daily, parts)| WarmupRate::from_daily(daily, parts));
    let warmup_reason = if !source.enabled {
        "The saved VMTA is disabled."
    } else if saved.global.shaping.enabled {
        "Traffic shaping is configured. Its live limits are unavailable here."
    } else if daily.is_none() {
        "No running warm-up allowance is configured."
    } else if recorded_enabled.is_some_and(|snapshot| {
        iris_workers::applied_warmups(snapshot)
            .iter()
            .any(|item| item.id == id && item.ip == source.ip_address)
    }) {
        "The recorded policy includes warm-up. The current throttle balance and live refill are unavailable."
    } else {
        "Warm-up is saved. The selected scope has no verified applied warm-up."
    };
    let allocation = Allocation {
        mode: match (parts, clustered, all_shared) {
            (None, _, _) => "unknown",
            (_, false, _) => "single",
            (_, _, true) => "shared",
            _ => "split",
        },
        parts,
        participants,
        adopted,
        saved_shared: saved.global.cluster_throttles,
        published_shared,
        nodes: (show_nodes && clustered).then(|| {
            observed
                .iter()
                .map(|(node, snapshot)| NodeEvidence {
                    id: node.node_id.clone(),
                    maintenance: node.maintenance.is_some(),
                    adoption: match snapshot {
                        None => "missing",
                        Some(value) if Some(value) == published.as_ref() => "current",
                        Some(_) => "different",
                    },
                    shared: snapshot.as_ref().map(shares_limits),
                })
                .collect()
        }),
    };
    let degraded = svc.valkey.borrow().problem.is_some();
    let mut warnings = Vec::new();
    if degraded {
        warnings.push("Valkey is degraded. Live enforcement could not be verified.");
    }
    if clustered && (participants == 0 || adopted < participants) {
        warnings.push(
            "Deployment evidence is incomplete. Some nodes have a different or missing snapshot.",
        );
    }
    let measurements = vec![
        Measure {
            key: "daily_allowance", unit: "messages_per_day", origin: "Warm-up schedule", scope: "VMTA",
            configured: daily.map(f64::from), applied: None, reason: warmup_reason,
        },
        Measure {
            key: "warmup_rate", unit: "messages_per_hour", origin: "Warm-up refill", scope: "Per allocation part",
            configured: rate.map(|rate| f64::from(rate.refill_per_day) / 24.0), applied: None,
            reason: "Hourly equivalent of the calculated daily refill. Actual runtime refill is unavailable.",
        },
        Measure {
            key: "warmup_burst", unit: "messages", origin: "Warm-up burst", scope: "Per allocation part",
            configured: rate.map(|rate| f64::from(rate.burst)), applied: None,
            reason: "Calculated burst allowance. The available burst is unknown.",
        },
        Measure {
            key: "connections", unit: "connections", origin: "Connection policy", scope: "Egress path",
            configured: configured_connections(&saved.global),
            applied: recorded_enabled.and_then(recorded_connections),
            reason: if recorded_enabled.is_some() {
                "An unset cap uses the MTA default."
            } else {
                "No recorded connection cap for this scope."
            },
        },
    ];
    Ok(Json(LimitsResponse {
        data: Limits {
            vmta_id: id,
            node_id: query.node_id,
            observed_at,
            enabled: source.enabled,
            schedule: schedule.map(|w| w.status.as_str()),
            valkey: if degraded { "degraded" } else { "unknown" },
            allocation,
            limits: measurements,
            warnings,
            usage: None,
        },
    }))
}
