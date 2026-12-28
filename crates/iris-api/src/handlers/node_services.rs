//! Whether the programs that Iris needs work on every node: KumoMTA, rspamd and kumo-proxy
//! (spec 022). For the dashboard and Self Test.

use axum::extract::State;
use axum::Json;
use iris_core::node_services::{MtaState, NodeReport, PolicyUse, RestartWay, RspamdState};
use iris_core::proxy_route::SINGLE_NODE;
use iris_core::Permission;
use iris_policy::proxy_routes::{advice, Level, RouteStatus};
use iris_selftest::{CheckCategory, CheckResult};
use serde::Serialize;
use serde_json::{json, Value};

use super::kumo_config::cluster_nodes;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const CONNECT: &str = "run `sudo iris kumomta install` on this node";
const KUMOMTA: &str = "kumomta";
const RSPAMD: &str = "rspamd";
const PROXY: &str = "kumo_proxy";

/// One thing that was looked at.
#[derive(Debug, Clone, Serialize)]
struct Finding {
    service: &'static str,
    #[serde(skip)]
    name: &'static str,
    /// `None`: the program is not needed there.
    level: Option<Level>,
    detail: String,
    /// What to do; empty if nothing.
    advice: String,
}

impl Finding {
    fn new(
        service: &'static str,
        name: &'static str,
        level: Level,
        detail: impl Into<String>,
        advice: impl Into<String>,
    ) -> Self {
        Self {
            service,
            name,
            level: Some(level),
            detail: detail.into(),
            advice: advice.into(),
        }
    }

    fn unused(service: &'static str, detail: &str) -> Self {
        Self {
            service,
            name: "",
            level: None,
            detail: detail.into(),
            advice: String::new(),
        }
    }

    fn check(&self, node: &str) -> Option<CheckResult> {
        let (category, seen) = (CheckCategory::Services, Some(self.detail.clone()));
        let (name, hint) = (self.name, self.advice.as_str());
        Some(match self.level? {
            Level::Ok => CheckResult::pass(category, node, name, seen),
            Level::Warning => CheckResult::warn(category, node, name, seen, hint),
            Level::Failed => CheckResult::fail(category, node, name, seen, hint),
            Level::Unknown => CheckResult::unknown(category, node, name, seen, hint),
        })
    }
}

fn severity(level: Option<Level>) -> u8 {
    match level {
        None => 0,
        Some(Level::Ok) => 1,
        Some(Level::Unknown) => 2,
        Some(Level::Warning) => 3,
        Some(Level::Failed) => 4,
    }
}

fn runs(s: &MtaState) -> Finding {
    let finding =
        |level, seen: &str, hint: &str| Finding::new(KUMOMTA, "KumoMTA runs", level, seen, hint);
    match &s.problem {
        None if s.running => finding(Level::Ok, "it answers", ""),
        None => finding(
            Level::Ok,
            "it answers; it runs in another container or on another host, so which policy it \
             loads is not checked",
            "",
        ),
        Some(problem) if s.running => finding(
            Level::Failed,
            &format!("it runs, but does not answer: {problem}"),
            "see `journalctl -u kumomta`, and check that kumomta.base_url is its HTTP listener",
        ),
        Some(_) if s.installed => finding(
            Level::Failed,
            "installed, but not running",
            "`sudo systemctl enable --now kumomta`; if it stops again, see `journalctl -u kumomta`",
        ),
        Some(_) => finding(
            Level::Failed,
            "KumoMTA is not installed",
            &format!("install the package `kumomta`, then {CONNECT}"),
        ),
    }
}

