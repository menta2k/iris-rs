//! Nodes out of service, the check for load balancers, and deployments that go through
//! the cluster node by node (spec 017).

use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::deployment::{
    MaintenanceChange, NodePresence, Resolution, Rollout, DEFAULT_SOAK_SECS, MAX_SOAK_SECS,
    MIN_SOAK_SECS,
};
use iris_core::queue::QueueNode;
use iris_core::{ClusterNode, DomainError, DomainResult, ErrorKind, Permission};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;
use tokio::time::{timeout, Instant};

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const MAX_REASON_CHARS: usize = 200;
const LISTED_DEPLOYMENTS: i64 = 50;
/// How long KumoMTA may take to use a policy that refuses mail: up to 10 seconds, or 35 if
/// maintenance ended a moment before.
const TAKES_EFFECT_SECS: i64 = 60;
/// Load balancers ask often, and without a login.
const TRAFFIC_CACHED: Duration = Duration::from_secs(2);
/// HAProxy waits 2 seconds for an answer by default.
const TRAFFIC_WAITS: Duration = Duration::from_millis(1_500);

/// How far the maintenance of a node is; null if it is in service. `queues`: what the
/// nodes reported.
pub(super) fn maintenance_json(node: &ClusterNode, queues: &[QueueNode]) -> Value {
    let Some(m) = &node.maintenance else {
        return Value::Null;
    };
    let report = queues
        .iter()
        .find(|q| q.node_id == node.node_id && !q.stale);
    let messages = report.and_then(|r| r.messages);
    let refuses = m
        .refuses_since
        .map(|t| t + chrono::Duration::seconds(TAKES_EFFECT_SECS));
    let settled = refuses.is_some_and(|t| report.and_then(|r| r.seen_at) > Some(t));
    let state = match messages {
        None => "unknown",
        Some(_) if refuses.is_none() => "accepting",
        Some(0) if settled => "empty",
        Some(_) => "draining",
    };
    json!({
        "since": m.since, "by": m.by, "reason": m.reason, "state": state, "messages": messages,
    })
}

fn no_cluster() -> ApiError {
    DomainError::conflict("clustering is not enabled").into()
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MaintenanceBody {
    pub enabled: bool,
    /// At most 200 characters.
    pub reason: Option<String>,
    /// Needed if no other node would accept mail.
    #[serde(default)]
    pub confirm_last: bool,
}

/// Takes a node out of service, or back. It refuses new mail with a temporary error and
/// sends what it has.
#[utoipa::path(put, path = "/api/v1/cluster/nodes/{node_id}/maintenance",
    params(("node_id" = String, Path, description = "The node")),
    request_body = MaintenanceBody, responses(
    (status = 200, description = "`node_id` and `maintenance`: `since`, `by`, `reason`, \
        `messages` still to be sent and `state` (`accepting` until the node says that it \
        refuses mail, `draining`, `empty`, or `unknown` if the node does not report); null if it is in service"),
    (status = 403, description = "`cluster:write` is missing"),
    (status = 404, description = "No such node"),
    (status = 409, description = "`LAST_NODE`: no other node would accept mail. `CONFLICT`: \
        clustering is not enabled"),
))]
pub async fn set_maintenance(
    State(s): State<AppState>,
    u: AuthUser,
    Path(node_id): Path<String>,
    Json(body): Json<MaintenanceBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterWrite)?;
    let svc = s.services()?;
    let registry = svc.node_registry.as_ref().ok_or_else(no_cluster)?;
    let reason = body.reason.unwrap_or_default().trim().to_string();
    if reason.chars().count() > MAX_REASON_CHARS || reason.chars().any(char::is_control) {
        return Err(DomainError::validation("invalid reason").into());
    }
    let change = if body.enabled {
        svc.maintenance
            .start(&node_id, &u.0.email, &reason, body.confirm_last)
            .await?
    } else {
        svc.maintenance.end(&node_id).await?
    };
    match change {
        MaintenanceChange::Done => {}
        MaintenanceChange::NoSuchNode => return Err(DomainError::not_found("no such node").into()),
        MaintenanceChange::LastNode => {
            return Err(DomainError::new(
                ErrorKind::Conflict,
                "LAST_NODE",
                "no other node would accept mail",
            )
            .into())
        }
    }
    let action = if body.enabled {
        "cluster_node.maintenance_start"
    } else {
        "cluster_node.maintenance_end"
    };
    let detail = json!({ "reason": reason, "confirm_last": body.confirm_last });
    let target = ("cluster_node", node_id.clone());
    record_action(svc, &u, action, target, true, detail).await;
    let node = registry
        .get(&node_id)
        .await?
        .ok_or_else(|| DomainError::not_found("no such node"))?;
    let queues = svc.queues.nodes().await?;
    Ok(Json(json!({ "data": {
        "node_id": node_id,
        "maintenance": maintenance_json(&node, &queues),
    } })))
}

