//! What a policy would do with a message, and saved tests of it (spec 019).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_core::simulation::{NewPolicyTest, PolicyTest, SimulatedMessage};
use iris_core::warmup::node_limit;
use iris_core::{DomainError, ErrorKind, Permission, VersionId};
use iris_policy::{SimulatedPolicy, Target};
use iris_simulator::{simulate, Facts, Simulation, Step};
use iris_workers::limit_parts;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use utoipa::ToSchema;

use super::delivery_lookup::{explain, prepare_candidates, Evidence};
use super::kumo_config::{behind, cluster_nodes};
use super::outbound::id;
use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

/// Each run keeps one processor busy.
static RUNS: Semaphore = Semaphore::const_new(2);
const MAX_WAIT: Duration = Duration::from_secs(10);
/// For all saved tests together.
const MAX_TESTING: Duration = Duration::from_secs(10);
const MAX_TARGETS: usize = 3;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunBody {
    pub message: SimulatedMessage,
    /// `active`, `pending` or the number of a version.
    pub targets: Vec<Value>,
    pub node: Option<String>,
    /// Include read-only delivery evidence for up to two configurations.
    #[serde(default)]
    pub inspect: bool,
    /// Optional VMTA identity to look for among possible candidates.
    pub source_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunTestsBody {
    pub target: Value,
    pub node: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunResponse {
    data: RunResults,
}

#[derive(Debug, Serialize, ToSchema)]
struct RunResults {
    results: Vec<RunSide>,
    differences: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observations: Option<CurrentObservations>,
}

#[derive(Debug, Serialize, ToSchema)]
struct RunSide {
    target: Value,
    revision: Option<String>,
    #[schema(value_type = Option<Object>)]
    result: Option<Simulation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<Evidence>,
}

#[derive(Debug, Serialize, ToSchema)]
struct CurrentObservations {
    /// Null when current suppression was not checked.
    suppressed_now: Option<bool>,
}

fn target(value: &Value) -> Result<Target, DomainError> {
    match value {
        Value::String(s) if s == "active" => Some(Target::Active),
        Value::String(s) if s == "pending" => Some(Target::Pending),
        Value::Number(n) => n.as_i64().map(|n| Target::Version(VersionId(n))),
        _ => None,
    }
    .ok_or_else(|| DomainError::validation("a target is `active`, `pending` or a version number"))
}

/// The policy of `target` as `node` gets it, by default this one.
pub(super) async fn policy(
    svc: &Services,
    target: Target,
    node: Option<&str>,
    require_adopted: bool,
) -> Result<Option<SimulatedPolicy>, ApiError> {
    let nodes = cluster_nodes(svc).await?;
    let this = svc.leadership.state().node_id.as_str().to_string();
    let me = nodes.iter().find(|n| n.node_id == node.unwrap_or(&this));
    if let (Some(node), None) = (node, me) {
        return Err(DomainError::validation(format!("there is no node {node}")).into());
    }
    let own = match (me, &svc.node_registry) {
        (Some(me), Some(registry))
            if target == Target::Active && behind(svc, &nodes).await?.contains(&me.node_id) =>
        {
            let adopted = registry.adopted(&me.node_id).await?;
            if require_adopted && adopted.is_none() {
                return Ok(None);
            }
            adopted
        }
        _ => None,
    };
    let policy = svc.policy.policy_of(target, me, &nodes, own.as_ref());
    Ok(policy.await?)
}

/// The numbers that Iris writes to Redis for the policy.
pub(super) async fn warmup_limits(svc: &Services) -> Result<BTreeMap<String, String>, ApiError> {
    let snapshot = svc.policy.active_snapshot().await?.unwrap_or_default();
    let nodes = svc.node_registry.as_deref().filter(|_| svc.cluster_enabled);
    let parts = limit_parts(&snapshot, nodes).await?;
    let limits = svc.warmups.list().await?.into_iter().filter_map(|w| {
        let daily = w.daily_limit().filter(|_| w.status.limits())?;
        let key = format!("{}:{}", w.vmta_id?, w.ip.as_ref()?);
        Some((key, node_limit(daily, parts)))
    });
    Ok(limits.collect())
}

/// Suppressions are told only to those who may see them.
async fn suppressed(
    svc: &Services,
    u: &AuthUser,
    recipient: &str,
) -> Result<Option<bool>, ApiError> {
    if u.require(Permission::SuppressionRead).is_err() {
        return Ok(None);
    }
    let address = recipient.to_lowercase();
    Ok(Some(svc.suppressions.is_suppressed(&address).await?))
}

/// Leaves out where inbound routes lead, for those who may not see them.
fn without_destination(result: Simulation) -> Simulation {
    let hidden = |step: Step| match step.event.as_str() {
        "delivery" => Step {
            text: "Where it goes is not shown: you may not see inbound routes.".into(),
            ..step
        },
        _ => step,
    };
    Simulation {
        destination: None,
        steps: result.steps.into_iter().map(hidden).collect(),
        ..result
    }
}

/// Runs `work`, which keeps a processor busy, without blocking other requests.
pub(super) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, DomainError> + Send + 'static,
) -> Result<T, ApiError> {
    let busy = || DomainError::new(ErrorKind::Dependency, "BUSY", "other simulations still run");
    let permit = tokio::time::timeout(MAX_WAIT, RUNS.acquire())
        .await
        .map_err(|_| busy())?
        .map_err(|_| busy())?;
    let done = tokio::task::spawn_blocking(move || {
        // Kept until the work is done, also if the client is gone.
        let _permit = permit;
        work()
    })
    .await;
    Ok(done.map_err(|e| DomainError::internal(format!("simulation: {e}")))??)
}

#[utoipa::path(post, path = "/api/v1/simulator/run",
    request_body(content = Object, description = "`message`: `recipient`, and optional \
        `sender` (empty for a bounce), `headers` (up to 100 of `name` and `value`), \
        `client_ip` (the server itself by default), `listener` (`address:port`, the first by \
        default), `login` (user name; the password is assumed to be right) and `spam_result` \
        (`clean`, `suspicious`, `spam`). `targets`: up to 3 of `active`, `pending` and \
        version numbers. `node`: whose policy, in a cluster. `inspect`: delivery evidence for up \
        to two targets; `source_id` optionally checks a VMTA ID against the candidates"),
    responses(
        (status = 200, description = "`results` in the order of `targets`, each with `target`, \
            `revision` and `result` (null if nothing was applied yet), and the names of the \
            `differences` between the first two. Inspection adds `evidence` to each result and \
            `observations` for current facts. Nothing is sent or written. Whether a recipient is \
            suppressed is told only with `suppression:read`, and where an inbound route leads \
            only with `webhook:read`", body = RunResponse),
        (status = 400, description = "The message, a target or the node is not usable"),
        (status = 403, description = "`routing:read` is missing, or `vmta:read` for a version"),
        (status = 404, description = "A version does not exist (any more)"),
        (status = 503, description = "Too many simulations run"),
    ))]
