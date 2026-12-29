//! The primary database and its standby (spec 032), for the dashboard and Self Test.

use axum::extract::State;
use axum::Json;
use iris_core::database_state::{DatabaseServer, ServerRole};
use iris_core::Permission;
use iris_policy::proxy_routes::Level;
use iris_selftest::{CheckCategory, CheckResult};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// A standby that lacks something for longer is a problem.
const BEHIND_SECS: i64 = 60;

/// Level, what is seen, and what to do.
fn judge(s: &DatabaseServer) -> (Level, String, &'static str) {
    match s.role {
        ServerRole::Primary => (Level::Ok, "Iris uses it".into(), ""),
        ServerRole::Unconfirmed => (
            Level::Failed,
            "it acts as the primary, but Iris does not use it".into(),
            "Check that more than half of the Iris nodes run and reach each other.",
        ),
        ServerRole::Standby => match (s.behind_secs, s.behind_bytes) {
            (Some(secs), Some(bytes)) if secs > BEHIND_SECS => (
                Level::Warning,
                format!(
                    "it has been behind for {} minutes and lacks {} MB",
                    secs / 60,
                    bytes.div_euclid(1 << 20) + 1
                ),
                "See the log of PostgreSQL there. If it does not catch up, run \
                 `sudo iris database rejoin` on this server.",
            ),
            (Some(_), _) => (Level::Ok, "it follows the primary".into(), ""),
            _ => (Level::Warning, "there is no primary to follow".into(), ""),
        },
        ServerRole::Outdated => (
            Level::Warning,
            "it was the primary before and still acts as one; Iris ignores it. There is no \
             standby now"
                .into(),
            "Run `sudo iris database rejoin` on this server.",
        ),
        ServerRole::Foreign => (
            Level::Warning,
            "it holds another database, so there is no standby now".into(),
            "Run `sudo iris database standby` on this server.",
        ),
        ServerRole::Unreachable => (
            Level::Warning,
            "it does not answer, so there is no standby now".into(),
            "Check that the server and its PostgreSQL run, and that port 5432 is open. If it is \
             not set up yet, run `sudo iris database standby` there.",
        ),
    }
}

fn servers(svc: &Services) -> Vec<DatabaseServer> {
    svc.database.borrow().servers.clone()
}

/// For Self Test. Nothing with only one server.
pub(super) fn checks(svc: &Services) -> Vec<CheckResult> {
    let of = |s: DatabaseServer| {
        let (level, seen, hint) = judge(&s);
        let (category, seen) = (CheckCategory::Services, Some(seen));
        let name = "Database server";
        match level {
            Level::Ok => CheckResult::pass(category, &s.address, name, seen),
            Level::Failed => CheckResult::fail(category, &s.address, name, seen, hint),
            _ => {
                let hint = if hint.is_empty() {
                    "See the other database server."
                } else {
                    hint
                };
                CheckResult::warn(category, &s.address, name, seen, hint)
            }
        }
    };
    servers(svc).into_iter().map(of).collect()
}

/// The primary database and its standby, as this node finds them.
#[utoipa::path(get, path = "/api/v1/cluster/database",
    responses((status = 200, description = "Per server: `address`, `role` (`primary`, \
            `unconfirmed`, `standby`, `outdated`, `foreign` or `unreachable`), `behind_secs` and \
            `behind_bytes` of a standby, `level` (`ok`, `warning`, `failed`), `detail` and \
            `advice`. Empty if `data.database.hosts` does not name two servers"),
        (status = 403, description = "`cluster:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let of = |s: DatabaseServer| {
        let (level, detail, advice) = judge(&s);
        json!({
            "address": s.address, "role": s.role, "behind_secs": s.behind_secs,
            "behind_bytes": s.behind_bytes, "level": level, "detail": detail, "advice": advice,
        })
    };
    let data: Vec<Value> = servers(s.services()?).into_iter().map(of).collect();
    Ok(Json(json!({ "data": data })))
}
