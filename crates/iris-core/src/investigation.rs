//! What happened to one message, in four parts (spec 041): how it was submitted, how it
//! was routed, how it was signed, and every attempt to deliver it. Everything is taken
//! from what was recorded with the message. The configuration of now is used only to
//! say whether a recorded name still exists.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::message_event::{is_final, message_created_at};
use crate::message_facts::MessageFacts;

/// One recorded row of a message, an event or its result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactRow {
    pub at: DateTime<Utc>,
    pub record_type: String,
    /// Attempts before this one, as KumoMTA counts.
    pub attempt: Option<i32>,
    pub sender: Option<String>,
    pub recipient: Option<String>,
    pub response: Option<String>,
    pub peer: Option<String>,
    pub node: Option<String>,
    pub cause: Option<String>,
    pub egress_source: Option<String>,
    /// Empty: no rule matched.
    pub routing_rule: Option<String>,
    pub provider: Option<String>,
    pub next_attempt: Option<DateTime<Utc>>,
    pub facts: MessageFacts,
    pub config_version: Option<i64>,
}

/// What the configuration of now knows, to mark recorded names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    pub rules: BTreeSet<String>,
    pub groups: BTreeSet<String>,
    pub vmtas: BTreeSet<String>,
    /// `domain/selector`, lower case.
    pub dkim: BTreeSet<String>,
    pub current_version: Option<i64>,
    pub kept_versions: BTreeSet<i64>,
    /// Whether the applied configuration notes the facts.
    pub records_facts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Named {
    pub name: String,
    /// Whether the configuration of now has something of this name.
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Version {
    pub number: i64,
    /// Whether Config History still has it.
    pub kept: bool,
    /// Whether it is the configuration of now.
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Message {
    pub id: String,
    pub recipient: Option<String>,
    pub sender: Option<String>,
    /// `delivered`, `failed` or `waiting`.
    pub state: &'static str,
    pub finished: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Submission {
    /// False: the facts were not noted for this message; only the time is known.
    pub recorded: bool,
    pub via: Option<String>,
    pub by: Option<String>,
    pub client_address: Option<String>,
    pub at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Routing {
    pub rule: Option<Named>,
    /// True: no rule matched. False with no `rule`: not recorded.
    pub no_rule: bool,
    pub group: Option<Named>,
    /// True: routing chose none and KumoMTA sent it by itself. False with no `group`: not
    /// recorded.
    pub no_group: bool,
    pub vmta: Option<Named>,
    pub source_address: Option<String>,
    pub node: Option<String>,
    pub provider: Option<String>,
    pub config_version: Option<Version>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dkim {
    pub signed: bool,
    pub domain: Option<String>,
    pub selector: Option<String>,
    /// Whether this key is still the one of the domain.
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Authentication {
    /// `None`: not recorded.
    pub dkim: Option<Dkim>,
    pub return_address: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Attempt {
    pub number: i32,
    pub at: DateTime<Utc>,
    pub peer: Option<String>,
    pub vmta: Option<String>,
    pub source_address: Option<String>,
    pub code: Option<i16>,
    pub response: Option<String>,
    pub cause: Option<String>,
    /// `deferred`, `delivered` or `failed`.
    pub result: &'static str,
}

/// Something else that happened: the reception, a move to another queue or node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub at: DateTime<Utc>,
    pub record_type: String,
    pub node: Option<String>,
    pub response: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    pub record_type: String,
    pub at: DateTime<Utc>,
    pub response: Option<String>,
    pub code: Option<i16>,
    pub cause: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Delivery {
    /// As many attempts as the last one counts. Otherwise some were not recorded.
    pub complete: bool,
    pub attempt_count: i32,
    pub next_attempt: Option<DateTime<Utc>>,
    pub attempts: Vec<Attempt>,
    pub steps: Vec<Step>,
    pub result: Option<Outcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recording {
    /// Whether the facts of this message were noted.
    pub facts: bool,
    /// Whether the applied configuration notes them for new mail.
    pub facts_now: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Investigation {
    pub message: Message,
    pub recording: Recording,
    pub submission: Submission,
    pub routing: Routing,
    pub authentication: Authentication,
    pub delivery: Delivery,
}

const ATTEMPTED: [&str; 3] = ["TransientFailure", "Delivery", "Bounce"];

fn named(name: Option<String>, known: &BTreeSet<String>) -> Option<Named> {
    name.filter(|n| !n.is_empty()).map(|name| Named {
        exists: known.contains(&name),
        name,
    })
}

fn dkim(identity: Option<String>, known: &Known) -> Option<Dkim> {
    let identity = identity?;
    let Some((domain, selector)) = identity.split_once('/') else {
        return Some(Dkim {
            signed: false,
            domain: None,
            selector: None,
            exists: false,
        });
    };
    Some(Dkim {
        signed: true,
        exists: known.dkim.contains(&identity.to_lowercase()),
        domain: Some(domain.into()),
        selector: Some(selector.into()),
    })
}

/// The attempts in order. KumoMTA can give two refusals that follow each other
/// quickly the same count, so a number is never the one of the attempt before.
fn attempts(rows: &[FactRow]) -> Vec<Attempt> {
    let mut before = 0;
    rows.iter()
        .filter(|r| ATTEMPTED.contains(&r.record_type.as_str()))
        .map(|r| {
            let counted = r.attempt.unwrap_or(0).saturating_add(1);
            before = counted.max(before + 1);
            (r, before)
        })
        .map(|(r, number)| Attempt {
            number,
            at: r.at,
            peer: r.peer.clone(),
            vmta: r.egress_source.clone(),
            source_address: r.facts.source_address.clone(),
            code: r.facts.response_code,
            response: r.response.clone(),
            cause: r.cause.clone(),
            result: match r.record_type.as_str() {
                "TransientFailure" => "deferred",
                "Delivery" => "delivered",
                _ => "failed",
            },
        })
        .collect()
}

/// The four parts of a message from its rows, which are in order of time. `None`
/// without rows.
#[must_use]
pub fn investigate(id: &str, rows: &[FactRow], known: &Known) -> Option<Investigation> {
    let last = rows.last()?;
    let first = |field: fn(&FactRow) -> Option<String>| rows.iter().find_map(field);
    let latest = |field: fn(&FactRow) -> Option<String>| rows.iter().rev().find_map(field);
    let result = rows.iter().find(|r| is_final(&r.record_type));
    let state = match result.map(|r| r.record_type.as_str()) {
        Some("Delivery") => "delivered",
        Some(_) => "failed",
        None => "waiting",
    };
    let recorded = rows.iter().any(|r| r.facts.submitted_via.is_some());
    let rule = first(|r| r.routing_rule.clone());
    let group = first(|r| r.facts.vmta_group.clone());
    // The default route can be a single VMTA.
    let routes: BTreeSet<String> = known.groups.union(&known.vmtas).cloned().collect();
    let version = rows.iter().find_map(|r| r.config_version);
    let attempts = attempts(rows);
    let attempt_count = attempts.iter().map(|a| a.number).max().unwrap_or(0);
    Some(Investigation {
        message: Message {
            id: id.into(),
            recipient: first(|r| r.recipient.clone()),
            sender: first(|r| r.sender.clone()),
            state,
            finished: result.is_some(),
        },
        recording: Recording {
            facts: recorded,
            facts_now: known.records_facts,
        },
        submission: Submission {
            recorded,
            via: first(|r| r.facts.submitted_via.clone()),
            by: first(|r| r.facts.submitted_by.clone()),
            client_address: first(|r| r.facts.client_address.clone()),
            at: rows
                .iter()
                .find_map(|r| r.facts.submitted_at)
                .or_else(|| message_created_at(id)),
        },
        routing: Routing {
            no_rule: rule.as_deref() == Some(""),
            rule: named(rule, &known.rules),
            no_group: group.as_deref() == Some(""),
            group: named(group, &routes),
            vmta: named(latest(|r| r.egress_source.clone()), &known.vmtas),
            source_address: latest(|r| r.facts.source_address.clone()),
            node: latest(|r| r.node.clone()),
            provider: latest(|r| r.provider.clone()),
            config_version: version.map(|number| Version {
                number,
                kept: known.kept_versions.contains(&number),
                current: known.current_version == Some(number),
            }),
        },
        authentication: Authentication {
            dkim: dkim(latest(|r| r.facts.dkim_identity.clone()), known),
            return_address: first(|r| r.facts.return_address.clone())
                .or_else(|| first(|r| r.sender.clone())),
        },
        delivery: Delivery {
            complete: usize::try_from(attempt_count).is_ok_and(|n| n == attempts.len()),
            attempt_count,
            next_attempt: last.next_attempt.filter(|_| result.is_none()),
            steps: rows
                .iter()
                .filter(|r| {
                    !ATTEMPTED.contains(&r.record_type.as_str()) && !is_final(&r.record_type)
                })
                .map(|r| Step {
                    at: r.at,
                    record_type: r.record_type.clone(),
                    node: r.node.clone(),
                    response: r.response.clone(),
                })
                .collect(),
            attempts,
            result: result.map(|r| Outcome {
                record_type: r.record_type.clone(),
                at: r.at,
                response: r.response.clone(),
                code: r.facts.response_code,
                cause: r.cause.clone(),
            }),
        },
    })
}