pub async fn run(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RunBody>,
) -> Result<Json<RunResponse>, ApiError> {
    u.require(Permission::RoutingRead)?;
    let svc = s.services()?;
    b.message.validate()?;
    let max_targets = if b.inspect { 2 } else { MAX_TARGETS };
    if b.targets.is_empty() || b.targets.len() > max_targets {
        return Err(DomainError::validation(format!("give 1 to {max_targets} targets")).into());
    }
    if b.inspect && b.node.is_some() {
        u.require(Permission::ClusterRead)?;
    }
    let source = if let Some(source) = &b.source_id {
        u.require(Permission::VmtaRead)?;
        if !b.inspect {
            return Err(DomainError::validation("source_id requires inspect").into());
        }
        Some(id(source)?)
    } else {
        None
    };
    let mut policies = vec![];
    for value in &b.targets {
        let target = target(value)?;
        if matches!(target, Target::Version(_)) {
            u.require(Permission::VmtaRead)?;
        }
        policies.push(policy(svc, target, b.node.as_deref(), b.inspect).await?);
    }
    let suppression = suppressed(svc, &u, &b.message.recipient).await?;
    let facts = if b.inspect {
        // Current counters and suppression state do not belong to a revision.
        // Show observations separately so both sides evaluate policy only.
        Facts::default()
    } else {
        Facts {
            suppressed: suppression,
            warmups: warmup_limits(svc).await?,
            message_id: None,
        }
    };
    let routes = u.require(Permission::WebhookRead).is_ok();
    let show_version = u.require(Permission::VmtaRead).is_ok();
    let show_node = u.require(Permission::ClusterRead).is_ok();
    let inspect = b.inspect;
    let message = b.message;
    let results = off_thread(move || {
        let one = |p: SimulatedPolicy| {
            let mut shown = simulate(&p.content, &message, &facts)?;
            if !routes {
                shown = without_destination(shown);
            }
            let evidence = inspect.then(|| {
                prepare_candidates(&p, &mut shown);
                explain(&p, &shown, &message, source, show_version, show_node)
            });
            Ok((p.revision, shown, evidence))
        };
        let run = |policy: Option<SimulatedPolicy>| policy.map(one).transpose();
        policies.into_iter().map(run).collect::<Result<Vec<_>, _>>()
    })
    .await?;
    let differences = match &results[..] {
        [Some((_, a, _)), Some((_, b, _)), ..] => {
            let mut fields = a.differences(b);
            if inspect && (a.policy_rule != b.policy_rule || a.egress_origin != b.egress_origin) {
                fields.push("routing");
            }
            fields
        }
        _ => vec![],
    };
    let results = b
        .targets
        .into_iter()
        .zip(results)
        .map(|(target, result)| match result {
            Some((revision, simulation, evidence)) => RunSide {
                target,
                revision: Some(revision.0),
                result: Some(simulation),
                evidence,
            },
            None => RunSide {
                target,
                revision: None,
                result: None,
                evidence: None,
            },
        })
        .collect();
    Ok(Json(RunResponse {
        data: RunResults {
            results,
            differences,
            observations: inspect.then_some(CurrentObservations {
                suppressed_now: suppression,
            }),
        },
    }))
}

