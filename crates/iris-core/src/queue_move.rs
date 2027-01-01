//! Moving waiting mail to another group (spec 052).
//!
//! KumoMTA moves the messages of the queues that match the parts of a name, and puts them
//! where their new group says. It does not check that it can use that group: messages for
//! a group it cannot use leave the queues and stay on disk until a restart. So Iris checks
//! before, and counts after.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entity::{Vmta, VmtaGroup};
use crate::queue::QueueName;
use crate::{DomainError, DomainResult};

pub const MAX_TARGET_CHARS: usize = 255;
pub const MAX_REASON_CHARS: usize = 200;
/// Starts the reason that KumoMTA notes with each moved message.
const MARK: &str = "iris-move:";
/// Queue of bounce handling.
const BOUNCES: &str = "iris_dsn_catcher";
/// A group that pins messages to its addresses names its queues `<group>-pin-<source>`.
const PIN: &str = "-pin-";

/// What a node is asked to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveOrder {
    pub id: Uuid,
    pub queue: String,
    pub target: String,
    #[serde(default)]
    pub reason: String,
}

impl MoveOrder {
    #[must_use]
    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// # Errors
    /// An internal error if the stored order cannot be read.
    pub fn decode(text: &str) -> DomainResult<Self> {
        serde_json::from_str(text).map_err(|e| DomainError::internal(format!("move order: {e}")))
    }

    /// What KumoMTA notes with each message: the move, the group before and after.
    #[must_use]
    pub fn note(&self) -> String {
        let from = group_of(&self.queue).unwrap_or_else(|| "no group".into());
        let reason = self.reason.trim();
        let sep = if reason.is_empty() { "" } else { ": " };
        format!(
            "{MARK}{} from {from} to {}{sep}{reason}",
            self.id, self.target
        )
    }
}

/// The order a note of KumoMTA belongs to. KumoMTA puts its own words before the note.
#[must_use]
pub fn move_of(note: &str) -> Option<Uuid> {
    let (_, rest) = note.split_once(MARK)?;
    rest.get(..36)?.parse().ok()
}

/// The group a queue sends through, without the address it is pinned to.
#[must_use]
pub fn group_of(queue: &str) -> Option<String> {
    let tenant = QueueName::parse(queue).tenant?;
    let group = tenant.split_once(PIN).map_or(tenant.as_str(), |(g, _)| g);
    Some(group.to_string())
}

/// Whether a request for `queue` would also take the mail of `other`: KumoMTA selects by
/// the parts of the name, and a part that is not given matches anything.
fn selects(queue: &QueueName, other: &str) -> bool {
    let other = QueueName::parse(other);
    let fits = |mine: &Option<String>, theirs: &Option<String>| mine.is_none() || mine == theirs;
    fits(&queue.campaign, &other.campaign)
        && fits(&queue.tenant, &other.tenant)
        && fits(&queue.domain, &other.domain)
        && fits(&queue.routing_domain, &other.routing_domain)
}

/// Why the mail of a queue cannot be moved. `others`: the queues with mail of the same node.
#[must_use]
pub fn why_not_movable<'a>(
    queue: &str,
    others: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    let name = QueueName::parse(queue);
    let Some(domain) = name.domain.clone() else {
        return Some("the queue has no domain".into());
    };
    if crate::lmtp::is_route_queue(queue) {
        return Some("mail of an inbound route is not moved".into());
    }
    if domain == BOUNCES {
        return Some("bounces that Iris evaluates are not moved".into());
    }
    let taken_along = |other: &&str| *other != queue && selects(&name, other);
    others.into_iter().find(taken_along).map(|other| {
        format!(
            "KumoMTA would move the mail of {other} with it, because its name has the same \
             parts; move or empty that queue first"
        )
    })
}

/// What Iris knows of the targets that KumoMTA has.
#[derive(Debug, Clone, Default)]
pub struct Targets {
    pub groups: Vec<VmtaGroup>,
    pub vmtas: Vec<Vmta>,
    /// Groups that pin each message to one of their addresses.
    pub pinned: Vec<String>,
    /// What routing rules and the default route send to. KumoMTA knows a single VMTA as a
    /// target only if it is among them.
    pub routed: Vec<String>,
}

