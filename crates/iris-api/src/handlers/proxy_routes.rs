//! Whether every node can send from every address (spec 021).

use axum::extract::State;
use axum::Json;
use iris_core::proxy_route::SINGLE_NODE;
use iris_core::Permission;
use iris_policy::proxy_routes::{
    advice, applied_vmtas, grouped, problems, short_list, statuses, Level, RouteStatus,
};
use iris_selftest::{CheckCategory, CheckResult};
use serde_json::{json, Value};

use super::kumo_config::cluster_nodes;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Of the applied configuration, or of the one that waits for Apply. Before the first Apply
/// there is only the latter.
pub(super) async fn all(svc: &Services, pending: bool) -> Result<Vec<RouteStatus>, ApiError> {
    let nodes = cluster_nodes(svc).await?;
    if svc.cluster_enabled && nodes.is_empty() {
        // No node has registered yet.
        return Ok(vec![]);
    }
    let applied = if pending {
        None
    } else {
        applied_vmtas(&svc.policy.applied().await?.snapshot, &nodes)?
    };
    let vmtas = match applied {
        Some(vmtas) => vmtas,
        None => svc.outbound.list_vmtas().await?,
    };
    let reports = svc.proxy_routes.list().await?;
    Ok(statuses(SINGLE_NODE, &nodes, &vmtas, &reports))
}

/// What to know before the configuration is applied.
pub(super) async fn route_problems(svc: &Services) -> Result<Vec<String>, ApiError> {
    Ok(problems(&all(svc, true).await?))
}

/// For Self Test: routes with the same result are one check.
pub(super) async fn checks(svc: &Services) -> Result<Vec<CheckResult>, ApiError> {
    let all = all(svc, false).await?;
    let check = |s: &RouteStatus, ips: &[&str]| {
        let label = match (&s.endpoint, &s.owner_node) {
            (Some(proxy), Some(owner)) => format!("{} → proxy of {owner} ({proxy})", s.node_id),
            (Some(proxy), None) => format!("{} → proxy {proxy}", s.node_id),
            (None, Some(owner)) if *owner != s.node_id => format!("{} → {owner}", s.node_id),
            (None, _) => format!("{} (own addresses)", s.node_id),
        };
        let seen = Some(format!("{}: {}", short_list(ips), s.detail));
        let (category, name) = (CheckCategory::Routing, "route");
        match s.level {
            Level::Ok => CheckResult::pass(category, label, name, seen),
            Level::Warning => CheckResult::warn(category, label, name, seen, advice(s)),
            Level::Failed => CheckResult::fail(category, label, name, seen, advice(s)),
            Level::Unknown => CheckResult::unknown(category, label, name, seen, advice(s)),
        }
    };
    Ok(grouped(&all)
        .iter()
        .map(|g| check(g.first, &g.ips))
        .collect())
}

/// Whether every node can send from every address, directly or through the proxy of the
/// node that has it.
#[utoipa::path(get, path = "/api/v1/cluster/proxy-routes",
    responses((status = 200, description = "Of the applied configuration. Per node and address: `node_id`, `ip`, `owner_node`, \
            `endpoint` (null: without a proxy), `state` (`works`, `no_proxy`, `unreachable`, \
            `not_a_proxy`, `login_required`, `address_missing` or `unknown`), `level` (`ok`, \
            `warning`, `failed` or `unknown`), `detail`, `advice` and `checked_at` (null: no \
            report within 3 minutes)"),
        (status = 403, description = "`cluster:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let all = all(s.services()?, false).await?;
    let data: Vec<Value> = all
        .iter()
        .map(|r| {
            let mut row = json!(r);
            row["advice"] = json!(advice(r));
            row
        })
        .collect();
    Ok(Json(json!({ "data": data })))
}
