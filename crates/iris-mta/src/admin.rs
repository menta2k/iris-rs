//! kumod admin-API payloads for live queue control (suspend / resume / bounce).
//!
//! The Operations console names a queue by its full scheduled-queue name
//! (`campaign:tenant@domain!routing_domain` and variants). kumod's
//! `/api/admin/suspend/v1` and `/api/admin/bounce/v1` endpoints match instead on
//! the *parts* — `campaign` / `tenant` / `domain` (+ `routing_domain` for
//! bounce) — so we parse the name into a [`QueueMatch`]. We match on the parts
//! rather than the `queue_names` field so that suspend and resume are
//! symmetric: the suspend *list* endpoint reports only campaign/tenant/domain,
//! so resume can find the suspension it needs to cancel.
//!
//! The pure parsing / selection logic lives here (unit-tested); the HTTP calls
//! live on `LiveKumoMta`.

use serde::{Deserialize, Serialize};

/// A scheduled queue identified by its parts. An absent (or empty) part is
/// `None`, which kumod treats as "any" — so a queue named `tenant@domain` with
/// no campaign suspends/bounces every campaign under that tenant+domain (the
/// whole logical queue), which is what an operator means by that row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct QueueMatch {
    pub campaign: Option<String>,
    pub tenant: Option<String>,
    pub domain: Option<String>,
    pub routing_domain: Option<String>,
}

impl QueueMatch {
    /// True when no scheduled-queue part is set, so a suspend/bounce built from
    /// it would carry no matcher and kumod would apply it to **every** queue.
    /// Callers refuse the operation in that case (a blank/garbled queue name
    /// must never bounce all mail). `routing_domain` alone does not count as a
    /// narrowing selector here.
    pub fn is_broad(&self) -> bool {
        self.campaign.is_none() && self.tenant.is_none() && self.domain.is_none()
    }
}

/// Parse a scheduled-queue name into its matchable parts. Mirrors the
/// frontend's `parseQueue` so the UI and the adapter agree on what a row means.
pub(crate) fn parse_queue_match(name: &str) -> QueueMatch {
    let mut m = QueueMatch::default();
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());

    if let Some(at) = name.find('@') {
        let (left, right) = (&name[..at], &name[at + 1..]);
        if let Some(colon) = left.find(':') {
            m.campaign = some(&left[..colon]);
            m.tenant = some(&left[colon + 1..]);
        } else {
            m.tenant = some(left);
        }
        if let Some(bang) = right.find('!') {
            m.domain = some(&right[..bang]);
            m.routing_domain = some(&right[bang + 1..]);
        } else {
            m.domain = some(right);
        }
    } else {
        // No `@`: a bare domain queue.
        m.domain = some(name);
    }
    m
}

/// POST body for `/api/admin/suspend/v1` (create) and the matcher part of
/// `/api/admin/bounce/v1`. Omitted (`None`) fields widen the match, so we skip
/// serializing them.
#[derive(Debug, Serialize)]
pub(crate) struct SuspendRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    pub reason: String,
}

/// POST body for `/api/admin/bounce/v1`.
#[derive(Debug, Serialize)]
pub(crate) struct BounceRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routing_domain: Option<String>,
    pub reason: String,
}

impl SuspendRequest {
    pub fn for_queue(m: &QueueMatch, reason: impl Into<String>) -> Self {
        Self {
            campaign: m.campaign.clone(),
            tenant: m.tenant.clone(),
            domain: m.domain.clone(),
            reason: reason.into(),
        }
    }
}

impl BounceRequest {
    pub fn for_queue(m: &QueueMatch, reason: impl Into<String>) -> Self {
        Self {
            campaign: m.campaign.clone(),
            tenant: m.tenant.clone(),
            domain: m.domain.clone(),
            routing_domain: m.routing_domain.clone(),
            reason: reason.into(),
        }
    }
}

/// The `{ "id": "<uuid>" }` body shared by the suspend/bounce POST responses and
/// the DELETE (cancel) requests.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct IdBody {
    pub id: String,
}

/// One entry from the suspend *list* (`GET /api/admin/suspend/v1`). The list
/// reports only the matcher parts, not `queue_names`, so we select by those.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct SuspendEntry {
    pub id: String,
    #[serde(default)]
    pub campaign: Option<String>,
    #[serde(default)]
    pub tenant: Option<String>,
    #[serde(default)]
    pub domain: Option<String>,
}

/// Normalize an optional string so `Some("")` and `None` compare equal — kumod
/// may report an absent matcher as either null or an empty string.
fn norm(o: &Option<String>) -> Option<&str> {
    o.as_deref().filter(|s| !s.is_empty())
}

impl SuspendEntry {
    /// True when this suspension targets exactly the given queue match (so
    /// cancelling it resumes that queue and nothing else).
    pub fn matches(&self, m: &QueueMatch) -> bool {
        norm(&self.campaign) == norm(&m.campaign)
            && norm(&self.tenant) == norm(&m.tenant)
            && norm(&self.domain) == norm(&m.domain)
    }
}

