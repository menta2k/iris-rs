//! Moving waiting mail to another group (spec 052).
//!
//! KumoMTA does not say whether it can use a group, and mail for a group it cannot use
//! leaves the queues. So nothing is moved unless the target is usable as Iris knows it and
//! every node uses that configuration, and afterwards the messages are counted.

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::Json;
use chrono::Utc;
use iris_core::provider::Provider;
use iris_core::queue::{QueueCommandKind, QueueFilter};
use iris_core::queue_move::{
    group_of, state_of, why_not_movable, why_not_target, MoveCommand, MoveOrder, MovePart,
    NodeCount, QueueMove, Targets, MAX_REASON_CHARS, MAX_TARGET_CHARS,
};
use iris_core::{DomainError, Permission, QueueName};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::time::Instant;
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};

const MAX_NAME_CHARS: usize = 1_024;
/// More queues than one provider has domains with waiting mail.
const MAX_QUEUES: usize = 100;
const ALL_QUEUES: i64 = 20_000;
/// How long a request waits for the nodes and for the arrivals that KumoMTA's log brings.
const WAIT: Duration = Duration::from_secs(45);
/// Without a new arrival for so long, the request stops waiting for more.
const QUIET: Duration = Duration::from_secs(10);
const LOOK_EVERY: Duration = Duration::from_millis(500);
/// A node that has not finished by then does not any more.
const NODE_GIVEN_UP_SECS: i64 = 180;
/// Late arrivals still count for this long when the list is read.
const RECOUNT_SECS: i64 = 3_600;
/// After the request has answered, a move that is not done is looked at again for a while,
/// so that its end is kept and audited also if nobody opens the list.
const FOLLOW_EVERY: Duration = Duration::from_secs(15);
const FOLLOW_TIMES: u32 = 40;

fn checked(value: &str, what: &str, max: usize) -> Result<String, DomainError> {
    let value = value.trim();
    if value.chars().count() > max || value.chars().any(char::is_control) {
        return Err(DomainError::validation(format!("invalid {what}")));
    }
    Ok(value.to_string())
}

/// What is moved: one queue, or the queues of all domains of one provider.
enum Source {
    Queue(String),
    Provider(Provider),
}

impl Source {
    fn parse(queue: Option<&str>, provider: Option<&str>) -> Result<Self, DomainError> {
        fn given(v: Option<&str>) -> Option<&str> {
            v.map(str::trim).filter(|v| !v.is_empty())
        }
        match (given(queue), given(provider)) {
            (Some(queue), None) => {
                let queue = checked(queue, "queue", MAX_NAME_CHARS)?;
                if QueueName::parse(&queue).is_broad() {
                    return Err(DomainError::validation("name one queue"));
                }
                Ok(Self::Queue(queue))
            }
            (None, Some(key)) => Provider::from_key(key)
                .filter(|p| !p.is_internal() && p.key() != "other")
                .map(Self::Provider)
                .ok_or_else(|| DomainError::validation("provider: not a known provider")),
            _ => Err(DomainError::validation("name either a queue or a provider")),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Queue(queue) => queue.clone(),
            Self::Provider(provider) => format!("provider:{}", provider.key()),
        }
    }

    /// The provider of the queue's domain, to offer all its queues.
    fn provider(&self) -> Option<Value> {
        let Self::Queue(queue) = self else {
            return None;
        };
        let provider = Provider::of_domain(&QueueName::parse(queue).domain?);
        let known = !provider.is_internal() && provider.key() != "other";
        known.then(|| json!({ "key": provider.key(), "name": provider.name() }))
    }

    fn has(&self, queue: &str) -> bool {
        match self {
            Self::Queue(name) => name == queue,
            Self::Provider(provider) => QueueName::parse(queue)
                .domain
                .is_some_and(|d| Provider::of_domain(&d).key() == provider.key()),
        }
    }
}

/// A queue with waiting mail that the source names.
struct Candidate {
    queue: String,
    /// Node and its messages.
    nodes: Vec<(String, i64)>,
    why_not: Option<String>,
}

impl Candidate {
    fn messages(&self) -> i64 {
        self.nodes.iter().map(|n| n.1).sum()
    }

