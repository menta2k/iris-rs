//! How a message was submitted, routed and signed, as its log records say it
//! (spec 041). Text of that moment: a later change of the configuration does not
//! change what a message shows.

use chrono::{DateTime, TimeZone, Utc};
use serde::Serialize;
use serde_json::Value;

/// The longest name that is kept.
const MAX_NAME: usize = 255;
/// The door of mail that Iris handed in for an API client.
pub const VIA_INJECTION: &str = "inject";

/// The facts of one log record. Each is `None` when the record does not say it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MessageFacts {
    /// The listener as `address:port`.
    pub submitted_via: Option<String>,
    /// The SMTP login.
    pub submitted_by: Option<String>,
    /// Address of the client that handed the message in.
    pub client_address: Option<String>,
    pub submitted_at: Option<DateTime<Utc>>,
    /// The group, or the VMTA, that routing chose. Empty: none, KumoMTA chose itself.
    pub vmta_group: Option<String>,
    /// The address this attempt left from.
    pub source_address: Option<String>,
    /// `domain/selector`. Empty: not signed.
    pub dkim_identity: Option<String>,
    /// SMTP code of the answer.
    pub response_code: Option<i16>,
    /// The signed return address the message left with, when the sender that is shown
    /// is the one of before.
    pub return_address: Option<String>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    let found = v.get(key)?.as_str()?.trim();
    let clean: String = found
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

/// The address of `ip:port`, `[ip]:port` or `ip`. Nothing for anything else.
fn address(value: &str) -> Option<String> {
    let value = value.trim();
    if let Ok(socket) = value.parse::<std::net::SocketAddr>() {
        return Some(socket.ip().to_string());
    }
    value
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .ok()
        .map(|ip| ip.to_string())
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    match v.get("created")? {
        Value::String(s) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|at| at.with_timezone(&Utc)),
        Value::Number(n) => n
            .as_i64()
            .and_then(|secs| Utc.timestamp_opt(secs, 0).single()),
        _ => None,
    }
}

/// The SMTP code of an answer, from the record or from its text.
fn code(v: &Value) -> Option<i16> {
    let response = v.get("response")?;
    let number = response.get("code").and_then(Value::as_i64).or_else(|| {
        let text = response.as_str()?.trim_start();
        text.get(..3)?.parse().ok()
    })?;
    i16::try_from(number)
        .ok()
        .filter(|c| (200..600).contains(c))
}

impl MessageFacts {
    /// What a KumoMTA log record says. Facts that the policy notes only when it is told
    /// to (spec 041 FR-007) are missing otherwise, and stay unknown.
    #[must_use]
    pub fn of(v: &Value) -> Self {
        let meta = v.get("meta").filter(|m| m.is_object());
        let noted = |key: &str| meta.and_then(|m| text(m, key));
        let submitted_via = noted("received_via");
        // The policy writes `-` for "none". Nothing at all: the message was accepted
        // before the policy noted these, and it is not known.
        let or_none =
            |key: &str| noted(key).map(|value| if value == NONE { String::new() } else { value });
        Self {
            submitted_by: noted("authz_id").or_else(|| noted("authn_id")),
            client_address: noted("received_from").and_then(|from| address(&from)),
            submitted_at: submitted_via.as_ref().and_then(|_| time(v)),
            vmta_group: or_none("iris_group"),
            source_address: v
                .get("source_address")
                .and_then(|s| text(s, "address"))
                .and_then(|a| address(&a)),
            dkim_identity: or_none("iris_dkim"),
            response_code: code(v),
            return_address: noted("iris_sender").and_then(|_| text(v, "sender")),
            submitted_via,
        }
    }
}