/// `None` if nothing can be said.
fn policy(s: &MtaState) -> Option<Finding> {
    let finding = |level, seen: String, hint: String| {
        Finding::new(
            KUMOMTA,
            "KumoMTA loads the policy of Iris",
            level,
            seen,
            hint,
        )
    };
    let loads = s.loads.as_deref()?;
    let path = &s.config_path;
    Some(match s.policy {
        PolicyUse::Iris if s.config_present => finding(Level::Ok, path.clone(), String::new()),
        PolicyUse::Iris => finding(
            Level::Warning,
            format!("no configuration was applied here yet: {path} does not exist"),
            "apply the configuration".into(),
        ),
        PolicyUse::Other => finding(
            Level::Failed,
            format!("it runs {loads}, which does not load {path}"),
            format!("nothing that you apply has an effect here: {CONNECT}"),
        ),
        PolicyUse::Unknown => finding(
            Level::Unknown,
            format!("Iris cannot read {loads}"),
            format!("check that it loads {path}"),
        ),
    })
}

fn control(s: &MtaState) -> Finding {
    let finding = |level, seen: &str| {
        let hint = if level == Level::Ok { "" } else { CONNECT };
        Finding::new(KUMOMTA, "Iris controls KumoMTA", level, seen, hint)
    };
    if let Some(problem) = &s.write_problem {
        let seen = format!("Iris cannot write its policy: {problem}");
        return finding(Level::Failed, &seen);
    }
    match s.restart {
        RestartWay::Ready => finding(
            Level::Ok,
            "it can write the policy, and a way to restart is set up",
        ),
        RestartWay::Missing => finding(
            Level::Warning,
            "Iris cannot restart KumoMTA, so changed listeners wait for you",
        ),
        RestartWay::NeedsRights => finding(
            Level::Warning,
            "the restart command calls systemctl, for which the user of Iris usually lacks the \
             right",
        ),
        RestartWay::Unknown => finding(Level::Warning, "it is not known how Iris restarts KumoMTA"),
    }
}

fn kumomta(s: &MtaState) -> Vec<Finding> {
    if s.stub {
        return vec![Finding::new(
            KUMOMTA,
            "KumoMTA runs",
            Level::Warning,
            "Iris is in stub mode: it only pretends to have a KumoMTA",
            format!("for real mail {CONNECT}"),
        )];
    }
    let mut all = vec![runs(s)];
    if s.installed || s.problem.is_none() {
        all.extend(policy(s));
        all.push(control(s));
    }
    all
}

/// `wanted`: an inbound route wants its mail to be scanned.
fn rspamd(s: &RspamdState, wanted: bool) -> Finding {
    let finding =
        |level, seen: &str, hint: &str| Finding::new(RSPAMD, "rspamd answers", level, seen, hint);
    match (&s.problem, wanted) {
        (_, true) if !s.used => finding(
            Level::Warning,
            "inbound routes want a spam check, but rspamd is off in Iris: their mail is not \
             checked",
            "install rspamd, then set IRIS_RSPAMD_STUB=false and IRIS_RSPAMD_BASE_URL",
        ),
        _ if !s.used => Finding::unused(RSPAMD, "off; no inbound route wants a spam check"),
        (None, _) => finding(Level::Ok, "it answers", ""),
        (Some(problem), true) => finding(
            Level::Failed,
            &format!("{problem}: inbound mail passes without a spam check"),
            "check that rspamd is installed and runs (`systemctl status rspamd`), and \
             rspamd.base_url",
        ),
        (Some(problem), false) => finding(
            Level::Warning,
            &format!("{problem}; no inbound route wants a spam check yet"),
            "check that rspamd is installed and runs (`systemctl status rspamd`), and \
             rspamd.base_url",
        ),
    }
}

/// The proxy of `node`, as the nodes that send through it find it. The worst result.
fn proxy(node: &str, routes: &[RouteStatus]) -> Finding {
    let through = routes
        .iter()
        .filter(|r| r.node_id != node && r.owner_node.as_deref() == Some(node));
    let Some(worst) = through.max_by_key(|r| severity(Some(r.level))) else {
        return Finding::unused(PROXY, "no other node sends from the addresses of this one");
    };
    let detail = match worst.level {
        Level::Ok => "the other nodes can send through it".into(),
        _ => format!("{} from {}: {}", worst.ip, worst.node_id, worst.detail),
    };
    let hint = match worst.level {
        Level::Ok => String::new(),
        _ => advice(worst),
    };
    Finding::new(PROXY, "kumo-proxy works", worst.level, detail, hint)
}

