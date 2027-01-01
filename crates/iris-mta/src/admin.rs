//! Bodies and answers of KumoMTA's administration interface for queues.
//!
//! Suspend and bounce accept `queue_names`, which match exactly and win over the parts.
//! The parts are sent as well: a KumoMTA that does not know `queue_names` would ignore
//! it, and without any part it would take the request for every queue. Rebind knows only
//! the parts. The list of suspensions shows neither names nor, for others, which queues
//! are meant, so Iris puts its own id and the queue into the reason.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use iris_core::{DomainError, DomainResult, QueueName};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// "Until resumed": without a duration KumoMTA ends a suspension after 5 minutes.
const FOREVER_SECS: u64 = 10 * 365 * 86_400;
/// Bounces what is waiting now and nothing that arrives later.
const BOUNCE_DURATION: &str = "1s";
const OWN_PREFIX: &str = "iris:";

/// Which queue an action is for.
#[derive(Debug, Serialize)]
pub(crate) struct Selector {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    queue_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tenant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routing_domain: Option<String>,
}

impl Selector {
    /// # Errors
    /// A validation error if the name means every queue.
    fn new(queue: &str) -> DomainResult<Self> {
        let name = QueueName::parse(queue);
        if name.is_broad() {
            return Err(DomainError::validation(format!(
                "queue {queue:?} names no queue and would match all mail"
            )));
        }
        Ok(Self {
            queue_names: vec![queue.to_string()],
            campaign: name.campaign,
            tenant: name.tenant,
            domain: name.domain,
            routing_domain: name.routing_domain,
        })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct TimedRequest {
    #[serde(flatten)]
    selector: Selector,
    reason: String,
    duration: String,
}

impl TimedRequest {
    pub fn suspend(queue: &str, id: Uuid, secs: Option<u64>) -> DomainResult<Self> {
        let selector = Selector {
            routing_domain: None, // unknown to suspend
            ..Selector::new(queue)?
        };
        Ok(Self {
            selector,
            reason: format!("{OWN_PREFIX}{id}:{queue}"),
            duration: format!("{}s", secs.unwrap_or(FOREVER_SECS)),
        })
    }

    pub fn bounce(queue: &str) -> DomainResult<Self> {
        Ok(Self {
            selector: Selector::new(queue)?,
            reason: "bounced in Iris".into(),
            duration: BOUNCE_DURATION.into(),
        })
    }
}

/// Makes all waiting messages due.
#[derive(Debug, Serialize)]
pub(crate) struct RebindRequest {
    #[serde(flatten)]
    selector: Selector,
    reason: String,
    always_flush: bool,
    data: serde_json::Map<String, serde_json::Value>,
}

impl RebindRequest {
    pub fn retry(queue: &str) -> DomainResult<Self> {
        let selector = Selector {
            queue_names: vec![], // unknown to rebind
            ..Selector::new(queue)?
        };
        Ok(Self {
            selector,
            reason: "retried in Iris".into(),
            always_flush: true,
            data: serde_json::Map::new(),
        })
    }

    /// Gives the waiting messages another group, which puts them into its queue. The group
    /// that is shown for a message follows (spec 041).
    pub fn move_to(order: &iris_core::queue_move::MoveOrder) -> DomainResult<Self> {
        let selector = Selector {
            queue_names: vec![], // unknown to rebind
            ..Selector::new(&order.queue)?
        };
        let target = serde_json::Value::String(order.target.clone());
        let data = [("tenant", target.clone()), ("iris_group", target)];
        Ok(Self {
            selector,
            reason: order.note(),
            always_flush: true,
            data: data.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct IdBody<'a> {
    pub id: &'a str,
}

/// A suspension in KumoMTA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSuspension {
    /// KumoMTA's id.
    pub id: String,
    /// Iris' id and the queue, if Iris made it.
    pub own: Option<(Uuid, String)>,
    parts: QueueName,
}

impl ActiveSuspension {
    #[must_use]
    pub fn of_iris(id: impl Into<String>, own: Uuid, queue: &str) -> Self {
        Self {
            id: id.into(),
            own: Some((own, queue.to_string())),
            parts: QueueName::parse(queue),
        }
    }

    /// Whether mail of the queue is held by it. One that was made elsewhere for named
    /// queues does not tell which, and is not recognised.
    #[must_use]
    pub fn covers(&self, queue: &str) -> bool {
        if let Some((_, own)) = &self.own {
            return own == queue;
        }
        let name = QueueName::parse(queue);
        let fits = |want: &Option<String>, is: &Option<String>| want.is_none() || want == is;
        !self.parts.is_broad()
            && fits(&self.parts.campaign, &name.campaign)
            && fits(&self.parts.tenant, &name.tenant)
            && fits(&self.parts.domain, &name.domain)
    }

    /// Whether it was made for exactly this queue. KumoMTA does not say it if a suspension
    /// of others is for a routing domain only, and one with only a domain holds the queues
    /// of all pools.
    #[must_use]
    pub fn is_for(&self, queue: &str) -> bool {
        if let Some((_, own)) = &self.own {
            return own == queue;
        }
        let name = QueueName::parse(queue);
        name.tenant.is_some() && name.routing_domain.is_none() && self.parts == name
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct SuspendEntry {
    id: String,
    campaign: Option<String>,
    tenant: Option<String>,
    domain: Option<String>,
    #[serde(default)]
    reason: String,
}

impl From<SuspendEntry> for ActiveSuspension {
    fn from(e: SuspendEntry) -> Self {
        let some = |s: Option<String>| s.filter(|s| !s.is_empty());
        let own = e
            .reason
            .strip_prefix(OWN_PREFIX)
            .and_then(|rest| rest.split_once(':'))
            .and_then(|(id, queue)| Some((Uuid::parse_str(id).ok()?, queue.to_string())));
        Self {
            id: e.id,
            own,
            parts: QueueName {
                campaign: some(e.campaign),
                tenant: some(e.tenant),
                domain: some(e.domain),
                routing_domain: None,
            },
        }
    }
}

/// What some of a queue's messages show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueSample {
    pub oldest_at: Option<DateTime<Utc>>,
    pub next_attempt_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct InspectReply {
    #[serde(default)]
    messages: Vec<InspectMessage>,
}
#[derive(Debug, Deserialize)]
struct InspectMessage {
    id: String,
    message: InspectData,
}
#[derive(Debug, Deserialize)]
struct InspectData {
    due: Option<DateTime<Utc>>,
}

impl From<InspectReply> for QueueSample {
    fn from(r: InspectReply) -> Self {
        Self {
            oldest_at: r.messages.iter().filter_map(|m| created_at(&m.id)).min(),
            next_attempt_at: r.messages.iter().filter_map(|m| m.message.due).min(),
        }
    }
}

/// Ids are time-based UUIDs, so they tell when the message arrived.
fn created_at(id: &str) -> Option<DateTime<Utc>> {
    let id = Uuid::parse_str(id).ok()?;
    let (secs, nanos) = id.get_timestamp()?.to_unix();
    DateTime::from_timestamp(i64::try_from(secs).ok()?, nanos)
}

/// A value for a query string.
pub(crate) fn encode(value: &str) -> String {
    value.bytes().fold(String::new(), |mut out, b| {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, to_value};

    #[test]
    fn a_suspension_names_the_queue_and_lasts() {
        let id = Uuid::nil();
        let body = to_value(TimedRequest::suspend("bulk@x.test!mx", id, None).unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "queue_names": ["bulk@x.test!mx"], "tenant": "bulk", "domain": "x.test",
                "reason": format!("iris:{id}:bulk@x.test!mx"), "duration": "315360000s",
            })
        );
        let body = to_value(TimedRequest::suspend("x.test", id, Some(90)).unwrap()).unwrap();
        assert_eq!(body["duration"], "90s");
        assert_eq!(body["queue_names"][0], "x.test");
    }

    #[test]
    fn a_bounce_is_over_after_a_second() {
        let body = to_value(TimedRequest::bounce("bulk@x.test!mx").unwrap()).unwrap();
        assert_eq!(
            (&body["duration"], &body["routing_domain"]),
            (&json!("1s"), &json!("mx"))
        );
        assert_eq!(body["queue_names"], json!(["bulk@x.test!mx"]));
    }

    #[test]
    fn a_retry_flushes_and_changes_nothing() {
        let body = to_value(RebindRequest::retry("bulk@x.test").unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "tenant": "bulk", "domain": "x.test", "reason": "retried in Iris",
                "always_flush": true, "data": {},
            })
        );
    }

    #[test]
    fn a_move_changes_the_group_and_says_why() {
        let order = iris_core::queue_move::MoveOrder {
            id: Uuid::nil(),
            queue: "news:cold@x.test".into(),
            target: "warm".into(),
            reason: "deferred".into(),
        };
        let body = to_value(RebindRequest::move_to(&order).unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "campaign": "news", "tenant": "cold", "domain": "x.test",
                "reason": format!("iris-move:{} from cold to warm: deferred", Uuid::nil()),
                "always_flush": true,
                "data": { "tenant": "warm", "iris_group": "warm" },
            })
        );
        let broad = iris_core::queue_move::MoveOrder {
            queue: "@".into(),
            ..order
        };
        assert!(RebindRequest::move_to(&broad).is_err());
    }

    #[test]
    fn nothing_is_ever_sent_for_all_queues() {
        for queue in ["", "@", "@!mx"] {
            assert!(TimedRequest::suspend(queue, Uuid::nil(), None).is_err());
            assert!(TimedRequest::bounce(queue).is_err());
            assert!(RebindRequest::retry(queue).is_err());
        }
    }

    fn active(entry: serde_json::Value) -> ActiveSuspension {
        serde_json::from_value::<SuspendEntry>(entry)
            .unwrap()
            .into()
    }

    #[test]
    fn own_suspensions_are_known_by_their_reason() {
        let id = Uuid::from_u128(7);
        let own = active(json!({"id": "k", "tenant": null, "domain": "x.test",
            "reason": format!("iris:{id}:x.test"), "duration": "1h"}));
        assert_eq!(own.own, Some((id, "x.test".into())));
        assert!(own.covers("x.test") && !own.covers("bulk@x.test"));
        let old = active(json!({"id": "k", "tenant": "bulk", "domain": "x.test",
            "reason": "suspended via iris"}));
        assert_eq!(old.own, None);
        assert!(old.is_for("bulk@x.test") && old.covers("c:bulk@x.test"));
        assert!(!old.is_for("c:bulk@x.test") && !old.covers("x.test"));
        let domain = active(json!({"id": "k", "domain": "x.test", "reason": "by hand"}));
        assert!(domain.covers("bulk@x.test") && !domain.is_for("bulk@x.test"));
        let unknown = active(json!({"id": "k", "reason": "by hand"}));
        assert!(!unknown.covers("x.test"));
    }

    #[test]
    fn a_sample_shows_age_and_next_attempt() {
        let reply: InspectReply = serde_json::from_value(json!({ "queue_name": "x.test", "messages": [
            {"id": "9d6a4f4b01f111f2b008025d102ec86d", "message": {"due": "2026-12-27T12:53:08.5Z"}},
            {"id": "9d68798401f111f2b005025d102ec86d", "message": {"due": "2026-12-27T12:53:11Z"}},
            {"id": "not a uuid", "message": {"due": null}},
        ]}))
        .unwrap();
        let sample = QueueSample::from(reply);
        assert!(sample
            .oldest_at
            .unwrap()
            .to_rfc3339()
            .starts_with("2026-12-27T12:32:4"));
        assert!(sample
            .next_attempt_at
            .unwrap()
            .to_rfc3339()
            .starts_with("2026-12-27T12:53:08"));
    }

    #[test]
    fn names_are_encoded() {
        assert_eq!(encode("a:b@x.test!m&x=1"), "a%3Ab%40x.test%21m%26x%3D1");
    }
}
