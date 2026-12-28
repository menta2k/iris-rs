//! KumoMTA config endpoints (US2): preview, apply (reload/restart), applied,
//! status; plus `/service-control`. Apply is gated by `vmta:write`; service
//! control by `service:control`. Both are audited (apply via `PolicyService`).

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::State;
use axum::Json;
use iris_core::{ClusterNode, DomainError, ErrorKind, Permission};
use iris_mta::MtaCommand;
use iris_policy::ApplyRequest;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::cluster::derive_config_state;
use crate::handlers::integrations::mark_simulated;
use crate::state::{AppState, Services};

/// The registered nodes. Empty without a cluster.
pub(super) async fn cluster_nodes(svc: &Services) -> Result<Vec<ClusterNode>, ApiError> {
    match &svc.node_registry {
        Some(registry) if svc.cluster_enabled => Ok(registry.list().await?),
        _ => Ok(vec![]),
    }
}

/// The nodes that do not use the active configuration.
pub(super) async fn behind(svc: &Services, nodes: &[ClusterNode]) -> Result<Vec<String>, ApiError> {
    let active = svc.policy.applied().await?;
    if nodes.is_empty() || active.checksum.is_empty() {
        return Ok(vec![]);
    }
    let behind = |n: &&ClusterNode| derive_config_state(n, &active) != "in_sync";
    Ok(nodes
        .iter()
        .filter(behind)
        .map(|n| n.node_id.clone())
        .collect())
}

/// What those nodes use, by node.
async fn own_snapshots(
    svc: &Services,
    nodes: &[ClusterNode],
) -> Result<BTreeMap<String, String>, ApiError> {
    let mut own = BTreeMap::new();
    if let Some(registry) = &svc.node_registry {
        for node in behind(svc, nodes).await? {
            if let Some(config) = registry.adopted(&node).await? {
                own.insert(node, config.snapshot);
            }
        }
    }
    Ok(own)
}

/// The policy of the saved configuration, and what applying it would change.
#[utoipa::path(get, path = "/api/v1/kumo-config/preview",
    responses(
        (status = 200, description = "`content`, `checksum`, `init_checksum`, `lint_issues` and \
            `valid`; `revision`, to send with Apply; `active_version`; `changes` against it; \
            `restart_required`; `route_problems`, texts about nodes that cannot send from an \
            address; and in a cluster `nodes` with `node_id`, `changed` and \
            `restart_required`"),
        (status = 403, description = "`vmta:read` is missing"),
    ))]
pub async fn preview(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let nodes = cluster_nodes(svc).await?;
    let own = own_snapshots(svc, &nodes).await?;
    let p = svc.policy.preview(&nodes, &own).await?;
    let mut body = json!({
        "content": p.policy.content,
        "checksum": p.policy.checksum,
        "init_checksum": p.policy.init_checksum,
        "lint_issues": p.policy.lint_issues,
        "valid": p.policy.is_valid(),
        "revision": p.revision,
        "active_version": p.active_version,
        "changes": p.changes,
        "restart_required": p.restart_required,
        "route_problems": super::proxy_routes::route_problems(svc).await?,
    });
    if svc.cluster_enabled {
        body["nodes"] = json!(p.nodes);
    }
    Ok(Json(body))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyBody {
    /// The `revision` of the preview that was reviewed.
    pub expected_revision: Option<String>,
    pub note: Option<String>,
    pub rollout: Option<super::maintenance::RolloutBody>,
}

/// Applies the saved configuration. In a cluster it is published, and every node installs
/// its own policy.
#[utoipa::path(post, path = "/api/v1/kumo-config/apply",
    request_body(content = Object, description = "Optional. `expected_revision`: the `revision` \
        of the reviewed preview, anything else is refused; `note`: up to 500 characters; \
        `rollout`, in a cluster: `mode` `all` (default) or `one_by_one`, which stops at the \
        first node with a problem, then with `soak_secs` (15 to 3600, 30 by default; how long \
        KumoMTA must answer) and `order` (every node once)"),
    responses(
        (status = 200, description = "Applied or published, with `version` and `version_created` \
            (false if this configuration was active already), and \
            `deployment_id` if it goes node by node"),
        (status = 403, description = "`vmta:write` is missing, or `cluster:write` for \
            `one_by_one`"),
        (status = 409, description = "`REVISION_CHANGED` with `details.current_revision`: not \
            what was reviewed, nothing was done. `DEPLOYMENT_ACTIVE`: another one still goes \
            node by node. `CONFLICT`: not the leader, a node is off, or the policy is invalid"),
    ))]