/// Why mail cannot be moved to `target`. `current`: the group the mail uses now.
#[must_use]
pub fn why_not_target(target: &str, current: Option<&str>, known: &Targets) -> Option<String> {
    let Targets {
        groups,
        vmtas,
        pinned,
        routed,
    } = known;
    if target.is_empty() || target.chars().count() > MAX_TARGET_CHARS {
        return Some("name a group or a VMTA".into());
    }
    if current == Some(target) {
        return Some("the mail already uses it".into());
    }
    let bad_address = |v: &Vmta| !crate::vmta_address::is_single_ip(&v.ip_address);
    let vmta = |id: Uuid| vmtas.iter().find(|v| v.id == id);
    if let Some(group) = groups.iter().find(|g| g.name == target) {
        if !group.enabled {
            return Some("the group is disabled".into());
        }
        if pinned.iter().any(|p| p == target) {
            return Some("the group pins messages to its addresses; not supported yet".into());
        }
        let members: Vec<&Vmta> = group
            .members
            .iter()
            .filter_map(|m| vmta(m.vmta_id))
            .collect();
        if !members.iter().any(|v| v.enabled) {
            return Some("the group has no enabled VMTA".into());
        }
        return members
            .iter()
            .find(|v| v.enabled && bad_address(v))
            .map(|v| crate::vmta_address::problem(&v.name, &v.ip_address));
    }
    match vmtas.iter().find(|v| v.name == target) {
        None => Some("there is no group or VMTA with this name".into()),
        Some(v) if !v.enabled => Some("the VMTA is disabled".into()),
        Some(v) if bad_address(v) => Some(crate::vmta_address::problem(&v.name, &v.ip_address)),
        Some(_) if !routed.iter().any(|r| r == target) => Some(
            "KumoMTA knows a single VMTA as a target only when a routing rule or the default \
             route sends to it; choose a group"
                .into(),
        ),
        Some(_) => None,
    }
}

/// What one node found in the source queue before it asked KumoMTA to move it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NodeCount {
    pub found: i64,
}

impl NodeCount {
    /// As the result of the node's command. Also the start of its error if the request to
    /// KumoMTA failed, because mail can have moved all the same.
    #[must_use]
    pub fn encode(self) -> String {
        format!("found={}", self.found)
    }

    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let word = text
            .split_whitespace()
            .find_map(|w| w.strip_prefix("found="))?;
        let found = word.trim_end_matches([';', ',']).parse::<i64>().ok()?;
        (found >= 0).then_some(Self { found })
    }
}

/// What one node did with one queue of a move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovePart {
    /// Of the order for this queue; KumoMTA notes it with each message.
    pub id: Uuid,
    /// The node's command.
    pub command: Uuid,
    pub queue: String,
    pub node: String,
    /// Waiting when the node asked KumoMTA. New mail for the old group is not among them.
    pub found: i64,
    /// `None` until it is counted. KumoMTA's log does not name the node as Iris does, so
    /// this is the node's share of what arrived from its queue.
    pub arrived: Option<i64>,
    /// `running`, `done`, `failed`, or `expired` if the node did not answer.
    pub state: String,
    #[serde(default)]
    pub result: String,
}

impl MovePart {
    /// Messages that were found and not seen arriving in the new queue.
    #[must_use]
    pub fn unaccounted(&self) -> i64 {
        (self.found - self.arrived.unwrap_or(0)).max(0)
    }
}

/// `running` while a node works, `failed` if no node found anything to move, `incomplete`
/// if a node failed or messages are not accounted for, else `done`.
#[must_use]
pub fn state_of(parts: &[MovePart]) -> &'static str {
    let is = |state: &'static str| move |p: &MovePart| p.state == state;
    if parts.iter().any(is("running")) {
        "running"
    } else if !parts.iter().any(|p| p.state == "done" || p.found > 0) {
        "failed"
    } else if parts
        .iter()
        .all(|p| p.state == "done" && p.unaccounted() == 0)
    {
        "done"
    } else {
        "incomplete"
    }
}

