//! HTTP handlers, grouped by domain. One module per user story area.

pub mod alerts;
pub mod analytics;
pub mod api_keys;
pub mod audit;
pub mod auth;
pub mod bounce_rules;
pub mod certificates;
pub mod cluster;
pub mod config_versions;
pub mod database;
pub mod default_route;
pub mod deliverability;
mod delivery_lookup;
pub mod domain_check;
pub mod domains;
pub mod greenarrow;
pub mod inbound;
pub mod injection;
pub mod integrations;
pub mod investigation;
pub mod kumo_config;
pub mod maintenance;
pub mod messages;
pub mod monitoring;
pub mod node_services;
pub mod notifications;
pub mod observe;
pub mod onboarding;
pub mod onboarding_test;
pub mod operations;
pub mod outbound;
pub mod proxy_routes;
pub mod queue_move;
pub mod queues;
pub mod rbl;
pub mod retention;
pub mod return_address;
pub mod routing_rules;
mod routing_target;
pub mod self_test;
pub mod sending_ips;
pub mod sending_limits;
pub mod simulator;
pub mod suppression_causes;
pub mod suppressions;
pub mod users;
pub mod valkey;
pub mod warmup;
pub mod workers;

/// External credentials use their provider's password policy. Preserve the
/// exact value when the operator supplied a nonblank secret.
fn credential_password(password: &str) -> iris_core::DomainResult<&str> {
    if password.trim().is_empty() {
        return Err(iris_core::DomainError::validation("password is required"));
    }
    Ok(password)
}