pub async fn apply(
    State(s): State<AppState>,
    u: AuthUser,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let body: ApplyBody = if body.is_empty() {
        ApplyBody::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| DomainError::validation(format!("unusable request: {e}")))?
    };
    let svc = s.services()?;
    let rollout = super::maintenance::rollout(svc, body.rollout).await?;
    if rollout.is_some() {
        // Whoever starts one must be able to end it, because it blocks every other Apply.
        u.require(Permission::ClusterWrite)?;
    }
    let request = ApplyRequest {
        actor: u.0.email.clone(),
        expected_revision: body.expected_revision,
        note: body.note,
        rollout,
    };
    // 002-cluster-ha US3 (FR-008/FR-011, research D4): fence config apply. Only
    // the quorum-backed leader may apply, AND the apply commits a monotonic epoch
    // (= the Raft term) via compare-and-set, so a leader that was deposed between
    // the leadership check and the write is still fenced out. Single-node mode
    // uses the permanent-leader shim at a fixed term, so this is a no-op there.
    let gate = match iris_cluster::gate_apply(&*svc.leadership, &*svc.config_epoch).await? {
        iris_cluster::ApplyGate::Granted(term) => Ok(term),
        iris_cluster::ApplyGate::NotLeader => {
            Err("this node is not the cluster leader; apply configuration on the leader node")
        }
        iris_cluster::ApplyGate::Fenced => Err(
            "this node has been superseded by a newer leader; refusing to apply stale configuration",
        ),
    };
    let granted = match gate {
        Ok(term) => term,
        Err(message) => {
            let e = DomainError::conflict(message);
            svc.policy
                .audit_refusal(&request.actor, "kumo_config.apply", None, &e)
                .await;
            return Err(e.into());
        }
    };

    // 003 US1 (apply-as-publish, research D1/D2): in a cluster the leader does NOT
    // install to its own kumod inline. It publishes the shared desired-state
    // snapshot to `config_state` at the granted epoch (= Raft term); every node,
    // the leader included, then adopts it via the reconcile worker and renders its
    // OWN policy locally. The epoch CAS above already fenced a deposed leader, and
    // publish refuses before touching anything if Postgres is unreachable (US4).
    if svc.cluster_enabled {
        let out = svc
            .policy
            .publish(&request, i64::try_from(granted.get()).unwrap_or(i64::MAX))
            .await?;
        // Same race as the inline path (002 LOW-2): the fence CAS and the publish
        // are not atomic. If a newer leader bumped the epoch while we published,
        // our write set the shared epoch to a now-stale term and may have regressed
        // it. Surface it as a conflict so the operator re-publishes on the current
        // leader; nodes' per-epoch fencing then ignores the stale write.
        if iris_cluster::superseded_during_apply(&*svc.config_epoch, granted).await? {
            tracing::warn!(
                granted_term = granted.get(),
                "config publish raced a leadership change: a newer leader superseded this \
                 node mid-publish; the shared config_state may hold a stale epoch"
            );
            return Err(iris_core::DomainError::conflict(
                "leadership changed during publish; this node was superseded mid-publish — \
                 re-apply configuration on the current leader",
            )
            .into());
        }
        // Best-effort kick so peers reconcile promptly; the periodic reconcile is
        // the backstop, so a failed/absent kick never fails the publish.
        if let Some(kicker) = &svc.config_kick {
            kicker.kick(out.epoch).await;
        }
        return Ok(Json(json!({
            "request_id": Uuid::new_v4().to_string(),
            "status": "published",
            "epoch": out.epoch,
            "checksum": out.checksum,
            "policy_format": out.policy_format,
            "version": out.saved.version,
            "version_created": out.saved.created,
            "deployment_id": out.saved.deployment,
            "summary": "published cluster-shared config; nodes reconcile and install locally",
        })));
    }

    let (outcome, saved) = svc.policy.apply(&request).await?;

    // 002-cluster-ha LOW-2 (security review): the fence CAS and the apply are not
    // a single atomic step — a leader deposed *during* the render/MTA write can
    // still mutate its local kumod once at its stale term. That physical write
    // cannot be rolled back (the fenced resource is a local file + process, not
    // Postgres), but we re-read the fence epoch afterwards: if a newer leader
    // bumped it while we were applying, we were superseded mid-apply. Surface it
    // as a conflict + warning so the raced apply is observable and the operator
    // can reconcile, rather than silently believing this node is authoritative.
    // No-op for single-node: the permanent-leader shim's epoch never moves.
    if iris_cluster::superseded_during_apply(&*svc.config_epoch, granted).await? {
        tracing::warn!(
            granted_term = granted.get(),
            "config apply raced a leadership change: a newer leader superseded this node \
             mid-apply; the local kumod was updated at a now-stale term and may need \
             reconciliation against the current leader"
        );
        return Err(iris_core::DomainError::conflict(
            "leadership changed during apply; this node was superseded mid-apply — \
             re-apply configuration on the current leader",
        )
        .into());
    }
    Ok(Json(json!({
        "request_id": Uuid::new_v4().to_string(),
        "status": "applied",
        "applied_path": outcome.applied_path,
        "restarted": outcome.restarted,
        "manual_restart_required": outcome.manual_restart_required,
        "version": saved.version,
        "version_created": saved.created,
        "summary": outcome.summary,
    })))
}