fn of_node(report: Option<&NodeReport>, wanted: bool) -> Vec<Finding> {
    let Some(state) = report.filter(|r| r.fresh).map(|r| &r.state) else {
        return vec![Finding::new(
            KUMOMTA,
            "KumoMTA runs",
            Level::Unknown,
            "no report within 3 minutes",
            "Iris is off on this node, or has a version before 0.7.0",
        )];
    };
    let mut all = kumomta(&state.mta);
    all.push(rspamd(&state.rspamd, wanted));
    all
}

/// All nodes with what they report.
async fn nodes(svc: &Services) -> Result<Vec<(String, Option<NodeReport>)>, ApiError> {
    let reports = svc.node_services.list().await?;
    if !svc.cluster_enabled {
        // Older ones are of an earlier name of this node.
        let fresh = reports.into_iter().filter(|r| r.fresh);
        let mut nodes: Vec<_> = fresh.map(|r| (r.node_id.clone(), Some(r))).collect();
        if nodes.is_empty() {
            nodes.push((SINGLE_NODE.into(), None));
        }
        return Ok(nodes);
    }
    let report = |id: &str| reports.iter().find(|r| r.node_id == id).cloned();
    let nodes = cluster_nodes(svc).await?.into_iter();
    Ok(nodes
        .map(|n| (n.node_id.clone(), report(&n.node_id)))
        .collect())
}

async fn scan_wanted(svc: &Services) -> Result<bool, ApiError> {
    let routes = svc.inbound.list().await?;
    let scans = |mode: &str| !matches!(mode, "" | "off");
    Ok(routes.iter().any(|r| r.enabled && scans(&r.spam_scan)))
}

/// For Self Test. The proxies are part of its routes between nodes.
pub(super) async fn checks(svc: &Services) -> Result<Vec<CheckResult>, ApiError> {
    let wanted = scan_wanted(svc).await?;
    let nodes = nodes(svc).await?;
    let of = |(id, report): &(String, Option<NodeReport>)| -> Vec<CheckResult> {
        let found = of_node(report.as_ref(), wanted);
        found.iter().filter_map(|f| f.check(id)).collect()
    };
    Ok(nodes.iter().flat_map(of).collect())
}

/// Whether KumoMTA, rspamd and kumo-proxy work on every node.
#[utoipa::path(get, path = "/api/v1/cluster/services",
    responses((status = 200, description = "Per node: `node_id`, `checked_at` (null: never) and \
            `services`, each with `service` (`kumomta`, `rspamd` or `kumo_proxy`), `level` \
            (`ok`, `warning`, `failed`, `unknown`, or null if it is not needed there), `detail` \
            and `advice`. The worst result of each program. Also without a cluster, then \
            without kumo-proxy"),
        (status = 403, description = "`cluster:read` is missing")))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::ClusterRead)?;
    let svc = s.services()?;
    let wanted = scan_wanted(svc).await?;
    let routes = if svc.cluster_enabled {
        super::proxy_routes::all(svc, false).await?
    } else {
        vec![]
    };
    let mut data = vec![];
    for (id, report) in nodes(svc).await? {
        let mut found = of_node(report.as_ref(), wanted);
        if svc.cluster_enabled {
            found.push(proxy(&id, &routes));
        }
        let services: Vec<&Finding> = [KUMOMTA, RSPAMD, PROXY]
            .iter()
            .filter_map(|name| {
                // Of equal ones the first.
                let of_service = found.iter().rev().filter(|f| f.service == *name);
                of_service.max_by_key(|f| severity(f.level))
            })
            .collect();
        let checked_at = report.map(|r| r.checked_at);
        data.push(json!({ "node_id": id, "checked_at": checked_at, "services": services }));
    }
    Ok(Json(json!({ "data": data })))
}