/// The last answer for load balancers.
#[derive(Debug, Default)]
pub struct TrafficCheck(Mutex<Checked>);

#[derive(Debug, Default)]
struct Checked {
    until: Option<Instant>,
    maintenance: bool,
    status: &'static str,
}

impl TrafficCheck {
    async fn status(&self, svc: &Services) -> &'static str {
        let mut checked = self.0.lock().await;
        if checked.until.is_some_and(|until| until > Instant::now()) {
            return checked.status;
        }
        let (maintenance, mta) = tokio::join!(
            timeout(TRAFFIC_WAITS, in_maintenance(svc)),
            timeout(TRAFFIC_WAITS, svc.mta.check()),
        );
        // Without the database the node goes on as it is.
        if let Ok(Ok(maintenance)) = maintenance {
            checked.maintenance = maintenance;
        }
        checked.status = match mta {
            _ if checked.maintenance => "maintenance",
            Ok(Ok(())) => "ok",
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "not available for mail");
                "mta_unavailable"
            }
            Err(_) => {
                tracing::warn!("not available for mail: KumoMTA does not answer in time");
                "mta_unavailable"
            }
        };
        checked.until = Some(Instant::now() + TRAFFIC_CACHED);
        checked.status
    }
}

async fn in_maintenance(svc: &Services) -> DomainResult<bool> {
    let Some(registry) = &svc.node_registry else {
        return Ok(false);
    };
    let node = registry
        .get(svc.leadership.state().node_id.as_str())
        .await?;
    Ok(node.is_some_and(|n| n.maintenance.is_some()))
}

/// For load balancers: whether this node takes mail. No login.
#[utoipa::path(get, path = "/health/traffic", responses(
    (status = 200, description = "`status` is `ok`"),
    (status = 503, description = "`status` is `maintenance` or `mta_unavailable`"),
))]
pub async fn traffic(State(s): State<AppState>) -> (StatusCode, Json<Value>) {
    let status = match s.services() {
        Ok(svc) => svc.traffic.status(svc).await,
        Err(_) => "mta_unavailable",
    };
    let code = if status == "ok" {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (code, Json(json!({ "status": status })))
}

/// The option `rollout` of Apply.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutBody {
    /// `all` or `one_by_one`.
    pub mode: String,
    pub soak_secs: Option<i32>,
    pub order: Option<Vec<String>>,
}

/// Until its turn a node keeps what it has. It has to know that, also after a restart.
async fn refuse_unrecorded(svc: &Services, nodes: &[NodePresence]) -> Result<(), ApiError> {
    let Some(registry) = &svc.node_registry else {
        return Ok(());
    };
    if svc.policy.applied().await?.checksum.is_empty() {
        return Ok(());
    }
    for node in nodes.iter().filter(|n| n.answers) {
        if registry.adopted(&node.node_id).await?.is_none() {
            return Err(DomainError::conflict(format!(
                "{} has not taken the active configuration yet; try again in a moment, or look \
                 at the log of Iris there",
                node.node_id
            ))
            .into());
        }
    }
    Ok(())
}