    fn shown(&self) -> Value {
        json!({
            "queue": self.queue,
            "group": group_of(&self.queue),
            "messages": self.messages(),
            "movable": self.why_not.is_none(),
            "why_not": self.why_not,
        })
    }
}

async fn candidates(svc: &Services, source: &Source) -> Result<Vec<Candidate>, DomainError> {
    let all = svc
        .queues
        .list(&QueueFilter::default(), ALL_QUEUES, 0)
        .await?;
    let mut on_node: HashMap<&str, Vec<&str>> = HashMap::new();
    for row in &all.rows {
        for node in row.nodes.iter().filter(|n| n.messages > 0) {
            on_node.entry(&node.node_id).or_default().push(&row.name);
        }
    }
    let candidate = |row: &iris_core::queue::QueueRow| {
        let nodes: Vec<_> = row.nodes.iter().filter(|n| n.messages > 0).collect();
        let why_not = nodes.iter().find_map(|n| {
            let others = on_node
                .get(n.node_id.as_str())
                .into_iter()
                .flatten()
                .copied();
            why_not_movable(&row.name, others)
        });
        Candidate {
            queue: row.name.clone(),
            nodes: nodes
                .iter()
                .map(|n| (n.node_id.clone(), n.messages))
                .collect(),
            why_not,
        }
    };
    let waiting = |row: &&iris_core::queue::QueueRow| row.messages > 0 && source.has(&row.name);
    Ok(all.rows.iter().filter(waiting).map(candidate).collect())
}

/// What Iris knows of groups and VMTAs, to judge a target.
struct Known {
    targets: Targets,
    /// Where mail without a group goes.
    default_route: Option<String>,
}

impl Known {
    async fn load(svc: &Services) -> Result<Self, DomainError> {
        // The applied configuration: a move is refused while the saved one differs.
        let snapshot = svc.policy.active_snapshot().await?.unwrap_or_default();
        let names = |list: &Value| {
            let list = list.as_array().into_iter().flatten();
            list.filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let rules = snapshot["routing_rules"].as_array().into_iter().flatten();
        let sent_to = rules
            .filter(|r| r["enabled"] == true)
            .map(|r| r["egress_pool"].clone());
        let default_route = snapshot["global"]["default_route"].clone();
        let routed: Vec<Value> = sent_to.chain([default_route.clone()]).collect();
        let default_route = default_route.as_str().filter(|d| !d.is_empty());
        Ok(Self {
            default_route: default_route.map(str::to_string),
            targets: Targets {
                groups: svc.outbound.list_vmta_groups().await?,
                vmtas: svc.outbound.list_vmtas().await?,
                pinned: names(&snapshot["global"]["pinned_pools"]),
                routed: names(&Value::Array(routed)),
            },
        })
    }

    fn why_not(&self, target: &str, current: Option<&str>) -> Option<String> {
        why_not_target(target, current, &self.targets)
    }

    fn shown(&self, current: Option<&str>) -> Vec<Value> {
        let target = |name: &str, kind: &str| {
            let why_not = self.why_not(name, current);
            json!({ "name": name, "kind": kind, "usable": why_not.is_none(), "why_not": why_not })
        };
        let groups = self.targets.groups.iter().map(|g| target(&g.name, "group"));
        let taken = |name: &str| self.targets.groups.iter().any(|g| g.name == name);
        let vmtas = self.targets.vmtas.iter().filter(|v| !taken(&v.name));
        groups
            .chain(vmtas.map(|v| target(&v.name, "vmta")))
            .collect()
    }
}

impl Known {
    /// The group all of them use, if it is one. Mail without a group uses the default route.
    fn common_group(&self, candidates: &[Candidate]) -> Option<String> {
        let group = |c: &Candidate| group_of(&c.queue).or_else(|| self.default_route.clone());
        let mut groups = candidates.iter().map(group);
        let first = groups.next()??;
        groups
            .all(|g| g.as_deref() == Some(first.as_str()))
            .then_some(first)
    }
}

/// Why nothing can be moved now, whatever the target.
async fn not_now(svc: &Services) -> Result<Option<String>, ApiError> {
    if svc.policy.status(svc.cluster_enabled).await?.drift {
        return Ok(Some(
            "the saved configuration is not applied yet: apply it first, so that KumoMTA \
             knows the groups as Iris does"
                .into(),
        ));
    }
    let nodes = super::kumo_config::cluster_nodes(svc).await?;
    let behind = super::kumo_config::behind(svc, &nodes).await?;
    Ok((!behind.is_empty()).then(|| {
        format!(
            "these nodes do not use the applied configuration yet: {}",
            behind.join(", ")
        )
    }))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct MoveSource {
    /// The queue, as the Queues page names it.
    pub queue: Option<String>,
    /// Instead of a queue: all queues of this provider's domains.
    pub provider: Option<String>,
}

#[utoipa::path(get, path = "/api/v1/queues/move/options", params(MoveSource), responses(
    (status = 200, description = "`queues`: the queues with waiting mail that would be moved, \
        with `movable` and `why_not`. `targets`: every group and VMTA with `usable` and \
        `why_not`. `blocked`: why nothing can be moved now, or null. `provider`: the provider \
        of the queue's domain, if all its queues can be asked for"),
    (status = 400, description = "Neither or both of `queue` and `provider`"),
    (status = 403, description = "`queue:control` is missing"),
))]
pub async fn options(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<MoveSource>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueControl)?;
    let source = Source::parse(q.queue.as_deref(), q.provider.as_deref())?;
    let svc = s.services()?;
    let found = candidates(svc, &source).await?;
    let known = Known::load(svc).await?;
    let current = known.common_group(&found);
    let movable = found.iter().filter(|c| c.why_not.is_none());
    Ok(Json(json!({ "data": {
        "source": source.label(),
        "provider": source.provider(),
        "group": current,
        "queues": found.iter().map(Candidate::shown).collect::<Vec<_>>(),
        "messages": movable.map(Candidate::messages).sum::<i64>(),
        "targets": known.shown(current.as_deref()),
        "blocked": not_now(svc).await?,
    } })))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct MoveRequest {
    /// The queue whose waiting mail is moved.
    pub queue: Option<String>,
    /// Instead of a queue: the key of a provider, for the queues of all its domains.
    pub provider: Option<String>,
    /// A VMTA group or VMTA.
    pub target: String,
    /// Kept with the move and noted with each message. At most 200 characters.
    pub reason: Option<String>,
}

