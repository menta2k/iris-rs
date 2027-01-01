//! Queues of all nodes and actions on them (spec 014).

use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::Utc;
use iris_core::queue::{CommandResult, NewSuspension, QueueCommandKind, QueueFilter, QueueNode};
use iris_core::{DomainError, Permission, QueueName};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const DEFAULT_PAGE_SIZE: u32 = 50;
const MAX_PAGE_SIZE: u32 = 200;
/// A queue name has up to four parts with at most 255 characters.
const MAX_NAME_CHARS: usize = 1_024;
const MAX_REASON_CHARS: usize = 200;
const MIN_SUSPEND_SECS: i64 = 60;
const MAX_SUSPEND_SECS: i64 = 365 * 86_400;
/// How long a request waits for the nodes.
const WAIT: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(250);

fn checked_text(value: String, what: &str, max: usize) -> Result<String, DomainError> {
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(DomainError::validation(format!("invalid {what}")));
    }
    Ok(value)
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct QueueQuery {
    /// Only this node.
    pub node: Option<String>,
    /// A part of the queue's name.
    pub search: Option<String>,
    pub page: Option<u32>,
    /// At most 200; 50 by default.
    pub page_size: Option<u32>,
}

#[utoipa::path(get, path = "/api/v1/queues", params(QueueQuery), responses(
    (status = 200, description = "Queues with mail and suspended queues, largest first. The \
        numbers are up to 30 seconds old; `meta.nodes` tells which nodes are `stale`. \
        `growth_1h` is null if the number an hour ago is not known. `status`: `active`, \
        `suspended` or, if only on some nodes, `partly_suspended`. `nodes` lists every node \
        that has the queue, also with the filter `node`"),
    (status = 403, description = "`queue:read` is missing"),
))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<QueueQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueRead)?;
    let given = |v: Option<String>, what: &str| {
        v.filter(|v| !v.trim().is_empty())
            .map(|v| checked_text(v.trim().to_string(), what, MAX_NAME_CHARS))
            .transpose()
    };
    let filter = QueueFilter {
        node_id: given(q.node, "node")?,
        search: given(q.search, "search")?,
    };
    let page = q.page.unwrap_or(1).max(1);
    let page_size = q
        .page_size
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE);
    let offset = i64::from(page - 1) * i64::from(page_size);
    let queues = &s.services()?.queues;
    let found = queues.list(&filter, i64::from(page_size), offset).await?;
    let nodes = queues.nodes().await?;
    Ok(Json(json!({
        "data": found.rows,
        "meta": {
            "total": found.total,
            "messages": found.messages,
            "page": page,
            "page_size": page_size,
            "nodes": nodes,
        },
    })))
}

#[utoipa::path(get, path = "/api/v1/queues/{name}/errors",
    params(("name" = String, Path, description = "Name of the queue")), responses(
    (status = 200, description = "The most frequent answers among the latest failed attempts of \
        the last day, without addresses. `recorded`: whether failed attempts are being recorded"),
    (status = 403, description = "`mail:read` is missing"),
))]
pub async fn errors(
    State(s): State<AppState>,
    u: AuthUser,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::MailRead)?;
    let name = checked_text(name, "queue", MAX_NAME_CHARS)?;
    let svc = s.services()?;
    let errors = svc.queues.errors(&name).await?;
    let recorded = svc.policy.records_message_events().await?;
    Ok(Json(json!({ "data": errors, "recorded": recorded })))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct QueueAction {
    /// `suspend`, `resume`, `bounce` (what is waiting now) or `retry`.
    pub action: String,
    /// The name exactly as listed.
    pub queue: String,
    /// All nodes if missing.
    pub node: Option<String>,
    /// Only for `suspend`: 60 to 31536000. Without it the queue stays suspended until it
    /// is resumed.
    pub duration_secs: Option<i64>,
    /// Only for `suspend`: at most 200 characters.
    pub reason: Option<String>,
}

struct Action {
    name: &'static str,
    done: &'static str,
    kind: QueueCommandKind,
    queue: String,
    node: Option<String>,
    duration_secs: Option<i64>,
    reason: String,
}

impl TryFrom<QueueAction> for Action {
    type Error = DomainError;

    fn try_from(b: QueueAction) -> Result<Self, DomainError> {
        let (name, done, kind) = match b.action.as_str() {
            "suspend" => ("suspend", "suspended", QueueCommandKind::Suspend),
            "resume" => ("resume", "resumed", QueueCommandKind::Resume),
            "bounce" => ("bounce", "bounced", QueueCommandKind::Bounce),
            "retry" => ("retry", "retried", QueueCommandKind::Retry),
            _ => return Err(DomainError::validation("unknown action")),
        };
        let queue = checked_text(b.queue, "queue", MAX_NAME_CHARS)?;
        if QueueName::parse(&queue).is_broad() {
            return Err(DomainError::validation(
                "name one queue: this would match all mail",
            ));
        }
        let suspend = kind == QueueCommandKind::Suspend;
        if !suspend && (b.duration_secs.is_some() || b.reason.is_some()) {
            return Err(DomainError::validation(
                "duration_secs and reason are only for suspend",
            ));
        }
        if let Some(secs) = b.duration_secs {
            if !(MIN_SUSPEND_SECS..=MAX_SUSPEND_SECS).contains(&secs) {
                return Err(DomainError::validation(
                    "duration_secs must be from 60 to 31536000",
                ));
            }
        }
        let reason = b.reason.unwrap_or_default().trim().to_string();
        Ok(Self {
            name,
            done,
            kind,
            queue,
            node: b.node.filter(|n| !n.is_empty()),
            duration_secs: b.duration_secs,
            reason: checked_text(reason, "reason", MAX_REASON_CHARS)?,
        })
    }
}

