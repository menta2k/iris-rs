//! Queues of all nodes (spec 014).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::error::DomainResult;

/// Older numbers of a node are marked.
pub const STALE_AFTER_SECS: i64 = 60;
/// A command that no node took by then must not happen any more.
pub const COMMAND_TTL_SECS: i64 = 60;

/// The parts of a scheduled queue's name: `campaign:tenant@domain!routing_domain`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueueName {
    pub campaign: Option<String>,
    pub tenant: Option<String>,
    pub domain: Option<String>,
    pub routing_domain: Option<String>,
}

impl QueueName {
    #[must_use]
    pub fn parse(name: &str) -> Self {
        let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
        let Some((left, right)) = name.split_once('@') else {
            return Self {
                domain: some(name),
                ..Self::default()
            };
        };
        let (campaign, tenant) = match left.split_once(':') {
            Some((campaign, tenant)) => (some(campaign), some(tenant)),
            None => (None, some(left)),
        };
        let (domain, routing_domain) = match right.split_once('!') {
            Some((domain, routing)) => (some(domain), some(routing)),
            None => (some(right), None),
        };
        Self {
            campaign,
            tenant,
            domain,
            routing_domain,
        }
    }

    /// Whether it names nothing, which KumoMTA would take for every queue.
    #[must_use]
    pub fn is_broad(&self) -> bool {
        self.campaign.is_none() && self.tenant.is_none() && self.domain.is_none()
    }
}

/// A queue as one node reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeQueue {
    pub queue: String,
    pub messages: i64,
    /// Of the messages looked at; there can be older ones.
    pub oldest_at: Option<DateTime<Utc>>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// By Iris or by anybody else.
    pub suspended: bool,
}

/// What an operator wants to be suspended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WantedSuspension {
    pub id: Uuid,
    pub queue: String,
    /// `None`: until resumed.
    pub until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSuspension {
    pub queue: String,
    /// `None`: all nodes.
    pub node_id: Option<String>,
    pub until: Option<DateTime<Utc>>,
    pub reason: String,
    pub created_by: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueCommandKind {
    Suspend,
    Resume,
    Bounce,
    Retry,
    /// Moves waiting mail to another group (spec 052).
    Move,
}

impl QueueCommandKind {
    const ALL: [Self; 5] = [
        Self::Suspend,
        Self::Resume,
        Self::Bounce,
        Self::Retry,
        Self::Move,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suspend => "suspend_queue",
            Self::Resume => "resume_queue",
            Self::Bounce => "bounce_queue",
            Self::Retry => "retry_queue",
            Self::Move => "move_queue",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == text)
    }
}

/// One-time work for one node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueCommand {
    pub id: Uuid,
    pub kind: QueueCommandKind,
    pub queue: String,
    /// Only for [`QueueCommandKind::Move`].
    pub order: Option<crate::queue_move::MoveOrder>,
}

/// How far a command is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandResult {
    pub node_id: String,
    /// `pending`, `running`, `done`, `failed` or `expired`.
    pub state: String,
    pub result: Option<String>,
}

/// When a node reported last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueNode {
    pub node_id: String,
    pub seen_at: Option<DateTime<Utc>>,
    pub stale: bool,
    pub error: Option<String>,
    /// All messages in its KumoMTA, also those that are being sent right now.
    pub messages: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct QueueFilter {
    pub node_id: Option<String>,
    /// A part of the queue's name.
    pub search: Option<String>,
}