/// What is checked before anything is sent to a node.
struct Plan {
    source: String,
    target: String,
    reason: String,
    queues: Vec<Candidate>,
}

async fn plan(svc: &Services, b: MoveRequest) -> Result<Plan, ApiError> {
    let source = Source::parse(b.queue.as_deref(), b.provider.as_deref())?;
    let target = checked(&b.target, "target", MAX_TARGET_CHARS)?;
    let reason = checked(&b.reason.unwrap_or_default(), "reason", MAX_REASON_CHARS)?;
    let found = candidates(svc, &source).await?;
    if found.is_empty() {
        return Err(DomainError::conflict("no mail is waiting there").into());
    }
    let known = Known::load(svc).await?;
    if let Some(why) = known.why_not(&target, known.common_group(&found).as_deref()) {
        return Err(DomainError::validation(format!("target {target}: {why}")).into());
    }
    let single = matches!(source, Source::Queue(_));
    if let Some(why) = found
        .first()
        .filter(|_| single)
        .and_then(|c| c.why_not.clone())
    {
        return Err(DomainError::validation(why).into());
    }
    // Of a provider, what cannot be moved or is there already stays.
    let there = |c: &Candidate| group_of(&c.queue).as_deref() == Some(target.as_str());
    let queues: Vec<_> = found
        .into_iter()
        .filter(|c| c.why_not.is_none() && !there(c))
        .collect();
    if queues.is_empty() {
        return Err(DomainError::validation("none of these queues can be moved").into());
    }
    if queues.len() > MAX_QUEUES {
        return Err(DomainError::validation("too many queues for one move").into());
    }
    if let Some(why) = not_now(svc).await? {
        return Err(DomainError::conflict(why).into());
    }
    Ok(Plan {
        source: source.label(),
        target,
        reason,
        queues,
    })
}

