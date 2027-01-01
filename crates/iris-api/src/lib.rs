//! `iris-api` — the axum REST surface: app/router skeleton, error → HTTP mapping,
//! the response envelope, the session/RBAC extractor, OpenAPI, SSE, and the audit
//! helper. Domain handlers are added per user story (US1+).

pub mod audit;
pub mod auth;
pub mod buffer;
pub mod caching;
pub mod envelope;
pub mod error;
pub mod handlers;
mod key_audit;
pub mod pagination;
pub mod routes;
pub mod state;

// Embedded SPA serving. Compiled whenever the `embed-ui` feature is on, and also
// under `cfg(test)` so the path-resolution logic is unit-tested in ordinary CI.
#[cfg(any(feature = "embed-ui", test))]
mod static_assets;

use axum::extract::DefaultBodyLimit;
use axum::routing::{any, get, patch, post, put};
use axum::Router;
use tower_http::trace::TraceLayer;

pub use auth::AuthUser;
pub use buffer::{BufferProbe, BufferStatus, ConfigKicker, StreamStatus};
pub use caching::CachingInjectionRepository;
pub use envelope::Envelope;
pub use error::ApiError;
pub use iris_selftest::blocklist::{AddressLookup, Blocklists, SystemDns};
pub use key_audit::{KeyAudit, KeyRef};
pub use state::{AppState, Services};

/// The endpoints that take mail from other systems (spec 035).
fn injection_routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/inject",
            post(handlers::injection::inject)
                .layer(DefaultBodyLimit::max(handlers::injection::MAX_BODY_BYTES)),
        )
        .route("/api/v1/send.json", any(handlers::greenarrow::send))
        .route("/api/inject", any(handlers::greenarrow::inject))
}

/// What the load balancer asks.
fn health_routes() -> Router<AppState> {
    Router::new()
        .route("/health", get(routes::health))
        .route("/health/traffic", get(handlers::maintenance::traffic))
}