#[utoipa::path(get, path = "/api/v1/simulator/tests", responses(
    (status = 200, description = "The saved tests by name: `message` as for \
        `/simulator/run`, and `expected` with `decision` and optional `pool` and `route`"),
    (status = 403, description = "`routing:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingRead)?;
    Ok(Json(
        json!({ "data": s.services()?.policy_tests.list().await? }),
    ))
}

async fn audited(svc: &Services, u: &AuthUser, action: &str, id: String, name: &str) {
    let detail = json!({ "name": name });
    record_action(svc, u, action, ("policy_test", id), true, detail).await;
}

#[utoipa::path(post, path = "/api/v1/simulator/tests",
    request_body(content = Object, description = "`name`, `message` and `expected`"),
    responses(
        (status = 201, description = "Saved"),
        (status = 400, description = "Not usable"),
        (status = 403, description = "`routing:write` is missing"),
        (status = 409, description = "The name exists, or 200 tests are saved"),
    ))]
pub async fn create(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<NewPolicyTest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    b.validate()?;
    let test = svc.policy_tests.create(&b, &u.0.email).await?;
    audited(
        svc,
        &u,
        "policy_test.create",
        test.id.to_string(),
        &test.name,
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "data": test }))))
}

#[utoipa::path(put, path = "/api/v1/simulator/tests/{id}",
    params(("id" = String, Path)),
    request_body(content = Object, description = "`name`, `message` and `expected`"),
    responses(
        (status = 200, description = "Replaced"),
        (status = 400, description = "Not usable"),
        (status = 403, description = "`routing:write` is missing"),
        (status = 404, description = "There is no such test"),
        (status = 409, description = "The name exists"),
    ))]
pub async fn update(
    State(s): State<AppState>,
    u: AuthUser,
    Path(test_id): Path<String>,
    Json(b): Json<NewPolicyTest>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    b.validate()?;
    let test = svc.policy_tests.update(id(&test_id)?, &b).await?;
    audited(svc, &u, "policy_test.update", test_id, &test.name).await;
    Ok(Json(json!({ "data": test })))
}

#[utoipa::path(delete, path = "/api/v1/simulator/tests/{id}",
    params(("id" = String, Path)),
    responses(
        (status = 204, description = "Deleted"),
        (status = 403, description = "`routing:write` is missing"),
        (status = 404, description = "There is no such test"),
    ))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(test_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::RoutingWrite)?;
    let svc = s.services()?;
    svc.policy_tests.delete(id(&test_id)?).await?;
    audited(svc, &u, "policy_test.delete", test_id, "").await;
    Ok(StatusCode::NO_CONTENT)
}

fn outcome(test: &PolicyTest, actual: Option<&Simulation>) -> Value {
    json!({
        "id": test.id,
        "name": test.name,
        "passed": actual.is_some_and(|a| a.meets(&test.expected)),
        "expected": test.expected,
        // Null if there was no time left.
        "actual": actual.map(|a| json!({
            "decision": a.decision, "pool": a.pool, "route": a.route, "text": a.text,
        })),
    })
}

#[utoipa::path(post, path = "/api/v1/simulator/tests/run",
    request_body(content = Object, description = "`target` and `node` as for `/simulator/run`"),
    responses(
        (status = 200, description = "`data`: every test with `passed`, `expected` and \
            `actual` (null if it was not run within 10 seconds); `revision` of the \
            configuration, null if nothing was applied yet; `suppressions_checked`: false \
            without `suppression:read`"),
        (status = 400, description = "The target or node is not usable"),
        (status = 403, description = "`routing:read` is missing"),
        (status = 503, description = "Too many simulations run"),
    ))]
pub async fn run_tests(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<RunTestsBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::RoutingRead)?;
    let svc = s.services()?;
    let checked = u.require(Permission::SuppressionRead).is_ok();
    let target = target(&b.target)?;
    if matches!(target, Target::Version(_)) {
        u.require(Permission::VmtaRead)?;
    }
    let policy = policy(svc, target, b.node.as_deref(), false).await?;
    let Some(SimulatedPolicy {
        revision, content, ..
    }) = policy
    else {
        return Ok(Json(json!({
            "data": [], "revision": null, "suppressions_checked": checked
        })));
    };
    let warmups = warmup_limits(svc).await?;
    let mut tests = vec![];
    for test in svc.policy_tests.list().await? {
        let facts = Facts {
            suppressed: suppressed(svc, &u, &test.message.recipient).await?,
            warmups: warmups.clone(),
            message_id: None,
        };
        tests.push((test, facts));
    }
    let data = off_thread(move || {
        let end = Instant::now() + MAX_TESTING;
        let run = |(test, facts): &(PolicyTest, Facts)| {
            if Instant::now() > end {
                return Ok(outcome(test, None));
            }
            let actual = simulate(&content, &test.message, facts)?;
            Ok(outcome(test, Some(&actual)))
        };
        tests
            .iter()
            .map(run)
            .collect::<Result<Vec<_>, DomainError>>()
    })
    .await?;
    Ok(Json(json!({
        "data": data, "revision": revision, "suppressions_checked": checked
    })))
}