/// Keeps the move, then tells every node that has such mail. What was told is kept also
/// if telling the next node fails.
async fn begin(svc: &Services, plan: &Plan, by: &str) -> Result<QueueMove, DomainError> {
    let mut mv = QueueMove {
        id: Uuid::new_v4(),
        source: plan.source.clone(),
        target: plan.target.clone(),
        reason: plan.reason.clone(),
        created_by: by.to_string(),
        created_at: Utc::now(),
        state: "running".into(),
        parts: Vec::new(),
        finished_at: None,
    };
    let names: Vec<String> = plan.queues.iter().map(|c| c.queue.clone()).collect();
    svc.queue_moves.create(&mv, &names).await?;
    let told = tell(svc, plan, by, &mut mv.parts).await;
    svc.queue_moves.save(&mv).await?;
    told.map(|()| mv)
}

async fn tell(
    svc: &Services,
    plan: &Plan,
    by: &str,
    parts: &mut Vec<MovePart>,
) -> Result<(), DomainError> {
    for candidate in &plan.queues {
        let order = MoveOrder {
            id: Uuid::new_v4(),
            queue: candidate.queue.clone(),
            target: plan.target.clone(),
            reason: plan.reason.clone(),
        };
        for (node, _) in &candidate.nodes {
            let to = std::slice::from_ref(node);
            let kind = QueueCommandKind::Move;
            let sent = svc.queues.send(to, kind, &order.encode(), by).await?;
            let command = sent.first().copied();
            parts.push(MovePart {
                id: order.id,
                command: command.ok_or_else(|| DomainError::internal("no command"))?,
                queue: order.queue.clone(),
                node: node.clone(),
                found: 0,
                arrived: None,
                state: "running".into(),
                result: String::new(),
            });
        }
    }
    Ok(())
}

/// A part as its node's command stands now. What arrived is not known here.
fn part_now(part: &MovePart, command: Option<&MoveCommand>) -> MovePart {
    let text = command.and_then(|c| c.result.clone()).unwrap_or_default();
    // A node whose request failed says what it had found: that mail can have moved.
    let found = NodeCount::decode(&text).map_or(0, |c| c.found);
    let (state, result) = match command.map(|c| (c.state.as_str(), c.age_secs)) {
        Some(("done", _)) if NodeCount::decode(&text).is_some() => ("done", String::new()),
        Some(("done" | "failed", _)) => ("failed", text),
        Some(("pending" | "running", age)) if age < NODE_GIVEN_UP_SECS => ("running", text),
        _ => (
            "expired",
            "the node did not answer; it is not known whether mail moved there".to_string(),
        ),
    };
    MovePart {
        found,
        arrived: None,
        state: state.into(),
        result,
        ..part.clone()
    }
}

/// Brings a move up to date with its nodes and with the arrivals, and keeps it.
async fn settle(svc: &Services, mv: QueueMove) -> Result<QueueMove, DomainError> {
    let commands: Vec<Uuid> = mv.parts.iter().map(|p| p.command).collect();
    let commands = svc.queue_moves.commands(&commands).await?;
    let command = |p: &MovePart| commands.iter().find(|c| c.id == p.command);
    let mut parts: Vec<MovePart> = mv.parts.iter().map(|p| part_now(p, command(p))).collect();
    let orders: Vec<Uuid> = mv.parts.iter().map(|p| p.id).collect();
    let since = mv.created_at - chrono::Duration::minutes(1);
    // KumoMTA's log does not name the node as Iris does, so the arrivals of a queue are
    // shared out among its nodes; the sum per queue is what counts.
    let mut to_share: HashMap<Uuid, i64> = HashMap::new();
    for (order, messages) in svc.queue_moves.arrived(&orders, since).await? {
        *to_share.entry(order).or_default() += messages;
    }
    let last_of = |id: Uuid| {
        parts
            .iter()
            .rposition(|p| p.id == id && p.state != "running")
    };
    let last: Vec<Option<usize>> = parts.iter().map(|p| last_of(p.id)).collect();
    for (i, part) in parts.iter_mut().enumerate() {
        if part.state == "running" {
            continue;
        }
        let rest = to_share.entry(part.id).or_default();
        // The last node of a queue gets what is over: mail that came in the meantime.
        let share = if last[i] == Some(i) {
            *rest
        } else {
            (*rest).min(part.found)
        };
        *rest -= share;
        part.arrived = Some(share);
    }
    let state = state_of(&parts);
    let finished_at = (state != "running").then(|| mv.finished_at.unwrap_or_else(Utc::now));
    let settled = QueueMove {
        state: state.into(),
        parts,
        finished_at,
        ..mv.clone()
    };
    if settled != mv {
        svc.queue_moves.save(&settled).await?;
    }
    Ok(settled)
}