/// A move of waiting mail, as it is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueMove {
    pub id: Uuid,
    /// The queue, or `provider:<key>`.
    pub source: String,
    pub target: String,
    pub reason: String,
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    pub state: String,
    pub parts: Vec<MovePart>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// A node's command of a move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveCommand {
    pub id: Uuid,
    pub state: String,
    pub result: Option<String>,
    pub age_secs: i64,
}

#[async_trait]
pub trait QueueMoveRepository: Send + Sync {
    /// Keeps a move that begins, before any node is told.
    ///
    /// # Errors
    /// A conflict if a move of one of `queues` is running.
    async fn create(&self, mv: &QueueMove, queues: &[String]) -> DomainResult<()>;
    /// State, parts and end.
    async fn save(&self, mv: &QueueMove) -> DomainResult<()>;
    async fn commands(&self, ids: &[Uuid]) -> DomainResult<Vec<MoveCommand>>;
    /// Messages that arrived in another queue since then, by order.
    async fn arrived(
        &self,
        orders: &[Uuid],
        since: DateTime<Utc>,
    ) -> DomainResult<Vec<(Uuid, i64)>>;
    /// Of the last day, and older ones that are not done. Newest first.
    async fn recent(&self) -> DomainResult<Vec<QueueMove>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vmta(name: &str, ip: &str, enabled: bool) -> Vmta {
        Vmta {
            id: Uuid::new_v4(),
            name: name.into(),
            ip_address: ip.into(),
            ehlo_domain: "mail.example.com".into(),
            tls_mode: "opportunistic".into(),
            egress_identity: None,
            proxy_server: None,
            owner_node: None,
            enabled,
        }
    }

    fn group(name: &str, enabled: bool, members: &[&Vmta]) -> VmtaGroup {
        VmtaGroup {
            id: Uuid::new_v4(),
            name: name.into(),
            enabled,
            members: members
                .iter()
                .map(|v| crate::entity::VmtaGroupMember {
                    vmta_id: v.id,
                    vmta_name: v.name.clone(),
                    weight: 1,
                })
                .collect(),
        }
    }

    #[test]
    fn an_order_is_stored_and_read_and_leaves_its_mark() {
        let order = MoveOrder {
            id: Uuid::new_v4(),
            queue: "cold@example.com".into(),
            target: "warm".into(),
            reason: " receiver defers the new addresses ".into(),
        };
        assert_eq!(MoveOrder::decode(&order.encode()).unwrap(), order);
        let note = order.note();
        assert!(
            note.ends_with("from cold to warm: receiver defers the new addresses"),
            "{note}"
        );
        assert_eq!(move_of(&note), Some(order.id));
        assert_eq!(move_of("retried in Iris"), None);
        assert_eq!(move_of("iris-move:short"), None);
        assert_eq!(
            move_of(&format!("Rebound from cold@x.test: {note}")),
            Some(order.id)
        );
        assert!(MoveOrder::decode("{").is_err());
    }

    #[test]
    fn the_group_follows_from_the_name() {
        assert_eq!(group_of("cold@example.com").as_deref(), Some("cold"));
        assert_eq!(group_of("cold-pin-a@example.com").as_deref(), Some("cold"));
        assert_eq!(
            group_of("news:cold@example.com!mx.test").as_deref(),
            Some("cold")
        );
        assert_eq!(group_of("example.com"), None);
    }

    #[test]
    fn routes_bounces_and_queues_that_take_others_along_are_not_movable() {
        let none: [&str; 0] = [];
        assert_eq!(why_not_movable("cold@example.com", none), None);
        assert_eq!(why_not_movable("example.com", ["cold@other.test"]), None);
        assert_eq!(
            why_not_movable("cold@x.test", ["cold@x.test", "warm@x.test"]),
            None
        );
        assert!(why_not_movable("iris_route_0", none).is_some());
        assert!(why_not_movable("cold@iris_route_3", none).is_some());
        assert!(why_not_movable("iris_dsn_catcher", none).is_some());
        assert!(why_not_movable("", none).is_some());
        // A part that the name lacks matches any.
        for (queue, other) in [
            ("example.com", "warm@example.com"),
            ("cold@x.test", "news:cold@x.test"),
            ("cold@x.test", "cold@x.test!mx.test"),
            ("news:cold@x.test", "news:cold@x.test!mx.test"),
        ] {
            let why = why_not_movable(queue, [queue, other]).unwrap_or_default();
            assert!(why.contains(other), "{queue}: {why}");
            assert_eq!(
                why_not_movable(other, [queue, other]),
                None,
                "{other} names more"
            );
        }
    }

