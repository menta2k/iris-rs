//! The `service-control` worker (US7): consume queue + service command streams,
//! execute them against the [`MtaAdapter`], and audit each action. The execution
//! step is factored into [`ServiceController`] for testing.

use std::sync::Arc;

use async_trait::async_trait;
use iris_core::{AuditRepository, DomainError, DomainResult, NewAuditEntry};
use iris_mta::{MtaAdapter, MtaCommand};
use iris_redis::Consumer;
use serde_json::Value;

use crate::{Worker, WorkerContext};

/// Parses a command envelope, executes it, and writes an audit entry.
pub struct ServiceController {
    mta: Arc<dyn MtaAdapter>,
    audit: Arc<dyn AuditRepository>,
}

impl std::fmt::Debug for ServiceController {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceController").finish_non_exhaustive()
    }
}

impl ServiceController {
    #[must_use]
    pub fn new(mta: Arc<dyn MtaAdapter>, audit: Arc<dyn AuditRepository>) -> Self {
        Self { mta, audit }
    }

    /// Parse + execute one command `{ "command": "...", "queue": "..." }`.
    ///
    /// # Errors
    /// Validation error for an unknown command; propagates MTA + audit errors.
    pub async fn handle(&self, value: &Value) -> DomainResult<String> {
        let command = value
            .get("command")
            .and_then(Value::as_str)
            .ok_or_else(|| DomainError::validation("missing command"))?;
        let queue = || {
            value
                .get("queue")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let cmd = match command {
            "suspend_queue" => MtaCommand::SuspendQueue(queue()),
            "resume_queue" => MtaCommand::ResumeQueue(queue()),
            "bounce_queue" => MtaCommand::BounceQueue(queue()),
            "restart_service" => MtaCommand::RestartService,
            other => return Err(DomainError::validation(format!("unknown command: {other}"))),
        };
        let summary = self.mta.execute(cmd).await?;
        self.audit
            .record(NewAuditEntry {
                actor_user_id: None,
                actor_email: value
                    .get("actor")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                action: format!("service-control:{command}"),
                target_type: Some("queue".to_string()),
                target_id: value
                    .get("queue")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                success: true,
                detail: serde_json::json!({ "summary": summary }),
                request_id: None,
            })
            .await?;
        Ok(summary)
    }
}

/// Supervised worker over the `iris.service.commands` stream.
pub struct ServiceControlWorker {
    consumer: Consumer,
    controller: ServiceController,
}

impl std::fmt::Debug for ServiceControlWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceControlWorker")
            .finish_non_exhaustive()
    }
}

impl ServiceControlWorker {
    #[must_use]
    pub fn new(consumer: Consumer, controller: ServiceController) -> Self {
        Self {
            consumer,
            controller,
        }
    }
}

#[async_trait]
impl Worker for ServiceControlWorker {
    fn name(&self) -> String {
        "service-control".to_string()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            let batch = self.consumer.read(32, 5_000).await?;
            let mut done = Vec::with_capacity(batch.len());
            for msg in batch {
                if let Some(raw) = msg.fields.get("command") {
                    match serde_json::from_str::<Value>(raw) {
                        Ok(v) => {
                            if let Err(e) = self.controller.handle(&v).await {
                                tracing::warn!(id = %msg.id, "service command failed: {e}");
                            }
                        }
                        Err(e) => tracing::warn!(id = %msg.id, "bad command json: {e}"),
                    }
                }
                done.push(msg.id);
            }
            self.consumer.ack(&done).await?;
        }
    }
}
