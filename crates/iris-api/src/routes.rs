//! Foundational routes: health, the OpenAPI document, and the SSE live stream.
//! Domain handlers are added per user story and mounted under `/api/v1`.

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::IntoResponse;
use axum::Json;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use utoipa::OpenApi;

use crate::state::AppState;

mod admin_contract;
use admin_contract::AdminContract;

/// Liveness probe.
#[utoipa::path(get, path = "/health", responses((status = 200, description = "Service is up")))]
pub async fn health() -> &'static str {
    "ok"
}

/// The generated OpenAPI document.
#[derive(Debug, OpenApi)]
#[openapi(
    info(title = "iris-rs Admin API", version = "0.1.0"),
    modifiers(&AdminContract),
    paths(
        health,
        crate::handlers::api_keys::list_own,
        crate::handlers::api_keys::create_own,
        crate::handlers::api_keys::delete_own,
        crate::handlers::api_keys::list_of_user,
        crate::handlers::api_keys::delete_of_user,
        crate::handlers::workers::list,
        crate::handlers::integrations::list,
        crate::handlers::injection::inject,
        crate::handlers::greenarrow::send,
        crate::handlers::greenarrow::inject,
        crate::handlers::kumo_config::service_control,
        crate::handlers::kumo_config::preview,
        crate::handlers::kumo_config::apply,
        crate::handlers::config_versions::list,
        crate::handlers::config_versions::get,
        crate::handlers::config_versions::diff,
        crate::handlers::config_versions::restore_plan,
        crate::handlers::config_versions::restore,
        crate::handlers::rbl::check,
        crate::handlers::retention::list,
        crate::handlers::retention::upsert,
        crate::handlers::retention::state,
        crate::handlers::retention::confirm,
        crate::handlers::retention::run,
        crate::handlers::notifications::list,
        crate::handlers::notifications::create,
        crate::handlers::notifications::update,
        crate::handlers::notifications::delete,
        crate::handlers::notifications::test,
        crate::handlers::notifications::test_all,
        crate::handlers::certificates::list,
        crate::handlers::certificates::request,
        crate::handlers::certificates::renew,
        crate::handlers::certificates::delete,
        crate::handlers::certificates::account,
        crate::handlers::certificates::save_account,
        crate::handlers::certificates::dns_providers,
        crate::handlers::certificates::create_dns_provider,
        crate::handlers::certificates::delete_dns_provider,
        crate::handlers::certificates::test_dns_provider,
        crate::handlers::analytics::providers,
        crate::handlers::analytics::sources,
        crate::handlers::analytics::routing_rules,
        crate::handlers::analytics::timeline,
        crate::handlers::analytics::activity,
        crate::handlers::analytics::reasons,
        crate::handlers::maintenance::set_maintenance,
        crate::handlers::domains::health,
        crate::handlers::domains::check,
        crate::handlers::domains::changes,
        crate::handlers::domains::start,
        crate::handlers::domains::switch,
        crate::handlers::domains::end,
        crate::handlers::warmup::list,
        crate::handlers::warmup::create,
        crate::handlers::warmup::update,
        crate::handlers::warmup::delete,
        crate::handlers::warmup::start,
        crate::handlers::warmup::pause,
        crate::handlers::warmup::resume,
        crate::handlers::warmup::events,
        crate::handlers::warmup::plan,
        crate::handlers::warmup::stats,
        crate::handlers::simulator::run,
        crate::handlers::simulator::list,
        crate::handlers::simulator::create,
        crate::handlers::simulator::update,
        crate::handlers::simulator::delete,
        crate::handlers::simulator::run_tests,
        crate::handlers::sending_ips::list,
        crate::handlers::sending_ips::get,
        crate::handlers::sending_limits::get,
        crate::handlers::sending_ips::check,
        crate::handlers::alerts::kinds,
        crate::handlers::alerts::list_rules,
        crate::handlers::alerts::create_rule,
        crate::handlers::alerts::update_rule,
        crate::handlers::alerts::delete_rule,
        crate::handlers::alerts::list_incidents,
        crate::handlers::alerts::get_incident,
        crate::handlers::alerts::acknowledge,
        crate::handlers::alerts::add_note,
        crate::handlers::alerts::list_silences,
        crate::handlers::alerts::create_silence,
        crate::handlers::alerts::end_silence,
        crate::handlers::alerts::summary,
        crate::handlers::bounce_rules::list,
        crate::handlers::bounce_rules::create,
        crate::handlers::bounce_rules::update,
        crate::handlers::bounce_rules::delete,
        crate::handlers::bounce_rules::reorder,
        crate::handlers::bounce_rules::test,
        crate::handlers::bounce_rules::preview,
        crate::handlers::onboarding::list,
        crate::handlers::onboarding::start,
        crate::handlers::onboarding::get,
        crate::handlers::onboarding::choose,
        crate::handlers::onboarding::simulate_domain,
        crate::handlers::onboarding::activate,
        crate::handlers::onboarding::abandon,
        crate::handlers::onboarding_test::send,
        crate::handlers::onboarding_test::list,
        crate::handlers::suppression_causes::list,
        crate::handlers::suppression_causes::events,
        crate::handlers::suppression_causes::update,
        crate::handlers::suppressions::list,
        crate::handlers::suppressions::lookup,
        crate::handlers::suppressions::create,
        crate::handlers::suppressions::delete,
        crate::handlers::suppressions::import,
        crate::handlers::suppressions::export,
        crate::handlers::maintenance::traffic,
        crate::handlers::maintenance::current_deployment,
        crate::handlers::maintenance::list_deployments,
        crate::handlers::maintenance::resolve_deployment,
        crate::handlers::node_services::list,
        crate::handlers::database::list,
        crate::handlers::valkey::list,
        crate::handlers::proxy_routes::list,
        crate::handlers::queues::list,
        crate::handlers::queues::errors,
        crate::handlers::queues::action,
        crate::handlers::queues::forget_node,
        crate::handlers::queue_move::options,
        crate::handlers::queue_move::start,
        crate::handlers::queue_move::list,
        crate::handlers::messages::search,
        crate::handlers::messages::timeline,
        crate::handlers::investigation::investigation,
        crate::handlers::investigation::filters,
        crate::handlers::inbound::test_route,
        crate::handlers::messages::storage_estimate,
        crate::handlers::operations::get_global_settings,
        crate::handlers::operations::update_global_settings,
        crate::handlers::return_address::return_addresses,
        crate::handlers::default_route::get_default_route,
        crate::handlers::default_route::set_default_route,
    )
)]
pub struct ApiDoc;

/// Serve the OpenAPI document as JSON.
pub async fn openapi_json() -> impl IntoResponse {
    Json(ApiDoc::openapi())
}

/// Authenticated mail updates. The broadcast bus also carries service controls.
pub async fn sse_stream(
    State(state): State<AppState>,
    user: crate::auth::AuthUser,
) -> Result<impl IntoResponse, crate::error::ApiError> {
    user.require(iris_core::Permission::MailRead)?;
    let rx = state.events.subscribe();
    let stream = BroadcastStream::new(rx)
        .filter_map(Result::ok)
        .filter(|msg| {
            serde_json::from_str::<serde_json::Value>(msg)
                .is_ok_and(|event| event["topic"] == "mail")
        })
        .map(|msg| Ok::<Event, std::convert::Infallible>(Event::default().data(msg)));
    // Flush headers through buffering proxies even when the mail queue is idle.
    let ready = tokio_stream::once(Ok(Event::default().comment("connected")));
    Ok(Sse::new(ready.chain(stream)).keep_alive(KeepAlive::default()))
}