pub async fn applied(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let a = s.services()?.policy.applied().await?;
    Ok(Json(json!({ "data": {
        "content": a.content,
        "checksum": a.checksum,
        "init_checksum": a.init_checksum,
        "applied_at": a.applied_at.map(|t| t.to_rfc3339()),
        "applied_by": a.applied_by,
    } })))
}

pub async fn status(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let st = svc.policy.status(svc.cluster_enabled).await?;
    let behind = behind(svc, &cluster_nodes(svc).await?).await?;
    Ok(Json(json!({ "data": {
        "drift": st.drift,
        "restart_required": st.restart_required,
        "applied_checksum": st.applied_checksum,
        "current_checksum": st.current_checksum,
        "valid": st.valid,
        "behind": behind,
    } })))
}

#[derive(Debug, Deserialize)]
pub struct ServiceControlBody {
    /// "reload" | "restart"
    pub action: String,
}

/// Reload or restart KumoMTA on this node, and say what happened.
#[utoipa::path(post, path = "/api/v1/service-control",
    request_body(content = Object, description = "`action`: `reload` or `restart`"),
    responses(
        (status = 200, description = "Done: `status`, `action`, `node_id` and `summary`"),
        (status = 400, description = "Unknown action"),
        (status = 403, description = "`service:control` is missing"),
        (status = 409, description = "No hook is configured for the action"),
        (status = 502, description = "The hook failed; the message has its output"),
    ))]
pub async fn service_control(
    State(s): State<AppState>,
    u: AuthUser,
    Json(body): Json<ServiceControlBody>,
) -> Result<Json<Value>, ApiError> {
    control(&s, &u, &body.action).await
}

/// The same as `/service-control` with the action `restart`.
pub async fn restart_service(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    control(&s, &u, "restart").await
}

async fn control(s: &AppState, u: &AuthUser, action: &str) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ServiceControl)?;
    let command = match action {
        "reload" => MtaCommand::ReloadService,
        "restart" => MtaCommand::RestartService,
        other => {
            return Err(
                DomainError::validation(format!("unknown service-control action: {other}")).into(),
            )
        }
    };
    let svc = s.services()?;
    let node_id = svc.leadership.state().node_id.as_str().to_string();
    let result = svc.mta.execute(command).await;
    let outcome = match &result {
        Ok(summary) => summary,
        Err(e) => &e.message,
    };
    record_action(
        svc,
        u,
        &format!("service.{action}"),
        ("service", "kumod".into()),
        result.is_ok(),
        json!({ "action": action, "node_id": node_id, "summary": outcome }),
    )
    .await;
    let summary = result.map_err(|e| match e.kind() {
        ErrorKind::Dependency => DomainError::upstream(e.message),
        _ => e,
    })?;
    s.publish_event(format!("service-control:{action}"));
    let data = json!({
        "status": "done", "action": action, "node_id": node_id, "summary": summary,
    });
    let simulated = svc.integrations.mail_server_simulated;
    Ok(Json(json!({ "data": mark_simulated(data, simulated) })))
}