/// Defensively pull suspension entries out of the GET response, whose documented
/// shape is ambiguous (array vs. object vs. a wrapper). Handles a JSON array, an
/// object that *is* one entry (`{"id":…}`), and an object/array of entries
/// (including a `{"suspensions":[…]}`-style wrapper) by recursing into values.
/// Anything that doesn't deserialize into a [`SuspendEntry`] is skipped.
pub(crate) fn extract_suspend_entries(v: serde_json::Value) -> Vec<SuspendEntry> {
    match v {
        serde_json::Value::Array(items) => items
            .into_iter()
            .flat_map(extract_suspend_entries)
            .collect(),
        serde_json::Value::Object(map) => {
            if map.contains_key("id") {
                serde_json::from_value::<SuspendEntry>(serde_json::Value::Object(map))
                    .ok()
                    .into_iter()
                    .collect()
            } else {
                map.into_values()
                    .flat_map(extract_suspend_entries)
                    .collect()
            }
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tenant_and_domain() {
        let m = parse_queue_match("iris-mass-mailing@example.com");
        assert_eq!(m.campaign, None);
        assert_eq!(m.tenant.as_deref(), Some("iris-mass-mailing"));
        assert_eq!(m.domain.as_deref(), Some("example.com"));
        assert_eq!(m.routing_domain, None);
    }

    #[test]
    fn parses_campaign_tenant_domain_and_routing() {
        let m = parse_queue_match("welcome:transactional@example.com!smtp.example.com");
        assert_eq!(m.campaign.as_deref(), Some("welcome"));
        assert_eq!(m.tenant.as_deref(), Some("transactional"));
        assert_eq!(m.domain.as_deref(), Some("example.com"));
        assert_eq!(m.routing_domain.as_deref(), Some("smtp.example.com"));
    }

    #[test]
    fn broad_match_is_flagged() {
        assert!(parse_queue_match("").is_broad(), "empty name is broad");
        assert!(
            !parse_queue_match("example.com").is_broad(),
            "a domain narrows the match"
        );
        assert!(
            !parse_queue_match("t@example.com").is_broad(),
            "tenant+domain narrows the match"
        );
    }

    #[test]
    fn parses_bare_domain() {
        let m = parse_queue_match("example.com");
        assert_eq!(m.tenant, None);
        assert_eq!(m.campaign, None);
        assert_eq!(m.domain.as_deref(), Some("example.com"));
    }

    #[test]
    fn suspend_request_skips_absent_matchers() {
        let m = parse_queue_match("iris-mass-mailing@example.com");
        let body = serde_json::to_value(SuspendRequest::for_queue(&m, "r")).unwrap();
        // tenant+domain present, campaign omitted entirely (not null).
        assert_eq!(body["tenant"], "iris-mass-mailing");
        assert_eq!(body["domain"], "example.com");
        assert_eq!(body["reason"], "r");
        assert!(body.get("campaign").is_none());
    }

    #[test]
    fn bounce_request_includes_routing_domain() {
        let m = parse_queue_match("transactional@example.com!smtp.example.com");
        let body = serde_json::to_value(BounceRequest::for_queue(&m, "r")).unwrap();
        assert_eq!(body["tenant"], "transactional");
        assert_eq!(body["domain"], "example.com");
        assert_eq!(body["routing_domain"], "smtp.example.com");
    }

    #[test]
    fn entry_matches_on_parts_treating_empty_as_absent() {
        let m = parse_queue_match("transactional@example.com");
        let hit = SuspendEntry {
            id: "1".into(),
            campaign: Some(String::new()), // kumod reported empty for "any"
            tenant: Some("transactional".into()),
            domain: Some("example.com".into()),
        };
        let miss = SuspendEntry {
            id: "2".into(),
            campaign: None,
            tenant: Some("iris-mass-mailing".into()),
            domain: Some("example.com".into()),
        };
        assert!(hit.matches(&m), "empty campaign must equal absent campaign");
        assert!(!miss.matches(&m), "different tenant must not match");
    }

    #[test]
    fn extracts_entries_from_array_object_and_wrapper() {
        let array = serde_json::json!([{ "id": "a", "tenant": "t" }]);
        assert_eq!(extract_suspend_entries(array).len(), 1);

        let single = serde_json::json!({ "id": "b", "domain": "d" });
        let one = extract_suspend_entries(single);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].id, "b");

        let keyed = serde_json::json!({ "a": { "id": "x" }, "b": { "id": "y" } });
        assert_eq!(extract_suspend_entries(keyed).len(), 2);

        let wrapper = serde_json::json!({ "suspensions": [{ "id": "z" }] });
        assert_eq!(extract_suspend_entries(wrapper).len(), 1);
    }
}