    #[test]
    fn a_target_must_be_usable() {
        let (a, b, off, masked) = (
            vmta("a", "203.0.113.1", true),
            vmta("b", "203.0.113.2", true),
            vmta("off", "203.0.113.3", false),
            vmta("masked", "203.0.113.4/25", true),
        );
        let vmtas = [a.clone(), b.clone(), off.clone(), masked.clone()];
        let groups = [
            group("warm", true, &[&a, &b]),
            group("cold", true, &[&a]),
            group("closed", false, &[&a]),
            group("empty", true, &[&off]),
            group("broken", true, &[&a, &masked]),
            group("sticky", true, &[&a]),
        ];
        let known = Targets {
            groups: groups.to_vec(),
            vmtas: vmtas.to_vec(),
            pinned: vec!["sticky".into()],
            routed: vec!["b".into(), "cold".into()],
        };
        let why = |target: &str| why_not_target(target, Some("cold"), &known);
        assert_eq!(why("warm"), None);
        assert_eq!(why("b"), None, "a single VMTA that a rule sends to");
        for (target, text) in [
            ("cold", "already uses"),
            ("closed", "disabled"),
            ("empty", "no enabled VMTA"),
            ("broken", "VMTA masked"),
            ("masked", "not a single IP address"),
            ("sticky", "pins"),
            ("off", "disabled"),
            ("a", "only when a routing rule"),
            ("nothing", "no group or VMTA"),
            ("", "name a group"),
        ] {
            let found = why(target).unwrap_or_default();
            assert!(found.contains(text), "{target}: {found}");
        }
    }

    #[test]
    fn the_state_of_a_move_follows_from_its_parts() {
        let part = |state: &str, found, arrived| MovePart {
            id: Uuid::nil(),
            command: Uuid::nil(),
            queue: "cold@x.test".into(),
            node: "n1".into(),
            found,
            arrived,
            state: state.into(),
            result: String::new(),
        };
        assert_eq!(
            state_of(&[part("done", 3, Some(3)), part("done", 0, Some(0))]),
            "done"
        );
        assert_eq!(
            state_of(&[part("done", 3, Some(5))]),
            "done",
            "mail that came meanwhile"
        );
        assert_eq!(
            state_of(&[part("done", 3, None)]),
            "incomplete",
            "not counted yet"
        );
        assert_eq!(state_of(&[part("done", 3, Some(1))]), "incomplete");
        assert_eq!(part("done", 3, Some(1)).unaccounted(), 2);
        assert_eq!(part("done", 3, Some(5)).unaccounted(), 0);
        assert_eq!(
            state_of(&[part("done", 3, Some(3)), part("expired", 0, None)]),
            "incomplete"
        );
        assert_eq!(
            state_of(&[part("failed", 0, None), part("expired", 0, None)]),
            "failed"
        );
        // The request failed after the node had found mail: it can have moved.
        assert_eq!(state_of(&[part("failed", 4, Some(0))]), "incomplete");
        assert_eq!(
            state_of(&[part("done", 3, Some(3)), part("running", 0, None)]),
            "running"
        );
        assert_eq!(state_of(&[]), "failed");
    }

    #[test]
    fn a_node_reports_what_it_found() {
        let count = NodeCount { found: 108 };
        assert_eq!(NodeCount::decode(&count.encode()), Some(count));
        let failed = format!("{}; the request to KumoMTA failed", count.encode());
        assert_eq!(NodeCount::decode(&failed), Some(count));
        assert_eq!(
            NodeCount::decode("waiting messages are being retried"),
            None
        );
        assert_eq!(NodeCount::decode("found=-1"), None);
    }
}
