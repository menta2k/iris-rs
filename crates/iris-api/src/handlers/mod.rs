//! HTTP handlers, grouped by domain. One module per user story area.

pub mod analytics;
pub mod audit;
pub mod auth;
pub mod certificates;
pub mod cluster;
pub mod config_versions;
pub mod deliverability;
pub mod domain_check;
pub mod inbound;
pub mod injection;
pub mod integrations;
pub mod kumo_config;
pub mod maintenance;
pub mod messages;
pub mod monitoring;
pub mod notifications;
pub mod observe;
pub mod operations;
pub mod outbound;
pub mod queues;
pub mod rbl;
pub mod retention;
pub mod self_test;
pub mod users;
pub mod workers;