/// The injection port has nothing of the admin API.
pub fn build_injection_router(state: AppState) -> Router {
    injection_routes()
        .merge(health_routes())
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

/// Without these answers the web pages would take the requests, and a client would
/// see a success.
async fn injection_moved() -> ApiError {
    iris_core::DomainError::not_found("injection has a port of its own on this server").into()
}

/// The application, with injection only if it has no port of its own.
pub fn build_router(state: AppState) -> Router {
    let own_port = state
        .services()
        .is_ok_and(|s| s.injection_address.is_some());
    let injection = if own_port {
        Router::new()
            .route("/api/v1/inject", any(injection_moved))
            .route("/api/v1/send.json", any(injection_moved))
            .route("/api/inject", any(injection_moved))
    } else {
        injection_routes()
    };
    let api = Router::new()
        // ---- Auth (public login/MFA; the rest require a session) ----
        .route("/auth/login", post(handlers::auth::login))
        .route("/auth/mfa/verify", post(handlers::auth::mfa_verify))
        .route("/auth/me", get(handlers::auth::me))
        .route("/auth/password", post(handlers::auth::change_password))
        .route("/auth/logout", post(handlers::auth::logout))
        .route("/auth/mfa/enroll", post(handlers::auth::mfa_enroll))
        .route("/auth/mfa/confirm", post(handlers::auth::mfa_confirm))
        .route("/auth/mfa/disable", post(handlers::auth::mfa_disable))
        // ---- Users & roles (user:*) ----
        .route(
            "/users",
            get(handlers::users::list_users).post(handlers::users::create_user),
        )
        .route(
            "/auth/api-keys",
            get(handlers::api_keys::list_own).post(handlers::api_keys::create_own),
        )
        .route(
            "/auth/api-keys/:id",
            axum::routing::delete(handlers::api_keys::delete_own),
        )
        .route("/users/:id/api-keys", get(handlers::api_keys::list_of_user))
        .route(
            "/users/:id/api-keys/:key_id",
            axum::routing::delete(handlers::api_keys::delete_of_user),
        )
        .route("/users/:id", patch(handlers::users::update_user))
        .route("/users/:id/password", post(handlers::users::reset_password))
        .route("/roles", get(handlers::users::list_roles))
        // ---- Audit (audit:read) ----
        .route("/audit", get(handlers::audit::list_audit))
        // ---- Outbound config (vmta:* / routing:*) ----
        .route(
            "/listeners",
            get(handlers::outbound::list_listeners).post(handlers::outbound::create_listener),
        )
        .route("/listeners/:id", patch(handlers::outbound::update_listener))
        .route(
            "/vmtas",
            get(handlers::outbound::list_vmtas).post(handlers::outbound::create_vmta),
        )
        .route("/vmtas/:id", patch(handlers::outbound::update_vmta))
        .route(
            "/vmta-groups",
            get(handlers::outbound::list_groups).post(handlers::outbound::create_group),
        )
        .route("/vmta-groups/:id", patch(handlers::outbound::update_group))
        .route(
            "/routing-rules",
            get(handlers::routing_rules::list_routing)
                .post(handlers::routing_rules::create_routing),
        )
        .route(
            "/default-route",
            get(handlers::default_route::get_default_route)
                .put(handlers::default_route::set_default_route),
        )
        .route(
            "/routing-rules/:id",
            patch(handlers::routing_rules::update_routing),
        )
        .route(
            "/warmup-schedules",
            get(handlers::warmup::list).post(handlers::warmup::create),
        )
        .route("/warmup-schedules/plan", post(handlers::warmup::plan))
        .route(
            "/warmup-schedules/:id",
            patch(handlers::warmup::update).delete(handlers::warmup::delete),
        )
        .route("/warmup-schedules/:id/start", post(handlers::warmup::start))
        .route("/warmup-schedules/:id/pause", post(handlers::warmup::pause))
        .route(
            "/warmup-schedules/:id/resume",
            post(handlers::warmup::resume),
        )
        .route(
            "/warmup-schedules/:id/events",
            get(handlers::warmup::events),
        )
        .route("/warmup/stats", get(handlers::warmup::stats))
        // ---- Policy simulator (routing:*) ----
        .route("/simulator/run", post(handlers::simulator::run))
        .route(
            "/simulator/tests",
            get(handlers::simulator::list).post(handlers::simulator::create),
        )
        .route("/simulator/tests/run", post(handlers::simulator::run_tests))
        .route(
            "/simulator/tests/:id",
            put(handlers::simulator::update).delete(handlers::simulator::delete),
        )
        .route("/sending-ips", get(handlers::sending_ips::list))
        .route(
            "/sending-ips/:vmta_id/limits",
            get(handlers::sending_limits::get),
        )
        .route("/sending-ips/:vmta_id", get(handlers::sending_ips::get))
        .route(
            "/sending-ips/:vmta_id/check",
            post(handlers::sending_ips::check),
        )
        .route(
            "/blueprints",
            get(handlers::outbound::list_blueprints).post(handlers::outbound::create_blueprint),
        )
        .route(
            "/blueprints/:id",
            patch(handlers::outbound::update_blueprint),
        )
        .route(
            "/blueprints/seed",
            post(handlers::outbound::seed_blueprints),
        )
        .route(
            "/automation-rules",
            get(handlers::outbound::list_automation).post(handlers::outbound::create_automation),
        )
        .route(
            "/automation-rules/:id",
            patch(handlers::outbound::update_automation),
        )
        // ---- KumoMTA config (vmta:* / service:control) ----
        .route("/kumo-config/preview", get(handlers::kumo_config::preview))
        .route("/kumo-config/apply", post(handlers::kumo_config::apply))
        .route("/kumo-config/applied", get(handlers::kumo_config::applied))
        .route("/kumo-config/status", get(handlers::kumo_config::status))
        .route("/kumo-config/diff", get(handlers::config_versions::diff))
        .route(
            "/kumo-config/versions",
            get(handlers::config_versions::list),
        )
        .route(
            "/kumo-config/versions/:version",
            get(handlers::config_versions::get),
        )
        .route(
            "/kumo-config/versions/:version/restore-plan",
            get(handlers::config_versions::restore_plan),
        )
        .route(
            "/kumo-config/versions/:version/restore",
            post(handlers::config_versions::restore),
        )
        .route(
            "/service-control",
            post(handlers::kumo_config::service_control),
        )
        // ---- Observation (mail:read / worker-logs:read) ----
        .route("/mail-records", get(handlers::observe::list_mail))
        .route("/mail-records/:id", get(handlers::observe::get_mail))
        .route(
            "/mail-records/:id/next-attempt",
            get(handlers::observe::next_attempt),
        )
        .route("/analytics/providers", get(handlers::analytics::providers))
        .route("/analytics/sources", get(handlers::analytics::sources))
        .route(
            "/analytics/routing-rules",
            get(handlers::analytics::routing_rules),
        )
        .route("/analytics/timeline", get(handlers::analytics::timeline))
        .route("/analytics/reasons", get(handlers::analytics::reasons))
        .route("/messages", get(handlers::messages::search))
        .route(
            "/messages/storage-estimate",
            get(handlers::messages::storage_estimate),
        )
        .route("/messages/:id", get(handlers::messages::timeline))
        .route("/messages/filters", get(handlers::investigation::filters))
        .route(
            "/messages/:id/investigation",
            get(handlers::investigation::investigation),
        )
        .route("/workers", get(handlers::workers::list))
        .route("/worker-errors", get(handlers::observe::list_worker_errors))
        // ---- Deliverability (US4) ----
        .route(
            "/dkim-domains",
            get(handlers::deliverability::list_dkim).post(handlers::deliverability::create_dkim),
        )
        .route(
            "/dkim-domains/:id/enabled",
            patch(handlers::deliverability::set_dkim_enabled),
        )
        .route(
            "/suppressions",
            get(handlers::suppressions::list).post(handlers::suppressions::create),
        )
        .route("/suppressions/lookup", get(handlers::suppressions::lookup))
        .route(
            "/suppressions/import",
            post(handlers::suppressions::import).layer(DefaultBodyLimit::max(
                handlers::suppressions::MAX_IMPORT_BYTES,
            )),
        )
        .route("/suppressions/export", get(handlers::suppressions::export))
        .route(
            "/suppressions/:id",
            axum::routing::delete(handlers::suppressions::delete),
        )
        .route(
            "/tls-policies",
            get(handlers::deliverability::list_tls).post(handlers::deliverability::upsert_tls),
        )
        .route(
            "/dkim-domains/:id/rotation",
            post(handlers::domains::start).delete(handlers::domains::end),
        )
        .route(
            "/dkim-domains/:id/rotation/switch",
            post(handlers::domains::switch),
        )
        .route("/domains/health", get(handlers::domains::health))
        .route("/domains/:domain/check", post(handlers::domains::check))
        .route(
            "/domains/:domain/health/changes",
            get(handlers::domains::changes),
        )
        .route("/alerts/kinds", get(handlers::alerts::kinds))
        .route("/alerts/summary", get(handlers::alerts::summary))
        .route(
            "/alerts/rules",
            get(handlers::alerts::list_rules).post(handlers::alerts::create_rule),
        )
        .route(
            "/alerts/rules/:id",
            patch(handlers::alerts::update_rule).delete(handlers::alerts::delete_rule),
        )
        .route("/alerts/incidents", get(handlers::alerts::list_incidents))
        .route("/alerts/incidents/:id", get(handlers::alerts::get_incident))
        .route(
            "/alerts/incidents/:id/acknowledge",
            post(handlers::alerts::acknowledge),
        )
        .route(
            "/alerts/incidents/:id/notes",
            post(handlers::alerts::add_note),
        )
        .route(
            "/alerts/silences",
            get(handlers::alerts::list_silences).post(handlers::alerts::create_silence),
        )
        .route(
            "/alerts/silences/:id",
            axum::routing::delete(handlers::alerts::end_silence),
        )
        .route(
            "/bounce-rules",
            get(handlers::bounce_rules::list).post(handlers::bounce_rules::create),
        )
        .route("/bounce-rules/order", put(handlers::bounce_rules::reorder))
        .route("/bounce-rules/test", post(handlers::bounce_rules::test))
        .route(
            "/bounce-rules/preview",
            post(handlers::bounce_rules::preview),
        )
        .route(
            "/onboardings",
            get(handlers::onboarding::list).post(handlers::onboarding::start),
        )
        .route(
            "/onboardings/:domain",
            get(handlers::onboarding::get)
                .patch(handlers::onboarding::choose)
                .delete(handlers::onboarding::abandon),
        )
        .route(
            "/onboardings/:domain/simulate",
            post(handlers::onboarding::simulate_domain),
        )
        .route(
            "/onboardings/:domain/activate",
            post(handlers::onboarding::activate),
        )
        .route(
            "/onboardings/:domain/test",
            post(handlers::onboarding_test::send),
        )
        .route(
            "/onboardings/:domain/tests",
            get(handlers::onboarding_test::list),
        )
        .route(
            "/suppression-causes",
            get(handlers::suppression_causes::list),
        )
        .route(
            "/suppression-causes/events",
            get(handlers::suppression_causes::events),
        )
        .route(
            "/suppression-causes/:cause",
            put(handlers::suppression_causes::update),
        )
        .route(
            "/bounce-rules/:id",
            patch(handlers::bounce_rules::update).delete(handlers::bounce_rules::delete),
        )
        .route("/bounces", get(handlers::deliverability::list_bounces))
        .route("/dsn-messages", get(handlers::deliverability::list_dsn))
        .route(
            "/dsn-messages/ingest",
            post(handlers::deliverability::ingest_dsn),
        )
        .route(
            "/feedback-loops",
            get(handlers::deliverability::list_feedback_loops)
                .post(handlers::deliverability::upsert_feedback_loop),
        )
        .route(
            "/feedback-loops/:id/verify",
            post(handlers::deliverability::verify_feedback_loop),
        )
        .route(
            "/feedback-reports",
            get(handlers::deliverability::list_feedback_reports),
        )
        .route(
            "/feedback-reports/ingest",
            post(handlers::deliverability::ingest_feedback_report),
        )
        .route(
            "/dmarc/reports",
            get(handlers::deliverability::list_dmarc_reports),
        )
        .route("/dmarc/stats", get(handlers::deliverability::dmarc_stats))
        .route(
            "/dmarc/domains",
            get(handlers::deliverability::dmarc_domains),
        )
        .route("/domain-check", post(handlers::domain_check::domain_check))
        .route("/tools/self-test", post(handlers::self_test::self_test))
        // ---- Inbound (US5) ----
        .route(
            "/inbound-routes",
            get(handlers::inbound::list_routes).post(handlers::inbound::create_route),
        )
        .route(
            "/inbound-routes/:id",
            patch(handlers::inbound::update_route).delete(handlers::inbound::delete_route),
        )
        .route(
            "/inbound-routes/:id/test",
            post(handlers::inbound::test_route),
        )
        .route("/rspamd-results", get(handlers::inbound::list_rspamd))
        // ---- Monitoring (US6) ----
        .route(
            "/monitoring/accounts",
            get(handlers::monitoring::list_accounts).post(handlers::monitoring::create_account),
        )
        .route(
            "/monitoring/accounts/:id",
            axum::routing::delete(handlers::monitoring::delete_account),
        )
        .route(
            "/monitoring/accounts/:id/password",
            put(handlers::monitoring::set_password),
        )
        .route(
            "/monitoring/accounts/:id/verify",
            post(handlers::monitoring::verify_account),
        )
        .route(
            "/monitoring/probes",
            get(handlers::monitoring::list_probes).post(handlers::monitoring::send_probe),
        )
        .route(
            "/monitoring/probes/:id/raw",
            get(handlers::monitoring::probe_raw),
        )
        .route(
            "/monitoring/probes/:id/events",
            get(handlers::monitoring::probe_events),
        )
        // ---- Operations (US7) ----
        .route(
            "/dashboard/summary",
            get(handlers::operations::dashboard_summary),
        )
        .route(
            "/dashboard/stats",
            get(handlers::operations::dashboard_stats),
        )
        .route("/dashboard/activity", get(handlers::analytics::activity))
        .route("/queues", get(handlers::queues::list))
        .route("/queues/action", post(handlers::queues::action))
        .route("/queues/move", post(handlers::queue_move::start))
        .route("/queues/move/options", get(handlers::queue_move::options))
        .route("/queues/moves", get(handlers::queue_move::list))
        .route(
            "/queues/nodes/:node_id",
            axum::routing::delete(handlers::queues::forget_node),
        )
        .route("/queues/:name/errors", get(handlers::queues::errors))
        .route(
            "/service/restart",
            post(handlers::kumo_config::restart_service),
        )
        .route(
            "/global-settings",
            get(handlers::operations::get_global_settings)
                .put(handlers::operations::update_global_settings),
        )
        .route(
            "/global-settings/return-addresses",
            get(handlers::return_address::return_addresses),
        )
        .route(
            "/subject-classifications",
            get(handlers::operations::list_classifications)
                .post(handlers::operations::create_classification),
        )
        .route(
            "/subject-classifications/:id",
            axum::routing::delete(handlers::operations::delete_classification),
        )
        .route(
            "/event-processors",
            get(handlers::operations::list_event_processors)
                .post(handlers::operations::create_event_processor),
        )
        .route(
            "/event-processors/:id",
            axum::routing::delete(handlers::operations::delete_event_processor),
        )
        .route(
            "/event-processors/:id/test",
            post(handlers::operations::test_event_processor),
        )
        .route(
            "/retention",
            get(handlers::retention::list).put(handlers::retention::upsert),
        )
        .route("/retention/state", get(handlers::retention::state))
        .route("/retention/confirm", post(handlers::retention::confirm))
        .route("/retention/run", post(handlers::retention::run))
        .route(
            "/system-monitor",
            get(handlers::operations::get_monitor).put(handlers::operations::update_monitor),
        )
        .route(
            "/system-monitor/test",
            post(handlers::notifications::test_all),
        )
        .route(
            "/notification-channels",
            get(handlers::notifications::list).post(handlers::notifications::create),
        )
        .route(
            "/notification-channels/:id",
            axum::routing::put(handlers::notifications::update)
                .delete(handlers::notifications::delete),
        )
        .route(
            "/notification-channels/:id/test",
            post(handlers::notifications::test),
        )
        .route(
            "/acme/certificates",
            get(handlers::certificates::list).post(handlers::certificates::request),
        )
        .route(
            "/acme/certificates/:id",
            axum::routing::delete(handlers::certificates::delete),
        )
        .route(
            "/acme/certificates/:id/renew",
            post(handlers::certificates::renew),
        )
        .route(
            "/acme/account",
            get(handlers::certificates::account).put(handlers::certificates::save_account),
        )
        .route(
            "/dns-providers",
            get(handlers::certificates::dns_providers)
                .post(handlers::certificates::create_dns_provider),
        )
        .route(
            "/dns-providers/:id",
            axum::routing::delete(handlers::certificates::delete_dns_provider),
        )
        .route(
            "/dns-providers/:id/test",
            post(handlers::certificates::test_dns_provider),
        )
        .route("/tools/diagnose", post(handlers::operations::diagnose))
        .route("/tools/rbl-check", post(handlers::rbl::check))
        .route("/integrations", get(handlers::integrations::list))
        // ---- Injection API (US8) ----
        .route(
            "/injection-credentials",
            get(handlers::injection::list_credentials).post(handlers::injection::create_credential),
        )
        .route(
            "/injection-credentials/:id",
            axum::routing::delete(handlers::injection::delete_credential),
        )
        .route(
            "/injection-credentials/:id/password",
            put(handlers::injection::set_password),
        )
        .route(
            "/injection-credentials/:id/enabled",
            put(handlers::injection::set_enabled),
        )
        // 002-cluster-ha US6: operator-facing cluster health (read-only).
        .route(
            "/cluster/leader-health",
            get(handlers::cluster::leader_health),
        )
        .route("/cluster/status", get(handlers::cluster::cluster_status))
        .route("/cluster/services", get(handlers::node_services::list))
        .route("/cluster/database", get(handlers::database::list))
        .route("/cluster/valkey", get(handlers::valkey::list))
        .route("/cluster/proxy-routes", get(handlers::proxy_routes::list))
        .route("/cluster/buffer", get(handlers::cluster::cluster_buffer))
        // 003 US2: node self-registration (leader-only; RBAC cluster:write).
        .route(
            "/cluster/nodes/register",
            post(handlers::cluster::register_node),
        )
        // 008 per-node-identity: operator-managed listeners + egress identity.
        .route(
            "/cluster/nodes",
            get(handlers::cluster::list_node_identities),
        )
        .route(
            "/cluster/nodes/:node_id",
            get(handlers::cluster::get_node_identity),
        )
        .route(
            "/cluster/nodes/:node_id/proxy",
            put(handlers::cluster::set_node_proxy),
        )
        .route(
            "/cluster/nodes/:node_id/maintenance",
            put(handlers::maintenance::set_maintenance),
        )
        .route(
            "/cluster/deployments",
            get(handlers::maintenance::list_deployments),
        )
        .route(
            "/cluster/deployments/current",
            get(handlers::maintenance::current_deployment),
        )
        .route(
            "/cluster/deployments/:id/:action",
            post(handlers::maintenance::resolve_deployment),
        )
        .route("/metrics", get(handlers::cluster::metrics))
        // ---- Live events ----
        .route("/events/stream", get(routes::sse_stream));

    let app = Router::new()
        .merge(health_routes())
        .merge(injection)
        .route("/openapi.json", get(routes::openapi_json))
        .nest("/api/v1", api);

    // With `embed-ui` (release/deb + container builds), serve the embedded Vue
    // SPA for any path the routes above did not match, with an index.html
    // fallback for client-side routes. Without the feature the surface is
    // API-only and `GET /` returns 404.
    #[cfg(feature = "embed-ui")]
    let app = app.fallback(static_assets::static_handler);

    app.layer(axum::middleware::from_fn(key_audit::scope))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
