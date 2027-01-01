//! US1 contract-test target. The individual suites live at their task paths
//! (`tests/contract/auth.rs`, `tests/contract/users.rs`) and are mounted here so
//! Cargo compiles them as one integration binary sharing the harness.

mod support;

#[path = "contract/alerts.rs"]
mod alerts;
#[path = "contract/analytics.rs"]
mod analytics;
#[path = "contract/api_keys.rs"]
mod api_keys;
#[path = "contract/auth.rs"]
mod auth;
#[path = "contract/bounce_rules.rs"]
mod bounce_rules;
#[path = "contract/certificates.rs"]
mod certificates;
#[path = "contract/cluster.rs"]
mod cluster;
#[path = "contract/config_versions.rs"]
mod config_versions;
#[path = "contract/database.rs"]
mod database;
#[path = "contract/default_route.rs"]
mod default_route;
#[path = "contract/deliverability.rs"]
mod deliverability;
#[path = "contract/domains.rs"]
mod domains;
#[path = "contract/greenarrow.rs"]
mod greenarrow;
#[path = "contract/inbound.rs"]
mod inbound;
#[path = "contract/inbound_lmtp.rs"]
mod inbound_lmtp;
#[path = "contract/injection.rs"]
mod injection;
#[path = "contract/injection_port.rs"]
mod injection_port;
#[path = "contract/integrations.rs"]
mod integrations;
#[path = "contract/investigation.rs"]
mod investigation;
#[path = "contract/maintenance.rs"]
mod maintenance;
#[path = "contract/messages.rs"]
mod messages;
#[path = "contract/monitoring.rs"]
mod monitoring;
#[path = "contract/negative.rs"]
mod negative;
#[path = "contract/node_identity.rs"]
mod node_identity;
#[path = "contract/node_services.rs"]
mod node_services;
#[path = "contract/notifications.rs"]
mod notifications;
#[path = "contract/observe.rs"]
mod observe;
#[path = "contract/onboarding.rs"]
mod onboarding;
#[path = "contract/operations.rs"]
mod operations;
#[path = "contract/outbound.rs"]
mod outbound;
#[path = "contract/proxy_routes.rs"]
mod proxy_routes;
#[path = "contract/queue_move.rs"]
mod queue_move;
#[path = "contract/queues.rs"]
mod queues;
#[path = "contract/retention.rs"]
mod retention;
#[path = "contract/return_address.rs"]
mod return_address;
#[path = "contract/routing_names.rs"]
mod routing_names;
#[path = "contract/security_leak.rs"]
mod security_leak;
#[path = "contract/self_test.rs"]
mod self_test;
#[path = "contract/settings.rs"]
mod settings;
#[path = "contract/shared_limits.rs"]
mod shared_limits;
#[path = "contract/simulator.rs"]
mod simulator;
#[path = "contract/suppression_causes.rs"]
mod suppression_causes;
#[path = "contract/suppressions.rs"]
mod suppressions;
#[path = "contract/users.rs"]
mod users;
#[path = "contract/valkey.rs"]
mod valkey;
#[path = "contract/warmup.rs"]
mod warmup;
#[path = "contract/workers.rs"]
mod workers;

#[path = "contract/admin_parity.rs"]
mod admin_parity;

#[path = "contract/admin_search.rs"]
mod admin_search;

#[path = "contract/admin_access.rs"]
mod admin_access;

#[path = "contract/admin_config.rs"]
mod admin_config;

#[path = "contract/admin_monitor.rs"]
mod admin_monitor;

#[path = "contract/mail_stream.rs"]
mod mail_stream;
