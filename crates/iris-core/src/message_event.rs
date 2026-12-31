//! What happened to a message, in order (spec 012). `mail_records` has one row per
//! message, its result. Everything else that happens to it is an event.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{DomainError, DomainResult};
use crate::investigation::{FactRow, Known};

/// Log records that do not end the life of a message in the queue.
pub const INTERMEDIATE_TYPES: [&str; 7] = [
    "Reception",
    "TransientFailure",
    "Delayed",
    "AdminRebind",
    "DeferredInjectionRebind",
    "XferOut",
    "XferIn",
];

/// The longest time range of a search.
pub const MAX_SEARCH_DAYS: i64 = 90;
/// Results of a search that can be paged through.
pub const MAX_SEARCH_RESULTS: u32 = 1_000;

/// Whether a record is the result of its message. Unknown types are, so that nothing
/// is lost if KumoMTA adds one.
#[must_use]
pub fn is_final(kind: &str) -> bool {
    !INTERMEDIATE_TYPES.contains(&kind)
}

/// Identifies one log record. All records of a message share its id, and several can
/// have the same second, so it is taken from the whole content.
#[must_use]
pub fn event_key(record: &Value) -> String {
    let mut text = String::new();
    canonical(record, &mut text);
    hex::encode(&Sha256::digest(text.as_bytes())[..16])
}

/// JSON with sorted keys.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort();
            out.push('{');
            for key in keys {
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push(':');
                canonical(&map[key], out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                canonical(item, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// When a message was received. KumoMTA's ids are UUIDs that contain the time.
#[must_use]
pub fn message_created_at(message_id: &str) -> Option<DateTime<Utc>> {
    let (secs, nanos) = Uuid::parse_str(message_id).ok()?.get_timestamp()?.to_unix();
    DateTime::from_timestamp(i64::try_from(secs).ok()?, nanos)
}

/// Finds messages. At least one of recipient, sender, id and the filters is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageQuery {
    pub recipient: Option<String>,
    pub sender: Option<String>,
    pub message_id: Option<String>,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub page: u32,
    pub page_size: u32,
    pub filters: crate::message_filter::MessageFilters,
}

impl MessageQuery {
    /// Refuse a search that would have to read everything.
    ///
    /// # Errors
    /// Says what is missing.
    pub fn checked(self) -> DomainResult<Self> {
        let trim = |v: Option<String>| {
            v.map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty() && !v.contains('\0'))
        };
        let query = Self {
            recipient: trim(self.recipient),
            sender: trim(self.sender),
            message_id: trim(self.message_id),
            page: self.page.max(1),
            page_size: self.page_size.clamp(1, 200),
            filters: self.filters.checked()?,
            ..self
        };
        let named =
            query.recipient.is_some() || query.sender.is_some() || query.message_id.is_some();
        if !named && query.filters.is_empty() {
            return Err(DomainError::validation(
                "enter a recipient, a sender, a message id or a filter",
            ));
        }
        if query.from >= query.to {
            return Err(DomainError::validation("`from` must be before `to`"));
        }
        if query.to - query.from > Duration::days(MAX_SEARCH_DAYS) {
            return Err(DomainError::validation(format!(
                "the time range can be at most {MAX_SEARCH_DAYS} days"
            )));
        }
        if u64::from(query.page) * u64::from(query.page_size) > u64::from(MAX_SEARCH_RESULTS) {
            return Err(DomainError::validation(format!(
                "only the first {MAX_SEARCH_RESULTS} results can be shown; narrow the search"
            )));
        }
        Ok(query)
    }
}

/// What the filters with a choice offer (spec 041).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FilterValues {
    pub vmtas: Vec<String>,
    pub groups: Vec<String>,
    pub providers: Vec<String>,
    pub nodes: Vec<String>,
    pub config_versions: Vec<i64>,
    /// Since when an applied configuration notes the facts. `None`: never yet.
    pub facts_since: Option<DateTime<Utc>>,
}

/// Shown for a message without a result.
pub const STATUS_QUEUED: &str = "Queued";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageSummary {
    pub message_id: String,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub domain: Option<String>,
    /// The type of its result, or [`STATUS_QUEUED`].
    pub status: String,
    pub last_event_at: DateTime<Utc>,
    /// Delivery attempts so far. `None` if that was not recorded.
    pub attempts: Option<i32>,
    /// The latest answer of a server.
    pub response: Option<String>,
    pub egress_source: Option<String>,
    /// Empty: no routing rule matched. `None`: not known.
    pub routing_rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub items: Vec<MessageSummary>,
    pub has_more: bool,
    /// So much matched that only the newest was looked at.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Reception,
    /// A failed attempt; another one follows.
    Attempt,
    Result,
    /// A bounce message that arrived later.
    BounceMessage,
    Complaint,
    Other,
}

impl EntryKind {
    #[must_use]
    pub fn of(record_type: &str) -> Self {
        match record_type {
            "Reception" | "XferIn" => Self::Reception,
            "TransientFailure" => Self::Attempt,
            "OOB" => Self::BounceMessage,
            "Feedback" => Self::Complaint,
            t if is_final(t) => Self::Result,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageEntry {
    pub at: DateTime<Utc>,
    pub kind: EntryKind,
    #[serde(rename = "type")]
    pub record_type: String,
    /// The number of the attempt, starting with 1.
    pub attempt: Option<i32>,
    pub response: Option<String>,
    pub egress_source: Option<String>,
    pub peer: Option<String>,
    pub node: Option<String>,
    /// Name of the cause of a failure (spec 037).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MessageTimeline {
    pub message: MessageSummary,
    pub events: Vec<MessageEntry>,
}

/// Size of a stored event with its indexes, measured (spec 012 D8).
pub const BYTES_PER_EVENT: i64 = 800;

/// What recording receptions and retries needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StorageEstimate {
    pub messages_per_day: i64,
    pub bytes_per_event: i64,
    /// One event per message: its reception.
    pub bytes_per_day_min: i64,
    /// Three events per message: a reception and two failed attempts.
    pub bytes_per_day_max: i64,
    /// `None` if they are never deleted.
    pub retention_days: Option<i32>,
    pub current_bytes: i64,
}

impl StorageEstimate {
    #[must_use]
    pub fn new(messages_per_day: i64, retention_days: Option<i32>, current_bytes: i64) -> Self {
        let min = messages_per_day.saturating_mul(BYTES_PER_EVENT);
        Self {
            messages_per_day,
            bytes_per_event: BYTES_PER_EVENT,
            bytes_per_day_min: min,
            bytes_per_day_max: min.saturating_mul(3),
            retention_days,
            current_bytes,
        }
    }
}

#[async_trait]
pub trait MessageRepository: Send + Sync {
    async fn search(&self, query: &MessageQuery) -> DomainResult<MessagePage>;
    /// `None` if nothing is known about the message.
    async fn timeline(&self, message_id: &str) -> DomainResult<Option<MessageTimeline>>;
    async fn storage_estimate(&self) -> DomainResult<StorageEstimate>;
    /// Every row of a message with what was recorded about how it was handled (spec 041).
    async fn fact_rows(&self, message_id: &str) -> DomainResult<Vec<FactRow>>;
    /// The names the configuration has now.
    async fn known(&self) -> DomainResult<Known>;
    async fn filter_values(&self) -> DomainResult<FilterValues>;
}