/// What the policy notes for "none".
const NONE: &str = "-";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn delivery() -> Value {
        json!({
            "type": "Delivery", "id": "abc", "created": "2027-01-02T10:00:00Z",
            "response": { "code": 250, "content": "OK" },
            "source_address": { "address": "203.0.113.7:0" },
            "meta": {
                "received_via": "10.0.0.5:587", "received_from": "10.0.0.20:50211",
                "authn_id": "app-mailer", "iris_group": "bulk", "iris_dkim": "example.com/s1",
            },
        })
    }

    #[test]
    fn a_record_with_facts() {
        let facts = MessageFacts::of(&delivery());
        assert_eq!(facts.submitted_via.as_deref(), Some("10.0.0.5:587"));
        assert_eq!(facts.submitted_by.as_deref(), Some("app-mailer"));
        assert_eq!(facts.client_address.as_deref(), Some("10.0.0.20"));
        assert_eq!(
            facts.submitted_at.unwrap().to_rfc3339(),
            "2027-01-02T10:00:00+00:00"
        );
        assert_eq!(facts.vmta_group.as_deref(), Some("bulk"));
        assert_eq!(facts.source_address.as_deref(), Some("203.0.113.7"));
        assert_eq!(facts.dkim_identity.as_deref(), Some("example.com/s1"));
        assert_eq!(facts.response_code, Some(250));
    }

    #[test]
    fn a_record_of_before_says_nothing() {
        let old = json!({ "type": "Delivery", "id": "abc", "response": "250 OK",
            "created": "2027-01-02T10:00:00Z", "meta": { "iris_rule": "News" } });
        let facts = MessageFacts::of(&old);
        assert_eq!(
            facts,
            MessageFacts {
                response_code: Some(250),
                ..MessageFacts::default()
            }
        );
    }

    #[test]
    fn none_is_said_by_the_policy_and_never_concluded() {
        let mut record = delivery();
        record["meta"]["iris_dkim"] = "-".into();
        record["meta"]["iris_group"] = "-".into();
        let facts = MessageFacts::of(&record);
        assert_eq!(facts.dkim_identity.as_deref(), Some(""));
        assert_eq!(facts.vmta_group.as_deref(), Some(""));
        // Accepted before the policy noted these: the listener is there, the rest is not.
        let meta = record["meta"].as_object_mut().unwrap();
        meta.remove("iris_dkim");
        meta.remove("iris_group");
        let facts = MessageFacts::of(&record);
        assert!(facts.submitted_via.is_some());
        assert_eq!(facts.dkim_identity, None);
        assert_eq!(facts.vmta_group, None);
    }

    #[test]
    fn the_login_that_was_authorised_counts() {
        let mut record = delivery();
        record["meta"]["authz_id"] = "shared-box".into();
        assert_eq!(
            MessageFacts::of(&record).submitted_by.as_deref(),
            Some("shared-box")
        );
    }

    #[test]
    fn what_is_not_an_address_is_left_out() {
        let mut record = delivery();
        record["meta"]["received_from"] = "<script>".into();
        record["source_address"]["address"] = "[2001:db8::1]:25".into();
        let facts = MessageFacts::of(&record);
        assert_eq!(facts.client_address, None);
        assert_eq!(facts.source_address.as_deref(), Some("2001:db8::1"));
    }

    #[test]
    fn long_and_odd_names_are_cut() {
        let mut record = delivery();
        record["meta"]["authn_id"] = format!("a\u{0}\n{}", "b".repeat(400)).into();
        let by = MessageFacts::of(&record).submitted_by.unwrap();
        assert_eq!(by.chars().count(), MAX_NAME);
        assert!(by.starts_with("ab"));
    }

    #[test]
    fn codes_outside_smtp_are_no_codes() {
        for (response, code) in [
            (json!("421 try later"), Some(421)),
            (json!({ "code": 550 }), Some(550)),
            (json!({ "code": 99 }), None),
            (json!("KumoMTA internal: failed"), None),
        ] {
            let record = json!({ "type": "Bounce", "response": response });
            assert_eq!(MessageFacts::of(&record).response_code, code);
        }
    }
}