/// Waits until every node is finished, but not longer than [`WAIT`]. What no node has
/// taken by then is withdrawn.
async fn results(svc: &Services, ids: &[Uuid]) -> Result<Vec<CommandResult>, DomainError> {
    let end = Instant::now() + WAIT;
    loop {
        let results = svc.queues.results(ids).await?;
        let open = |r: &CommandResult| matches!(r.state.as_str(), "pending" | "running");
        if !results.iter().any(open) {
            return Ok(results);
        }
        if Instant::now() >= end {
            svc.queues.expire(ids).await?;
            return svc.queues.results(ids).await;
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

/// Stores what is wanted, for nodes that do not answer now, and tells the others.
async fn carry_out(
    svc: &Services,
    action: &Action,
    nodes: &[QueueNode],
    by: &str,
) -> Result<Vec<CommandResult>, DomainError> {
    let all: Vec<String> = nodes.iter().map(|n| n.node_id.clone()).collect();
    let node = action.node.as_deref();
    // What a node that does not answer now does later.
    let lasting = match action.kind {
        QueueCommandKind::Suspend => {
            let until = action
                .duration_secs
                .map(|secs| Utc::now() + chrono::Duration::seconds(secs));
            let suspension = NewSuspension {
                queue: action.queue.clone(),
                node_id: action.node.clone(),
                until,
                reason: action.reason.clone(),
                created_by: by.to_string(),
            };
            svc.queues.suspend(suspension).await?;
            true
        }
        QueueCommandKind::Resume => svc.queues.resume(&action.queue, node).await?,
        // A move has its own request.
        QueueCommandKind::Bounce | QueueCommandKind::Retry | QueueCommandKind::Move => false,
    };
    let targets = action.node.as_ref().map_or(all, |n| vec![n.clone()]);
    let ids = svc
        .queues
        .send(&targets, action.kind, &action.queue, by)
        .await?;
    let results = results(svc, &ids).await?;
    Ok(results
        .into_iter()
        .map(|r| {
            let result = match (r.state.as_str(), lasting) {
                ("expired", true) => "the node does not answer; done as soon as it does",
                ("expired", false) => "the node does not answer; nothing was done",
                ("running", _) => "not finished yet",
                _ => return r,
            };
            CommandResult {
                result: Some(result.into()),
                ..r
            }
        })
        .collect())
}

#[utoipa::path(post, path = "/api/v1/queues/action", request_body = QueueAction, responses(
    (status = 200, description = "What each node did: `state` is `done`, `failed`, `expired` (no \
        answer within 10 seconds) or `running`"),
    (status = 400, description = "Unknown action, or a name that would match all mail"),
    (status = 403, description = "`queue:control` is missing"),
    (status = 404, description = "No such node"),
    (status = 409, description = "No node has reported its queues yet"),
))]
pub async fn action(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<QueueAction>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueControl)?;
    let action = Action::try_from(b)?;
    let svc = s.services()?;
    let nodes = svc.queues.nodes().await?;
    if nodes.is_empty() {
        return Err(DomainError::conflict("no node has reported its queues yet").into());
    }
    if let Some(node) = &action.node {
        if !nodes.iter().any(|n| n.node_id == *node) {
            return Err(DomainError::not_found("no such node").into());
        }
    }
    // A client that stops waiting must not keep the action out of the audit log.
    let svc = svc.clone();
    let running =
        crate::key_audit::spawn(async move { run_recorded(&svc, &u, &action, &nodes).await });
    let data = running
        .await
        .map_err(|e| DomainError::internal(format!("queue action: {e}")))??;
    Ok(Json(json!({ "data": data })))
}

#[utoipa::path(delete, path = "/api/v1/queues/nodes/{node_id}",
    params(("node_id" = String, Path, description = "The node")), responses(
    (status = 204, description = "The node and its numbers are gone from the queues. It comes \
        back if it reports again"),
    (status = 403, description = "`queue:control` is missing"),
    (status = 404, description = "No such node"),
    (status = 409, description = "The node still reports"),
))]
pub async fn forget_node(
    State(s): State<AppState>,
    u: AuthUser,
    Path(node_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::QueueControl)?;
    let svc = s.services()?;
    if !svc
        .queues
        .nodes()
        .await?
        .iter()
        .any(|n| n.node_id == node_id)
    {
        return Err(DomainError::not_found("no such node").into());
    }
    let done = svc.queues.forget_node(&node_id).await?;
    let target = ("node", node_id);
    record_action(svc, &u, "queue.forget_node", target, done, json!({})).await;
    if !done {
        return Err(DomainError::conflict("the node still reports its queues").into());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn run_recorded(
    svc: &Services,
    u: &AuthUser,
    action: &Action,
    nodes: &[QueueNode],
) -> Result<Value, DomainError> {
    let result = carry_out(svc, action, nodes, &u.0.email).await;
    let done = |r: &CommandResult| r.state == "done";
    let success = result.as_ref().is_ok_and(|r| r.iter().all(done));
    let detail = json!({
        "node": action.node,
        "duration_secs": action.duration_secs,
        "reason": action.reason,
        "nodes": result.as_ref().ok(),
        "error": result.as_ref().err().map(ToString::to_string),
    });
    let name = format!("queue.{}", action.name);
    let target = ("queue", action.queue.clone());
    record_action(svc, u, &name, target, success, detail).await;
    let results = result?;
    let summary = format!(
        "{}: {} on {} of {} nodes",
        action.queue,
        action.done,
        results.iter().filter(|r| done(r)).count(),
        results.len()
    );
    Ok(json!({ "summary": summary, "nodes": results }))
}
