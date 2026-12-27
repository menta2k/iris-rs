//! The history of the configuration (spec 011): versions, comparison and restore.

use std::collections::BTreeSet;

use axum::extract::{Path, Query, State};
use axum::Json;
use iris_core::{DomainError, DomainResult, Pagination, Permission, VersionId};
use iris_policy::{Entity, Side};
use serde::Deserialize;
use serde_json::{json, Value};

use super::cluster::require_leader;
use super::kumo_config::cluster_nodes;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    page: Option<u32>,
    page_size: Option<u32>,
}

/// The applied configurations, newest first.
#[utoipa::path(get, path = "/api/v1/kumo-config/versions",
    params(("page" = Option<u32>, Query), ("page_size" = Option<u32>, Query)),
    responses(
        (status = 200, description = "Paged: `version`, `created_at`, `author`, `note`, \
            `summary` (how many entries were added, changed and removed, by type), \
            `restored_from` and `active`"),
        (status = 403, description = "`vmta:read` is missing"),
    ))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<PageQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let default = Pagination::default();
    let page = Pagination {
        page: q.page.unwrap_or(default.page),
        page_size: q.page_size.unwrap_or(default.page_size),
    };
    let p = s.services()?.policy.versions(page).await?;
    Ok(Json(json!({
        "data": p.items,
        "meta": { "total": p.total, "page": p.page, "page_size": p.page_size },
    })))
}

/// One version with its policy.
#[utoipa::path(get, path = "/api/v1/kumo-config/versions/{version}",
    params(("version" = i64, Path)),
    responses(
        (status = 200, description = "As in the list, with `content`, `revision`, \
            `policy_format` and, if it is active in a cluster, `nodes` with `node_id` and \
            `adopted`"),
        (status = 404, description = "It never existed, or was removed as one of the oldest"),
    ))]
pub async fn get(
    State(s): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let svc = s.services()?;
    let v = svc.policy.version(VersionId(id)).await?;
    let mut data = json!(v.info);
    data["content"] = json!(v.content);
    data["revision"] = json!(v.revision);
    data["policy_format"] = json!(v.policy_format);
    if v.info.active && svc.cluster_enabled {
        let active = svc.policy.applied().await?;
        let nodes = cluster_nodes(svc).await?;
        data["nodes"] = nodes
            .iter()
            .map(|n| {
                let adopted =
                    n.adopted_epoch == active.epoch && n.adopted_checksum == active.checksum;
                json!({ "node_id": n.node_id, "adopted": adopted })
            })
            .collect();
    }
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Deserialize)]
pub struct DiffQuery {
    from: String,
    to: String,
}

fn side(text: &str) -> DomainResult<Side> {
    if text == "pending" {
        return Ok(Side::Pending);
    }
    text.parse()
        .map(|id| Side::Version(VersionId(id)))
        .map_err(|_| DomainError::validation("compare version numbers or `pending`"))
}

/// Compares two versions, or a version with what is saved but not applied.
#[utoipa::path(get, path = "/api/v1/kumo-config/diff",
    params(
        ("from" = String, Query, description = "A version number or `pending`"),
        ("to" = String, Query, description = "A version number or `pending`"),
    ),
    responses(
        (status = 200, description = "`changes` by entry and field, `policy_diff` as unified \
            text, and `notes`. Passwords in URLs are masked"),
        (status = 404, description = "A version does not exist (any more)"),
    ))]
pub async fn diff(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<DiffQuery>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let policy = &s.services()?.policy;
    let comparison = policy.compare(side(&q.from)?, side(&q.to)?).await?;
    Ok(Json(json!({ "data": comparison })))
}

/// What restoring a version would change. Changes nothing.
#[utoipa::path(get, path = "/api/v1/kumo-config/versions/{version}/restore-plan",
    params(("version" = i64, Path)),
    responses(
        (status = 200, description = "`base_revision`, to send with Restore; `changes`; newer \
            entries that will be `disabled` or `removed`; `obstacles`, with which it is refused; \
            and what is `not_restorable`"),
        (status = 404, description = "The version does not exist (any more)"),
    ))]
pub async fn restore_plan(
    State(s): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaRead)?;
    let plan = s.services()?.policy.restore_plan(VersionId(id)).await?;
    Ok(Json(json!({ "data": plan })))
}

/// The permission to edit entries of this type.
fn permission(entity: Entity) -> Permission {
    match entity {
        Entity::RoutingRule => Permission::RoutingWrite,
        Entity::Dkim | Entity::TlsPolicy => Permission::DkimWrite,
        Entity::InboundRoute => Permission::WebhookWrite,
        _ => Permission::VmtaWrite,
    }
}

#[derive(Debug, Deserialize)]
pub struct RestoreBody {
    pub base_revision: String,
}

/// Saves the configuration of a version again. It is not applied.
#[utoipa::path(post, path = "/api/v1/kumo-config/versions/{version}/restore",
    params(("version" = i64, Path)),
    request_body(content = Object, description = "`base_revision` of the restore plan"),
    responses(
        (status = 200, description = "Restored, not applied: `revision`, and how many entries \
            were `changes`, `disabled` and `removed`"),
        (status = 403, description = "A permission is missing for an entry that would change"),
        (status = 409, description = "`REVISION_CHANGED`: the configuration changed since the \
            plan was made. `RESTORE_BLOCKED` with `details.obstacles`. `CONFLICT`: not the \
            leader. Nothing was changed"),
    ))]
pub async fn restore(
    State(s): State<AppState>,
    u: AuthUser,
    Path(id): Path<i64>,
    Json(body): Json<RestoreBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::VmtaWrite)?;
    let svc = s.services()?;
    if let Err(e) = require_leader(svc) {
        let (action, target) = ("kumo_config.restore", Some(VersionId(id).to_string()));
        svc.policy
            .audit_refusal(&u.0.email, action, target, &e.0)
            .await;
        return Err(e);
    }
    let permit = |entities: &BTreeSet<Entity>| -> DomainResult<()> {
        entities.iter().try_for_each(|e| u.require(permission(*e)))
    };
    let (revision, plan) = svc
        .policy
        .restore(VersionId(id), &body.base_revision, &u.0.email, &permit)
        .await?;
    Ok(Json(json!({ "data": {
        "revision": revision,
        "changes": plan.changes.len(),
        "disabled": plan.disabled.len(),
        "removed": plan.removed.len(),
    } })))
}
