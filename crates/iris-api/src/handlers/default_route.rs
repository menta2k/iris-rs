//! Where mail goes that no routing rule matches (spec 027).

use axum::extract::State;
use axum::Json;
use iris_core::repo::{DefaultRoute, NewVmtaGroup};
use iris_core::{DomainError, Permission};
use iris_selftest::report::{CheckCategory, CheckResult};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

async fn answer(svc: &Services) -> Result<Json<Value>, DomainError> {
    let route = svc.outbound.default_route().await?;
    Ok(Json(json!({ "data": {
        "egress_pool": route.as_ref().map(|r| &r.name),
        "kind": route.as_ref().map(|r| if r.is_group { "group" } else { "vmta" }),
        "problem": svc.policy.default_route_problem().await?,
    } })))
}

#[utoipa::path(get, path = "/api/v1/default-route", responses(
    (status = 200, description = "`egress_pool`: the VMTA or group for mail that no routing rule \
        matches, or null for the address of the machine; `kind`: `vmta` or `group`; `problem`: \
        why it is not used, if so"),
    (status = 403, description = "`routing:read` is missing"),
))]
pub async fn get_default_route(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingRead)?;
    Ok(answer(s.services()?).await?)
}

#[derive(Debug, Deserialize)]
pub struct DefaultRouteBody {
    /// Required, so that a misspelled field does not remove the default route.
    #[serde(deserialize_with = "Option::deserialize")]
    pub egress_pool: Option<String>,
}

#[utoipa::path(put, path = "/api/v1/default-route", request_body(
    content = Object, content_type = "application/json",
    description = "`egress_pool`: the name of a VMTA group or VMTA, or null for none",
), responses(
    (status = 200, description = "As for GET. Takes effect after Apply config"),
    (status = 400, description = "There is no such VMTA or group, or it cannot send"),
    (status = 403, description = "`routing:write` is missing"),
))]
pub async fn set_default_route(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DefaultRouteBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    let name = b.egress_pool.as_deref().map(str::trim).unwrap_or_default();
    let new = if name.is_empty() {
        None
    } else {
        Some(find(svc, name).await?)
    };
    let old = svc.outbound.default_route().await?;
    svc.outbound.set_default_route(new.as_ref()).await?;
    crate::audit::record(
        svc.audit.as_ref(),
        iris_core::repo::NewAuditEntry {
            actor_user_id: Uuid::parse_str(&u.0.sub).ok(),
            actor_email: Some(u.0.email.clone()),
            action: "default_route.update".into(),
            target_type: Some("global_settings".into()),
            target_id: None,
            success: true,
            detail: json!({ "old": old.map(|r| r.name), "new": new.map(|r| r.name) }),
            request_id: None,
        },
    )
    .await;
    Ok(answer(svc).await?)
}

/// As in a routing rule, a group comes before a VMTA with the same name.
async fn find(svc: &Services, name: &str) -> Result<DefaultRoute, DomainError> {
    let refused = |why: String| Err(DomainError::validation(format!("egress_pool: {why}")));
    let vmtas = svc.outbound.list_vmtas().await?;
    let groups = svc.outbound.list_vmta_groups().await?;
    if let Some(g) = groups.iter().find(|g| g.name == name) {
        let sends = |id: Uuid| vmtas.iter().any(|v| v.id == id && v.enabled);
        if !g.enabled || !g.members.iter().any(|m| sends(m.vmta_id)) {
            return refused(format!(
                "the VMTA group '{name}' is disabled or has no enabled VMTA"
            ));
        }
        return Ok(DefaultRoute {
            id: g.id,
            name: g.name.clone(),
            is_group: true,
        });
    }
    match vmtas.iter().find(|v| v.name == name) {
        Some(v) if v.enabled => Ok(DefaultRoute {
            id: v.id,
            name: v.name.clone(),
            is_group: false,
        }),
        Some(_) => refused(format!("the VMTA '{name}' is disabled")),
        None => refused(format!(
            "there is no VMTA group or VMTA with the name '{name}'"
        )),
    }
}

/// Refuses a change after which the default route could not send. If it cannot already,
/// nothing gets worse.
async fn refuse(svc: &Services, name: &str) -> Result<(), DomainError> {
    if svc.policy.default_route_problem().await?.is_some() {
        return Ok(());
    }
    Err(DomainError::conflict(format!(
        "the default route {name} would have no enabled VMTA. Choose another default route \
         under Routing Rules first"
    )))
}

/// The VMTA `id` is about to be enabled or disabled.
pub(super) async fn check_vmta(svc: &Services, id: Uuid, enabled: bool) -> Result<(), DomainError> {
    if enabled {
        return Ok(());
    }
    let Some(route) = svc.outbound.default_route().await? else {
        return Ok(());
    };
    let affected = if route.is_group {
        let vmtas = svc.outbound.list_vmtas().await?;
        let groups = svc.outbound.list_vmta_groups().await?;
        let stays = |m: Uuid| m != id && vmtas.iter().any(|v| v.id == m && v.enabled);
        let group = groups.iter().find(|g| g.id == route.id);
        group.is_some_and(|g| !g.members.iter().any(|m| stays(m.vmta_id)))
    } else {
        route.id == id
    };
    if affected {
        refuse(svc, &route.name).await?;
    }
    Ok(())
}

/// The group `id` is about to become `new`.
pub(super) async fn check_group(
    svc: &Services,
    id: Uuid,
    new: &NewVmtaGroup,
) -> Result<(), DomainError> {
    let route = svc.outbound.default_route().await?;
    let Some(route) = route.filter(|r| r.is_group && r.id == id) else {
        return Ok(());
    };
    let vmtas = svc.outbound.list_vmtas().await?;
    let sends = |id: Uuid| vmtas.iter().any(|v| v.id == id && v.enabled);
    if new.enabled && new.members.iter().any(|m| sends(m.0)) {
        return Ok(());
    }
    refuse(svc, &route.name).await
}

/// For the self-test. Nothing if there are no VMTAs.
pub(super) async fn check(svc: &Services, vmtas: bool) -> Result<Option<CheckResult>, DomainError> {
    let (label, name) = ("mail without a rule", "default_route");
    if let Some(problem) = svc.policy.default_route_problem().await? {
        return Ok(Some(CheckResult::fail(
            CheckCategory::Dns,
            label,
            name,
            Some(problem),
            "Mail that no routing rule matches leaves from the address and with the name of the machine. Choose another default route under Routing Rules.",
        )));
    }
    Ok(match svc.outbound.default_route().await? {
        Some(r) => Some(CheckResult::pass(
            CheckCategory::Dns,
            label,
            name,
            Some(format!("uses {}", r.name)),
        )),
        None if vmtas => Some(CheckResult::warn(
            CheckCategory::Dns,
            label,
            name,
            Some("no default route".into()),
            "Mail that no routing rule matches leaves from the address and with the name of the machine, not of a VMTA. Choose a default route under Routing Rules.",
        )),
        None => None,
    })
}