/// Found, arrived, and found but not seen arriving. Per queue, because the arrivals of a
/// queue are shared out among its nodes.
fn totals<'a>(parts: impl Iterator<Item = &'a MovePart>) -> (i64, i64, i64) {
    let (found, arrived) = parts.fold((0, 0), |(found, arrived), p| {
        (found + p.found, arrived + p.arrived.unwrap_or(0))
    });
    (found, arrived, (found - arrived).max(0))
}

fn queue_names(mv: &QueueMove) -> Vec<&str> {
    let mut names: Vec<&str> = mv.parts.iter().map(|p| p.queue.as_str()).collect();
    names.dedup();
    names
}

fn of_queue<'a>(mv: &'a QueueMove, name: &'a str) -> impl Iterator<Item = &'a MovePart> {
    mv.parts.iter().filter(move |p| p.queue == name)
}

fn unaccounted(mv: &QueueMove) -> i64 {
    let names = queue_names(mv);
    names.iter().map(|name| totals(of_queue(mv, name)).2).sum()
}

fn summary(mv: &QueueMove) -> String {
    let (found, arrived, _) = totals(mv.parts.iter());
    let missing = unaccounted(mv);
    let silent = mv.parts.iter().filter(|p| p.state != "done").count();
    let mut text = match mv.state.as_str() {
        "running" => "the nodes are still moving; the list of moves shows the result".into(),
        "failed" => "nothing was moved".to_string(),
        _ => format!("{arrived} of {found} messages arrived in {}", mv.target),
    };
    if missing > 0 && mv.state != "running" {
        text += &format!(
            "; {missing} were not seen in the new queue. A large queue needs time, and the \
             list of moves counts on. They may also have been delivered at that moment, see \
             Mail Logs. If they stay missing, look for \"failed to resolve queue\" in \
             KumoMTA's log on the nodes that had this mail"
        );
    }
    if silent > 0 && mv.state != "running" {
        text += &format!("; {silent} node answers are missing or failed");
    }
    text
}

fn shown(mv: &QueueMove) -> Value {
    let (found, arrived, _) = totals(mv.parts.iter());
    let queue = |name: &&str| {
        let (found, arrived, unaccounted) = totals(of_queue(mv, name));
        let node = |p: &MovePart| json!({ "node": p.node, "state": p.state, "result": p.result, "found": p.found });
        json!({
            "queue": name, "found": found, "arrived": arrived, "unaccounted": unaccounted,
            "nodes": of_queue(mv, name).map(node).collect::<Vec<_>>(),
        })
    };
    json!({
        "id": mv.id, "source": mv.source, "target": mv.target, "reason": mv.reason,
        "created_by": mv.created_by, "created_at": mv.created_at,
        "finished_at": mv.finished_at, "state": mv.state, "summary": summary(mv),
        "found": found, "arrived": arrived, "unaccounted": unaccounted(mv),
        "queues": queue_names(mv).iter().map(queue).collect::<Vec<_>>(),
    })
}

/// Waits for the nodes, and for arrivals as long as KumoMTA's log keeps bringing them.
async fn carry_out(svc: &Services, plan: &Plan, by: &str) -> Result<QueueMove, DomainError> {
    let mut mv = begin(svc, plan, by).await?;
    let end = Instant::now() + WAIT;
    let mut quiet_since = Instant::now();
    let mut seen = 0;
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        mv = settle(svc, mv).await?;
        let now = Instant::now();
        let arrived = totals(mv.parts.iter()).1;
        if arrived != seen || mv.state == "running" {
            (seen, quiet_since) = (arrived, now);
        }
        let waiting = match mv.state.as_str() {
            "running" => true,
            "incomplete" => now < quiet_since + QUIET,
            _ => false,
        };
        if !waiting || now >= end {
            return Ok(mv);
        }
    }
}