/// `None`: all nodes at once.
pub(super) async fn rollout(
    svc: &Services,
    body: Option<RolloutBody>,
) -> Result<Option<Rollout>, ApiError> {
    let Some(body) = body else { return Ok(None) };
    match body.mode.as_str() {
        "one_by_one" => {}
        "all" if body.soak_secs.is_none() && body.order.is_none() => return Ok(None),
        "all" => {
            return Err(DomainError::validation(
                "soak_secs and order are only for the mode one_by_one",
            )
            .into())
        }
        _ => return Err(DomainError::validation("unknown rollout mode").into()),
    }
    if !svc.cluster_enabled {
        return Err(no_cluster());
    }
    let soak_secs = body.soak_secs.unwrap_or(DEFAULT_SOAK_SECS);
    if !(MIN_SOAK_SECS..=MAX_SOAK_SECS).contains(&soak_secs) {
        return Err(DomainError::validation(format!(
            "soak_secs must be from {MIN_SOAK_SECS} to {MAX_SOAK_SECS}"
        ))
        .into());
    }
    let nodes = svc.deployments.presence().await?;
    // Also true for a node with an earlier version, which would not wait for its turn.
    let silent: Vec<&str> = nodes
        .iter()
        .filter(|n| !n.answers && !n.maintenance)
        .map(|n| n.node_id.as_str())
        .collect();
    if !silent.is_empty() {
        return Err(DomainError::conflict(format!(
            "{} is off or has an earlier version of Iris; start or update it, or set it to \
             maintenance if it is off",
            silent.join(", ")
        ))
        .into());
    }
    refuse_unrecorded(svc, &nodes).await?;
    let mut known: Vec<String> = nodes.into_iter().map(|n| n.node_id).collect();
    let order = body.order.unwrap_or_else(|| known.clone());
    let mut sorted = order.clone();
    sorted.sort();
    known.sort();
    if sorted != known {
        return Err(DomainError::validation("order must name every node once").into());
    }
    Ok(Some(Rollout { soak_secs, order }))
}

#[utoipa::path(get, path = "/api/v1/cluster/deployments/current", responses(
    (status = 200, description = "The deployment that is `running` or `stopped`, or null. \
        `nodes`, in order: `state` is `waiting`, `installing`, `checking`, `done`, `failed`, \
        `skipped` (was off) or `excluded` (failed and was left out), with times and `error`"),
    (status = 403, description = "`cluster:read` is missing"),
))]
pub async fn current_deployment(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let current = s.services()?.deployments.current().await?;
    Ok(Json(json!({ "data": current })))
}

#[utoipa::path(get, path = "/api/v1/cluster/deployments", responses(
    (status = 200, description = "The latest 50 deployments that went node by node, newest first"),
    (status = 403, description = "`cluster:read` is missing"),
))]
pub async fn list_deployments(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let list = s.services()?.deployments.list(LISTED_DEPLOYMENTS).await?;
    Ok(Json(json!({ "data": list })))
}

/// Decides about a deployment that stopped.
#[utoipa::path(post, path = "/api/v1/cluster/deployments/{id}/{action}",
    params(("id" = i64, Path, description = "The deployment"),
        ("action" = String, Path, description = "`retry`: the failed node tries again; `skip`: \
            go on without it; `cancel`: the nodes keep what they have, also while it runs")),
    responses(
    (status = 204, description = "Done"),
    (status = 403, description = "`cluster:write` is missing"),
    (status = 404, description = "No such action"),
    (status = 409, description = "The deployment is not stopped, or finished already"),
))]
pub async fn resolve_deployment(
    State(s): State<AppState>,
    u: AuthUser,
    Path((id, action)): Path<(i64, String)>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::ClusterWrite)?;
    let resolution = match action.as_str() {
        "retry" => Resolution::Retry,
        "skip" => Resolution::Skip,
        "cancel" => Resolution::Cancel,
        _ => return Err(DomainError::not_found("no such action").into()),
    };
    let svc = s.services()?;
    let done = svc.deployments.resolve(id, resolution).await?;
    let target = ("deployment", id.to_string());
    let name = format!("deployment.{action}");
    record_action(svc, &u, &name, target, done, json!({})).await;
    if !done {
        return Err(DomainError::conflict("the deployment is not waiting for a decision").into());
    }
    Ok(StatusCode::NO_CONTENT)
}
