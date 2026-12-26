//! Health of background processing (spec 009 US4): the workers of every node and
//! what is waiting for them.

use std::fmt::Write as _;

use axum::extract::State;
use axum::Json;
use iris_core::{DomainResult, Permission, WorkerStatus};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::{AppState, Services};
use crate::StreamStatus;

struct Processing {
    workers: Vec<WorkerStatus>,
    streams: DomainResult<Vec<StreamStatus>>,
}

impl Processing {
    async fn load(svc: &Services) -> DomainResult<Self> {
        let (workers, streams) = tokio::join!(svc.worker_status.list(), svc.buffer_probe.streams());
        Ok(Self {
            workers: workers?,
            streams,
        })
    }

    fn healthy(&self) -> bool {
        self.streams.is_ok() && self.workers.iter().all(WorkerStatus::is_healthy)
    }
}

/// Whether every worker is doing its job, for the dashboard.
pub(crate) async fn healthy(svc: &Services) -> DomainResult<bool> {
    Ok(Processing::load(svc).await?.healthy())
}

/// Workers of every node, and what is waiting for them.
#[utoipa::path(get, path = "/api/v1/workers", responses(
    (status = 200, description = "`workers`, `streams`, `streams_error` and `healthy`; also when \
        the event store is unreachable, with the reason in `streams_error`"),
    (status = 403, description = "`worker-logs:read` is missing"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::WorkerLogsRead)?;
    let p = Processing::load(s.services()?).await?;
    let (streams, streams_error) = match &p.streams {
        Ok(streams) => (streams.as_slice(), None),
        Err(e) => (&[][..], Some(&e.message)),
    };
    Ok(Json(json!({ "data": {
        "workers": p.workers.iter().map(|w| json!({
            "node_id": w.node_id,
            "worker": w.worker,
            "state": w.state,
            "stalled": w.stalled,
            "heartbeat_at": w.heartbeat_at.to_rfc3339(),
            "last_success_at": w.last_success_at.map(|t| t.to_rfc3339()),
            "restarts": w.restarts,
            "last_error": w.last_error,
            "started_at": w.started_at.to_rfc3339(),
        })).collect::<Vec<_>>(),
        "streams": streams,
        "streams_error": streams_error,
        "healthy": p.healthy(),
    } })))
}

/// The same as Prometheus metrics. What cannot be read is left out, because the
/// other metrics must stay available then.
pub(crate) async fn metrics(svc: &Services) -> String {
    let (workers, streams, pending) = tokio::join!(
        svc.worker_status.list(),
        svc.buffer_probe.streams(),
        svc.worker_status.pending_suppression_syncs(),
    );
    let (workers, streams) = (workers.unwrap_or_default(), streams.unwrap_or_default());
    let mut out = Metrics::default();

    let labels = |w: &WorkerStatus| {
        format!(
            r#"node="{}",worker="{}""#,
            escape(&w.node_id),
            escape(&w.worker)
        )
    };
    out.family("iris_worker_up", "gauge", "1 if the worker is running.");
    for w in &workers {
        let up = w.state == "running" && !w.stalled;
        out.value("iris_worker_up", &labels(w), u8::from(up));
    }
    out.family(
        "iris_worker_restarts_total",
        "counter",
        "Restarts after a failure since the process started.",
    );
    for w in &workers {
        out.value("iris_worker_restarts_total", &labels(w), w.restarts);
    }

    let stream = |s: &StreamStatus| format!(r#"stream="{}""#, escape(&s.stream));
    out.family("iris_stream_waiting", "gauge", "Events not read yet.");
    for s in &streams {
        if let Some(waiting) = s.waiting {
            out.value("iris_stream_waiting", &stream(s), waiting);
        }
    }
    out.family(
        "iris_stream_unacknowledged",
        "gauge",
        "Events read but not stored yet.",
    );
    for s in &streams {
        out.value("iris_stream_unacknowledged", &stream(s), s.unacknowledged);
    }
    out.family(
        "iris_stream_oldest_age_seconds",
        "gauge",
        "Age of the oldest event that is not stored yet.",
    );
    for s in &streams {
        let age = s.oldest_age_secs.unwrap_or(0);
        out.value("iris_stream_oldest_age_seconds", &stream(s), age);
    }

    if let Ok(pending) = pending {
        let name = "iris_suppression_sync_pending";
        out.family(name, "gauge", "Suppression changes not yet enforced.");
        let _ = writeln!(out.0, "{name} {pending}");
    }
    out.0
}

/// Text in the Prometheus exposition format.
#[derive(Default)]
struct Metrics(String);

impl Metrics {
    // Writing to a string cannot fail.
    fn family(&mut self, name: &str, kind: &str, help: &str) {
        let _ = writeln!(self.0, "# HELP {name} {help}\n# TYPE {name} {kind}");
    }

    fn value(&mut self, name: &str, labels: &str, value: impl std::fmt::Display) {
        let _ = writeln!(self.0, "{name}{{{labels}}} {value}");
    }
}

fn escape(label: &str) -> String {
    label
        .replace('\\', r"\\")
        .replace('"', r#"\""#)
        .replace('\n', r"\n")
}