async fn audit(svc: &Services, u: &AuthUser, action: &str, plan: &Plan, detail: Value) {
    let success = detail["move"]["state"] == "done";
    let target = ("queue", plan.source.clone());
    record_action(svc, u, action, target, success, detail).await;
}

/// Looks at a move that did not end well until it does or the time is over, and audits
/// how it ended if that differs from what the request answered.
async fn follow(svc: Services, u: AuthUser, plan: Plan, mut mv: QueueMove) {
    let answered = mv.state.clone();
    for _ in 0..FOLLOW_TIMES {
        if mv.state == "done" || mv.state == "failed" {
            break;
        }
        tokio::time::sleep(FOLLOW_EVERY).await;
        match settle(&svc, mv.clone()).await {
            Ok(now) => mv = now,
            Err(e) => tracing::warn!(error = %e, id = %mv.id, "a move could not be looked at"),
        }
    }
    if mv.state != answered {
        let detail = json!({ "target": plan.target, "move": shown(&mv) });
        audit(&svc, &u, "queue.move_result", &plan, detail).await;
    }
    if mv.state != "done" {
        tracing::warn!(id = %mv.id, source = mv.source, state = mv.state, "{}", summary(&mv));
    }
}

async fn run_recorded(svc: Services, u: AuthUser, plan: Plan) -> Result<Value, DomainError> {
    let result = carry_out(&svc, &plan, &u.0.email).await;
    let detail = json!({
        "target": plan.target,
        "reason": plan.reason,
        "move": result.as_ref().ok().map(shown),
        "error": result.as_ref().err().map(ToString::to_string),
    });
    audit(&svc, &u, "queue.move", &plan, detail).await;
    let mv = result?;
    let answer = shown(&mv);
    if mv.state == "running" || mv.state == "incomplete" {
        tokio::spawn(follow(svc, u, plan, mv));
    }
    Ok(answer)
}

#[utoipa::path(post, path = "/api/v1/queues/move", request_body = MoveRequest, responses(
    (status = 200, description = "The move. `state`: `done`, `incomplete` (a node did not \
        answer, or messages left the old queue and were not seen in the new one), `failed` \
        (nothing was moved) or `running` (the nodes need longer; see the list of moves). \
        `queues` has, per queue, `found`, `arrived` and `unaccounted`, and what each node found"),
    (status = 400, description = "Unknown or unusable target, a queue that cannot be moved, \
        or neither or both of `queue` and `provider`"),
    (status = 403, description = "`queue:control` is missing"),
    (status = 409, description = "No mail is waiting there, the saved configuration is not \
        applied on every node, or a move of one of these queues is running"),
))]
pub async fn start(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<MoveRequest>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueControl)?;
    let svc = s.services()?;
    let plan = plan(svc, b).await?;
    // A client that stops waiting must not keep the move out of the audit log.
    let svc = svc.clone();
    let running = crate::key_audit::spawn(run_recorded(svc, u, plan));
    let data = running
        .await
        .map_err(|e| DomainError::internal(format!("queue move: {e}")))??;
    Ok(Json(json!({ "data": data })))
}

#[utoipa::path(get, path = "/api/v1/queues/moves", responses(
    (status = 200, description = "The moves of the last 24 hours and older ones that are not \
        done, newest first"),
    (status = 403, description = "`queue:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::QueueRead)?;
    let svc = s.services()?;
    let mut moves = Vec::new();
    for mv in svc.queue_moves.recent().await? {
        let age = (Utc::now() - mv.created_at).num_seconds();
        let open = mv.state == "running" || mv.state == "incomplete" && age < RECOUNT_SECS;
        moves.push(if open { settle(svc, mv).await? } else { mv });
    }
    Ok(Json(
        json!({ "data": moves.iter().map(shown).collect::<Vec<_>>() }),
    ))
}
