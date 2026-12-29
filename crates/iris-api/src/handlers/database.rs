//! The primary database and its standbys (specs 032 and 033), for the dashboard and Self Test.

use axum::extract::State;
use axum::Json;
use iris_core::database_state::{AutoSwitch, DatabaseServer, DatabaseState, ServerRole};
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

fn state(svc: &Services) -> DatabaseState {
    svc.database.borrow().clone()
}

/// With three servers other words are right, and with the automatic switch Iris repairs a
/// server by itself.
fn judge_in(s: &DatabaseServer, auto: Option<&AutoSwitch>) -> (Level, String, &'static str) {
    let (level, seen, advice) = judge(s);
    let Some(auto) = auto else {
        return (level, seen, advice);
    };
    let seen = seen
        .replace(". There is no standby now", "")
        .replace(", so there is no standby now", "");
    let repaired = matches!(s.role, ServerRole::Outdated | ServerRole::Standby);
    if auto.on && repaired && level == Level::Warning && !advice.is_empty() {
        return (
            level,
            seen,
            "Iris repairs it by itself. If that takes long, see the log of Iris on this node.",
        );
    }
    (level, seen, advice)
}

/// Whether Iris could switch by itself now.
fn judge_auto(auto: &AutoSwitch, servers: &[DatabaseServer]) -> (Level, String, &'static str) {
    if let Some(server) = &auto.pending {
        let text = format!("the database moves to {server}");
        return (Level::Warning, text, "This takes some seconds.");
    }
    if !auto.on {
        return (
            Level::Ok,
            "off: if the primary is lost, somebody must run `sudo iris database promote`".into(),
            "To let Iris do it, run `sudo iris database auto on`.",
        );
    }
    let follows = |s: &&DatabaseServer| s.role == ServerRole::Standby && judge(s).0 == Level::Ok;
    match servers.iter().filter(follows).count() {
        0 => (
            Level::Failed,
            "on, but no standby follows, so changes wait".into(),
            "Bring one of the other database servers back.",
        ),
        1 => (
            Level::Warning,
            "on, but only one standby follows: if the primary is lost now, Iris cannot switch"
                .into(),
            "See the other database servers.",
        ),
        _ => (
            Level::Ok,
            "on: if the primary is lost, Iris moves the database by itself".into(),
            "",
        ),
    }
}

/// For Self Test. Nothing with only one server.
pub(super) fn checks(svc: &Services) -> Vec<CheckResult> {
    let state = state(svc);
    let of = |label: &str, name: &str, judged: (Level, String, &'static str)| {
        let (level, seen, hint) = judged;
        let (category, seen) = (CheckCategory::Services, Some(seen));
        match level {
            Level::Ok => CheckResult::pass(category, label, name, seen),
            Level::Failed => CheckResult::fail(category, label, name, seen, hint),
            _ => {
                let hint = if hint.is_empty() {
                    "See the other database server."
                } else {
                    hint
                };
                CheckResult::warn(category, label, name, seen, hint)
            }
        }
    };
    let auto = state.auto.as_ref();
    let server = |s: &DatabaseServer| of(&s.address, "Database server", judge_in(s, auto));
    let mut all: Vec<CheckResult> = state.servers.iter().map(server).collect();
    if let Some(auto) = auto {
        let judged = judge_auto(auto, &state.servers);
        all.push(of("Automatic switch", "Database", judged));
    }
    all
}

/// The primary database and its standbys, as this node finds them.
#[utoipa::path(get, path = "/api/v1/cluster/database",
    responses((status = 200, description = "Per server: `address`, `role` (`primary`, \
            `unconfirmed`, `standby`, `outdated`, `foreign` or `unreachable`), `behind_secs` and \
            `behind_bytes` of a standby, `level` (`ok`, `warning`, `failed`), `detail` and \
            `advice`. Empty if `data.database.hosts` does not name several \
            servers. `auto` is the automatic switch, only with three servers: `on`, `switches`, \
            `pending` (the server to which the database moves now), `level`, `detail`, `advice`"),
        (status = 403, description = "`cluster:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let state = state(s.services()?);
    let of = |s: &DatabaseServer| {
        let (level, detail, advice) = judge_in(s, state.auto.as_ref());
        json!({
            "address": s.address, "role": s.role, "behind_secs": s.behind_secs,
            "behind_bytes": s.behind_bytes, "level": level, "detail": detail, "advice": advice,
        })
    };
    let data: Vec<Value> = state.servers.iter().map(of).collect();
    let auto = state.auto.as_ref().map(|a| {
        let (level, detail, advice) = judge_auto(a, &state.servers);
        json!({
            "on": a.on, "switches": a.switches, "pending": a.pending, "level": level,
            "detail": detail, "advice": advice,
        })
    });
    Ok(Json(json!({ "data": data, "auto": auto })))
}
