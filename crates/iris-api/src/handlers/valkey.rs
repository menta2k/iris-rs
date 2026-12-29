//! The members of the Valkey cluster (spec 034), for Cluster Health and Self Test.

use axum::extract::State;
use axum::Json;
use iris_core::valkey_state::{ValkeyMember, ValkeyRisk, ValkeyState};
use iris_core::Permission;
use iris_policy::proxy_routes::Level;
use iris_selftest::{CheckCategory, CheckResult};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Level, what is seen, and what to do.
type Judged = (Level, String, &'static str);

fn judge(m: &ValkeyMember, state: &ValkeyState) -> Judged {
    if !m.up {
        return (
            Level::Warning,
            "the other members do not reach it".into(),
            "Check that the server and this Valkey run, and that its port and the port 10000 \
             higher are open.",
        );
    }
    if m.copy_of.is_some() && !m.follows {
        return (
            Level::Warning,
            "it does not follow its main instance, or this node does not reach it".into(),
            "After a start this takes a moment. If it stays, see the log of this Valkey.",
        );
    }
    if m.copy_of.is_some() {
        return (
            Level::Ok,
            "takes over if its main instance is lost".into(),
            "",
        );
    }
    if m.slots > 0 && !state.has_copy(m) {
        return (
            Level::Warning,
            "it has no working copy on another server: if it is lost, Valkey stops".into(),
            "Bring the member with its copy back.",
        );
    }
    let share = f64::from(m.slots) * 100.0 / 16384.0;
    (Level::Ok, format!("holds {share:.0}% of the data"), "")
}

/// The cluster as a whole. `None` with a single Valkey.
fn judge_all(state: &ValkeyState) -> Option<Judged> {
    if let Some(problem) = &state.problem {
        return Some((
            Level::Failed,
            format!("it takes no data: {problem}"),
            "Bring the members that do not answer back. Until then, events wait on the nodes.",
        ));
    }
    if state.members.is_empty() {
        return None;
    }
    let (risk, advice) = match state.risk() {
        None => {
            let seen = "it takes data, and would go on if one server is lost";
            return Some((Level::Ok, seen.into(), ""));
        }
        Some(ValkeyRisk::FewServers) => (
            "its members are on fewer than three servers".into(),
            "Spread the members over three servers.",
        ),
        Some(ValkeyRisk::NoCopy(main)) => (
            format!("{main} has no working copy on another server"),
            "See the members below.",
        ),
        Some(ValkeyRisk::Crowded(server)) => {
            let advice = if state.to_move().is_some() {
                "Iris moves one of them by itself in about a minute. If it stays, see Workers: \
                 Iris tries again every five minutes."
            } else if state.complete() {
                "Iris cannot correct this: no copy on the free server belongs to one of them. \
                 Give it one with `valkey-cli cluster replicate`; Iris does the rest."
            } else {
                "Iris moves one of them by itself as soon as every member works."
            };
            (format!("{server} has more than one main instance"), advice)
        }
    };
    let seen = format!("it takes data, but may stop if a server is lost: {risk}");
    Some((Level::Warning, seen, advice))
}

/// For Self Test. Nothing with a single Valkey.
pub(super) fn checks(svc: &Services) -> Vec<CheckResult> {
    let state = svc.valkey.borrow().clone();
    let of = |label: &str, name: &str, (level, seen, hint): Judged| {
        let (category, seen) = (CheckCategory::Services, Some(seen));
        match level {
            Level::Ok => CheckResult::pass(category, label, name, seen),
            Level::Failed => CheckResult::fail(category, label, name, seen, hint),
            _ => CheckResult::warn(category, label, name, seen, hint),
        }
    };
    let members = state.members.iter();
    let member = |m: &ValkeyMember| of(&m.address, "Valkey member", judge(m, &state));
    judge_all(&state)
        .map(|judged| of("Valkey", "Valkey cluster", judged))
        .into_iter()
        .chain(members.map(member))
        .collect()
}

/// The members of the Valkey cluster, as this node finds them.
#[utoipa::path(get, path = "/api/v1/cluster/valkey",
    responses((status = 200, description = "Per member: `address`, `role` (`main` or `copy`), \
            `copy_of` (the address of its main instance), `level` (`ok`, `warning`, `failed`), \
            `detail` and `advice`. Empty with a single Valkey. `state` is the cluster as a whole: \
            `level`, `detail`, `advice`, or null with a single Valkey"),
        (status = 403, description = "`cluster:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let state = s.services()?.valkey.borrow().clone();
    let of = |m: &ValkeyMember| {
        let (level, detail, advice) = judge(m, &state);
        let role = if m.copy_of.is_some() { "copy" } else { "main" };
        json!({
            "address": m.address, "role": role, "copy_of": m.copy_of, "level": level,
            "detail": detail, "advice": advice,
        })
    };
    let data: Vec<Value> = state.members.iter().map(of).collect();
    let whole = judge_all(&state).map(
        |(level, detail, advice)| json!({ "level": level, "detail": detail, "advice": advice }),
    );
    Ok(Json(json!({ "data": data, "state": whole })))
}
