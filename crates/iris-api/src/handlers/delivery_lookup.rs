//! Attribute a simulator result to the evidence from the same policy revision.

use std::collections::{BTreeMap, BTreeSet};

use iris_core::entity::RoutingRule;
use iris_core::simulation::{Decision, SimulatedMessage};
use iris_core::VersionId;
use iris_policy::SimulatedPolicy;
use iris_simulator::Simulation;
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Evidence {
    route_origin: &'static str,
    rule_id: Option<Uuid>,
    rule_name: Option<String>,
    missing_headers: Vec<String>,
    source_selection: Option<&'static str>,
    version: Option<i64>,
    node: Option<String>,
    shaping: bool,
    limits_origin: &'static str,
}

fn rule_headers(rule: &RoutingRule) -> Vec<&str> {
    if let Some(conditions) = rule.match_conditions["any"].as_array() {
        return conditions
            .iter()
            .filter_map(|condition| condition["header"].as_str())
            .collect();
    }
    rule.match_header
        .as_deref()
        .into_iter()
        .filter(|h| !h.is_empty())
        .collect()
}

fn missing_headers(
    rules: &[RoutingRule],
    result: &Simulation,
    input: &SimulatedMessage,
) -> Vec<String> {
    if result.egress_origin.is_none() {
        return Vec::new();
    }
    let supplied: BTreeSet<_> = input
        .headers
        .iter()
        .chain(&result.headers_added)
        .map(|header| header.name.to_ascii_lowercase())
        .collect();
    let mut missing = BTreeMap::new();
    for rule in rules.iter().take_while(|rule| {
        result
            .policy_rule
            .as_ref()
            .is_none_or(|name| rule.label() != *name)
    }) {
        if !rule.enabled {
            continue;
        }
        let kind = rule.match_type.as_str();
        if kind != "mailclass" && !(kind.is_empty() && rule.match_conditions["equals"].is_string())
        {
            continue;
        }
        for header in rule_headers(rule) {
            let key = header.to_ascii_lowercase();
            if !supplied.contains(&key) {
                missing.entry(key).or_insert(header);
            }
        }
    }
    missing.into_values().map(str::to_owned).collect()
}

pub(super) fn explain(
    policy: &SimulatedPolicy,
    result: &Simulation,
    input: &SimulatedMessage,
    source: Option<Uuid>,
    show_version: bool,
    show_node: bool,
) -> Evidence {
    let rules: Vec<RoutingRule> =
        serde_json::from_value(policy.snapshot["routing_rules"].clone()).unwrap_or_default();
    let matched = result
        .policy_rule
        .as_ref()
        .and_then(|name| rules.iter().find(|rule| rule.label() == *name));
    let missing_headers = missing_headers(&rules, result, input);
    let source_selection = source.map(|id| {
        let id = id.to_string();
        let name = policy.snapshot["vmtas"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == id))
            .and_then(|item| item["name"].as_str());
        match name {
            None => "unavailable",
            Some(_) if result.decision == Decision::Unknown => "unknown",
            Some(name) if result.sources.iter().any(|source| source.name == name) => "possible",
            Some(_) if !missing_headers.is_empty() => "unknown",
            Some(_) => "excluded",
        }
    });
    let route_origin = match (result.decision, result.egress_origin.as_deref()) {
        (Decision::Unknown, _) => "unknown",
        (_, Some("rule")) => "rule",
        (_, Some("default")) => "default",
        (_, Some("server_default")) => "server_default",
        _ if result.route.is_some() => "inbound",
        _ => "unknown",
    };
    Evidence {
        route_origin,
        rule_id: matched.map(|rule| rule.id),
        rule_name: result.policy_rule.clone(),
        missing_headers,
        source_selection,
        version: show_version
            .then_some(policy.version)
            .flatten()
            .map(|VersionId(id)| id),
        node: if show_node {
            policy.node_id.clone()
        } else {
            None
        },
        shaping: policy.snapshot["global"]["shaping"]["enabled"] == true,
        limits_origin: "policy",
    }
}

pub(super) fn prepare_candidates(policy: &SimulatedPolicy, result: &mut Simulation) {
    let vmtas = policy.snapshot["vmtas"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    for source in &mut result.sources {
        source.vmta_id = vmtas
            .iter()
            .find(|vmta| vmta["name"] == source.name)
            .and_then(|vmta| vmta["id"].as_str().map(str::to_owned));
        if source.proxy.is_some() {
            source.proxy = Some("Configured proxy".into());
        }
    }
}