/// A queue over all nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueRow {
    pub name: String,
    pub messages: i64,
    /// `active`, `suspended`, or `partly_suspended` if only on some nodes.
    pub status: String,
    /// `None` if it is not known how many there were an hour ago.
    pub growth_1h: Option<i64>,
    pub oldest_at: Option<DateTime<Utc>>,
    pub next_attempt_at: Option<DateTime<Utc>>,
    /// Suspended by an operator in Iris.
    pub suspension: Option<SuspensionInfo>,
    /// All nodes that have it, whatever the filter.
    pub nodes: Vec<QueueOnNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SuspensionInfo {
    /// `None`: until resumed.
    pub until: Option<DateTime<Utc>>,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueOnNode {
    pub node_id: String,
    pub messages: i64,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueList {
    /// Largest first.
    pub rows: Vec<QueueRow>,
    /// All that match, and their messages.
    pub total: i64,
    pub messages: i64,
}

/// A frequent answer of the servers a queue sends to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueueError {
    pub response: String,
    pub count: i64,
    pub last_at: DateTime<Utc>,
}

/// Used by the worker of each node.
#[async_trait]
pub trait NodeQueueRepository: Send + Sync {
    /// Replaces what the node reported before. `messages`: all, also those that are being
    /// sent right now; `None` if KumoMTA does not tell.
    async fn report(
        &self,
        node_id: &str,
        queues: &[NodeQueue],
        messages: Option<i64>,
    ) -> DomainResult<()>;
    /// KumoMTA could not be asked; the last numbers stay.
    async fn report_error(&self, node_id: &str, error: &str) -> DomainResult<()>;
    /// What should be suspended on the node now, at most one per queue.
    async fn wanted(&self, node_id: &str) -> DomainResult<Vec<WantedSuspension>>;
    /// The next command for the node. It is given out only once.
    async fn claim(&self, node_id: &str) -> DomainResult<Option<QueueCommand>>;
    async fn finish(&self, id: Uuid, done: bool, result: &str) -> DomainResult<()>;
}

/// Used by the API.
#[async_trait]
pub trait QueueRepository: Send + Sync {
    async fn nodes(&self) -> DomainResult<Vec<QueueNode>>;
    async fn list(&self, filter: &QueueFilter, limit: i64, offset: i64) -> DomainResult<QueueList>;
    async fn suspend(&self, suspension: NewSuspension) -> DomainResult<()>;
    /// On one node, a suspension of all nodes stays on the others. Returns whether there
    /// was one that Iris made.
    async fn resume(&self, queue: &str, node: Option<&str>) -> DomainResult<bool>;
    /// Removes a node that does not report any more. Returns whether it was removed.
    async fn forget_node(&self, node_id: &str) -> DomainResult<bool>;
    async fn send(
        &self,
        nodes: &[String],
        kind: QueueCommandKind,
        queue: &str,
        by: &str,
    ) -> DomainResult<Vec<Uuid>>;
    async fn results(&self, ids: &[Uuid]) -> DomainResult<Vec<CommandResult>>;
    /// Withdraws those that no node has taken.
    async fn expire(&self, ids: &[Uuid]) -> DomainResult<()>;
    /// The most frequent answers among the latest failed attempts of a day.
    async fn errors(&self, queue: &str) -> DomainResult<Vec<QueueError>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_up_to_four_parts() {
        let some = |s: &str| Some(s.to_string());
        let full = QueueName::parse("welcome:bulk@example.com!mx.example.com");
        assert_eq!(
            (full.campaign, full.tenant),
            (some("welcome"), some("bulk"))
        );
        assert_eq!(full.domain, some("example.com"));
        assert_eq!(full.routing_domain, some("mx.example.com"));
        let plain = QueueName::parse("example.com");
        assert_eq!((plain.tenant, plain.domain), (None, some("example.com")));
    }

    #[test]
    fn a_name_that_means_every_queue_is_broad() {
        for name in ["", "@", ":@", "@!mx.example.com"] {
            assert!(QueueName::parse(name).is_broad(), "{name}");
        }
        assert!(!QueueName::parse("bulk@").is_broad());
    }

    #[test]
    fn kinds_have_names() {
        for kind in QueueCommandKind::ALL {
            assert_eq!(QueueCommandKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(QueueCommandKind::parse("drop"), None);
    }
}
