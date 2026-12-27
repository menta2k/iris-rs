//! Runs on every node (spec 014): reports the queues of its KumoMTA, keeps the wanted
//! suspensions in force and carries out commands. KumoMTA's administration interface
//! listens only on the node itself.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use iris_core::queue::{NodeQueue, QueueCommand, QueueCommandKind, WantedSuspension};
use iris_core::{DomainError, DomainResult, NodeQueueRepository};
use iris_mta::{ActiveSuspension, MtaAdapter, MtaCommand, QueueSample};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::Job;

const EVERY: Duration = Duration::from_secs(1);
const SUSPENSIONS_EVERY: Duration = Duration::from_secs(3);
const REPORT_EVERY: Duration = Duration::from_secs(20);
/// Long enough for KumoMTA to have carried out a command.
const REPORT_AFTER_COMMAND: Duration = Duration::from_secs(3);
/// KumoMTA would end a suspension silently; Iris ends it before and retries the mail.
const EXTRA_SECS: u64 = 60;
/// Age and next attempt are looked up for the largest queues only.
const SAMPLED_QUEUES: usize = 50;
const SAMPLED_MESSAGES: u32 = 100;
const COMMANDS_PER_RUN: usize = 20;

#[derive(Debug)]
struct Due {
    suspensions: Instant,
    report: Instant,
}

pub struct QueueJob {
    repo: Arc<dyn NodeQueueRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: String,
    due: Mutex<Due>,
}

impl std::fmt::Debug for QueueJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueJob")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

impl QueueJob {
    #[must_use]
    pub fn new(
        repo: Arc<dyn NodeQueueRepository>,
        mta: Arc<dyn MtaAdapter>,
        node_id: impl Into<String>,
    ) -> Self {
        let now = Instant::now();
        Self {
            repo,
            mta,
            node_id: node_id.into(),
            due: Mutex::new(Due {
                suspensions: now,
                report: now,
            }),
        }
    }

    /// Makes KumoMTA's suspensions equal to the wanted ones. Those of others stay.
    async fn sync_suspensions(&self) -> DomainResult<()> {
        let wanted = self.repo.wanted(&self.node_id).await?;
        let active = self.mta.suspensions().await?;
        for want in &wanted {
            let known = |s: &ActiveSuspension| s.own.as_ref().is_some_and(|(id, _)| *id == want.id);
            if !active.iter().any(known) {
                self.suspend(want).await?;
            }
        }
        for suspension in &active {
            let Some((_, queue)) = &suspension.own else {
                continue;
            };
            // If it is still wanted under another id, KumoMTA has replaced it just now.
            if !wanted.iter().any(|w| w.queue == *queue) {
                let cancel = MtaCommand::CancelSuspension(suspension.id.clone());
                self.mta.execute(cancel).await?;
                self.retry(queue).await?;
                tracing::info!(queue, "suspension is over");
            }
        }
        Ok(())
    }

    async fn suspend(&self, want: &WantedSuspension) -> DomainResult<()> {
        let secs = want.until.map(|until| {
            let left = (until - Utc::now()).num_seconds();
            u64::try_from(left).unwrap_or(0) + EXTRA_SECS
        });
        let command = MtaCommand::SuspendQueue {
            queue: want.queue.clone(),
            id: want.id,
            secs,
        };
        self.mta.execute(command).await?;
        tracing::info!(queue = want.queue, "suspended");
        Ok(())
    }

    /// Held messages would otherwise wait for their next regular attempt.
    async fn retry(&self, queue: &str) -> DomainResult<String> {
        self.mta.execute(MtaCommand::RetryQueue(queue.into())).await
    }

    async fn run(&self, command: &QueueCommand) -> DomainResult<String> {
        let queue = command.queue.clone();
        match command.kind {
            QueueCommandKind::Suspend => {
                self.sync_suspensions().await?;
                Ok("suspended".into())
            }
            QueueCommandKind::Resume => {
                let result = self.mta.execute(MtaCommand::ResumeQueue(queue)).await?;
                self.retry(&command.queue).await?;
                Ok(result)
            }
            QueueCommandKind::Bounce => self.mta.execute(MtaCommand::BounceQueue(queue)).await,
            QueueCommandKind::Retry => {
                let active = self.mta.suspensions().await?;
                if active.iter().any(|s| s.covers(&queue)) {
                    return Err(DomainError::conflict("the queue is suspended: resume it"));
                }
                self.retry(&queue).await
            }
        }
    }

    /// Whether there was a command.
    async fn run_commands(&self) -> DomainResult<bool> {
        for n in 0..COMMANDS_PER_RUN {
            let Some(command) = self.repo.claim(&self.node_id).await? else {
                return Ok(n > 0);
            };
            let result = self.run(&command).await;
            let (done, text) = match result {
                Ok(text) => (true, text),
                Err(e) => (false, e.message),
            };
            self.repo.finish(command.id, done, &text).await?;
        }
        Ok(true)
    }

    async fn queues(&self) -> DomainResult<Vec<NodeQueue>> {
        let queues = self.mta.list_queues().await?;
        let active = self.mta.suspensions().await?;
        let mut found = Vec::with_capacity(queues.len());
        // Largest first.
        for (n, q) in queues.into_iter().filter(|q| q.messages > 0).enumerate() {
            let sample = if n < SAMPLED_QUEUES {
                self.mta.inspect_queue(&q.name, SAMPLED_MESSAGES).await?
            } else {
                None
            };
            let QueueSample {
                oldest_at,
                next_attempt_at,
            } = sample.unwrap_or_default();
            found.push(NodeQueue {
                suspended: active.iter().any(|s| s.covers(&q.name)),
                messages: i64::try_from(q.messages).unwrap_or(i64::MAX),
                queue: q.name,
                oldest_at,
                next_attempt_at,
            });
        }
        Ok(found)
    }
}

#[async_trait]
impl Job for QueueJob {
    fn name(&self) -> String {
        "queues".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    /// Fails only if the database does. A KumoMTA that does not answer is reported on
    /// the page, not as an error of the worker.
    async fn tick(&self) -> DomainResult<()> {
        let mut due = self.due.lock().await;
        if self.run_commands().await? {
            due.report = due.report.min(Instant::now() + REPORT_AFTER_COMMAND);
        }
        if due.suspensions <= Instant::now() {
            if let Err(e) = self.sync_suspensions().await {
                tracing::debug!("suspensions not compared: {e}");
            }
            due.suspensions = Instant::now() + SUSPENSIONS_EVERY;
        }
        if due.report <= Instant::now() {
            match self.queues().await {
                Ok(queues) => self.repo.report(&self.node_id, &queues).await?,
                Err(e) => self.repo.report_error(&self.node_id, &e.message).await?,
            }
            due.report = Instant::now() + REPORT_EVERY;
        }
        Ok(())
    }
}
