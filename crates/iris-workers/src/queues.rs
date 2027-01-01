//! Runs on every node (spec 014): reports the queues of its KumoMTA, keeps the wanted
//! suspensions in force and carries out commands. KumoMTA's administration interface
//! listens only on the node itself.
//!
//! Reports are a job of their own: they take long when KumoMTA is busy, which is when
//! an operator needs commands to be carried out at once.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use futures::future::join_all;
use iris_core::queue::{NodeQueue, QueueCommand, QueueCommandKind, WantedSuspension};
use iris_core::{DomainError, DomainResult, NodeQueueRepository};
use iris_mta::{ActiveSuspension, MtaAdapter, MtaCommand, QueueInfo, QueueSample};
use tokio::time::Instant;

use crate::Job;

const EVERY: Duration = Duration::from_secs(1);
const SUSPENSIONS_EVERY: Duration = Duration::from_secs(3);
const REPORT_EVERY: Duration = Duration::from_secs(20);
/// Long enough for KumoMTA to have carried out a command.
const REPORT_AFTER_COMMAND: Duration = Duration::from_secs(3);
/// KumoMTA would end a suspension silently; Iris ends it before and retries the mail.
const EXTRA_SECS: u64 = 60;
/// Age and next attempt are looked up for the largest queues each time, and for some of
/// the others in turn: old mail is often in small queues.
const SAMPLED_LARGEST: usize = 30;
const SAMPLED_OTHERS: usize = 20;
const SAMPLE_VALID: Duration = Duration::from_secs(600);
const SAMPLED_MESSAGES: u32 = 100;
const SAMPLED_AT_ONCE: usize = 5;
/// The remaining queues are reported without age then.
const SAMPLING_TIME: Duration = Duration::from_secs(5);
const COMMANDS_PER_RUN: usize = 20;

/// When something is to be done next.
#[derive(Debug)]
struct Due(Mutex<Instant>);

impl Due {
    fn now() -> Self {
        Self(Mutex::new(Instant::now()))
    }

    /// Whether it is time. If so, the next time is `every` later.
    fn take(&self, every: Duration) -> bool {
        let mut due = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let is_due = *due <= now;
        if is_due {
            *due = now + every;
        }
        is_due
    }

    fn at_the_latest(&self, at: Instant) {
        let mut due = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *due = at.min(*due);
    }
}

/// Carries out commands and keeps suspensions in force.
pub struct QueueJob {
    repo: Arc<dyn NodeQueueRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: String,
    suspensions: Due,
    report: Arc<Due>,
}

/// Reports the queues.
pub struct QueueReportJob {
    repo: Arc<dyn NodeQueueRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: String,
    due: Arc<Due>,
    ages: Mutex<Ages>,
}

impl std::fmt::Debug for QueueJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueJob")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for QueueReportJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueReportJob")
            .field("node_id", &self.node_id)
            .finish_non_exhaustive()
    }
}

/// The two jobs of a node. The report comes soon after a command.
#[must_use]
pub fn queue_jobs(
    repo: Arc<dyn NodeQueueRepository>,
    mta: Arc<dyn MtaAdapter>,
    node_id: impl Into<String>,
) -> (QueueJob, QueueReportJob) {
    let node_id = node_id.into();
    let due = Arc::new(Due::now());
    let job = QueueJob {
        repo: repo.clone(),
        mta: mta.clone(),
        node_id: node_id.clone(),
        suspensions: Due::now(),
        report: due.clone(),
    };
    let report = QueueReportJob {
        repo,
        mta,
        node_id,
        due,
        ages: Mutex::default(),
    };
    (job, report)
}

/// What was found in queues, and when.
type Ages = HashMap<String, (Instant, QueueSample)>;

/// Queues whose suspension could not be brought in line, and why.
type Failures = Vec<(String, DomainError)>;

impl QueueJob {
    /// Makes KumoMTA's suspensions equal to the wanted ones. Those of others stay. What
    /// fails for one queue does not keep the others waiting.
    async fn sync_suspensions(&self) -> DomainResult<Failures> {
        let wanted = self.repo.wanted(&self.node_id).await?;
        let active = self.mta.suspensions().await?;
        let mut failures = Failures::new();
        for want in &wanted {
            let known = |s: &ActiveSuspension| s.own.as_ref().is_some_and(|(id, _)| *id == want.id);
            if !active.iter().any(known) {
                if let Err(e) = self.suspend(want).await {
                    failures.push((want.queue.clone(), e));
                }
            }
        }
        for suspension in &active {
            let Some((_, queue)) = &suspension.own else {
                continue;
            };
            // If it is still wanted under another id, KumoMTA has replaced it just now.
            if !wanted.iter().any(|w| w.queue == *queue) {
                if let Err(e) = self.end(&suspension.id, queue).await {
                    failures.push((queue.clone(), e));
                }
            }
        }
        for (queue, e) in &failures {
            tracing::warn!(queue, error = %e, "suspension not brought in line; trying again");
        }
        Ok(failures)
    }

    async fn end(&self, id: &str, queue: &str) -> DomainResult<()> {
        self.mta
            .execute(MtaCommand::CancelSuspension(id.into()))
            .await?;
        tracing::info!(queue, "suspension is over");
        self.retry_held(queue).await;
        Ok(())
    }

    /// Held messages would otherwise wait for their next regular attempt. They still do if
    /// this fails.
    async fn retry_held(&self, queue: &str) {
        if let Err(e) = self.retry(queue).await {
            tracing::warn!(queue, error = %e, "held mail waits for its next regular attempt");
        }
    }

    /// As [`Self::sync_suspensions`], failing if it does for this queue.
    async fn sync_for(&self, queue: &str) -> DomainResult<()> {
        let failures = self.sync_suspensions().await;
        let failed = match failures {
            Ok(failures) => failures.into_iter().find(|(q, _)| q == queue).map(|f| f.1),
            Err(e) => Some(e),
        };
        failed.map_or(Ok(()), |mut e| {
            e.message = format!("{}; Iris keeps trying", e.message);
            Err(e)
        })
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

    async fn retry(&self, queue: &str) -> DomainResult<String> {
        self.mta.execute(MtaCommand::RetryQueue(queue.into())).await
    }

    async fn run(&self, command: &QueueCommand) -> DomainResult<String> {
        let queue = command.queue.clone();
        match command.kind {
            QueueCommandKind::Suspend => {
                self.sync_for(&queue).await?;
                Ok("suspended".into())
            }
            QueueCommandKind::Resume => {
                self.sync_for(&queue).await?;
                // Those that were made elsewhere.
                let result = self.mta.execute(MtaCommand::ResumeQueue(queue)).await?;
                self.retry_held(&command.queue).await;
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
            QueueCommandKind::Move => self.move_mail(command).await,
        }
    }

    /// Counts the waiting mail and asks KumoMTA to move it (spec 052). KumoMTA answers
    /// before it has moved anything; what arrived is counted from its log.
    async fn move_mail(&self, command: &QueueCommand) -> DomainResult<String> {
        let order = command
            .order
            .clone()
            .ok_or_else(|| DomainError::internal("a move without its order"))?;
        let queues = self.mta.list_queues().await?;
        let with_mail = || queues.iter().filter(|q| q.messages > 0);
        let others = with_mail().map(|q| q.name.as_str());
        if let Some(why) = iris_core::queue_move::why_not_movable(&order.queue, others) {
            return Err(DomainError::conflict(why));
        }
        let found = with_mail().find(|q| q.name == order.queue);
        let found = found.map_or(0, |q| i64::try_from(q.messages).unwrap_or(i64::MAX));
        let count = iris_core::queue_move::NodeCount { found }.encode();
        if found > 0 {
            let moved = self.mta.execute(MtaCommand::MoveQueue(order.clone())).await;
            // KumoMTA can have taken the request all the same.
            moved.map_err(|mut e| {
                e.message = format!(
                    "{count}; the request to KumoMTA failed, so it is not known whether \
                     mail moved: {}",
                    e.message
                );
                e
            })?;
        }
        tracing::info!(queue = order.queue, target = order.target, found, "moved");
        Ok(count)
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
}

impl QueueReportJob {
    /// Largest first. A queue that cannot be looked at is left out.
    async fn samples(&self, names: &[String]) -> Vec<(String, QueueSample)> {
        let end = Instant::now() + SAMPLING_TIME;
        let mut samples = Vec::with_capacity(names.len());
        for names in names.chunks(SAMPLED_AT_ONCE) {
            let looks = names
                .iter()
                .map(|name| self.mta.inspect_queue(name, SAMPLED_MESSAGES));
            let Ok(found) = tokio::time::timeout_at(end, join_all(looks)).await else {
                tracing::debug!("KumoMTA is slow: some queues are reported without age");
                break;
            };
            let found = names.iter().zip(found);
            samples.extend(found.filter_map(|(name, s)| Some((name.clone(), s.ok()??))));
        }
        samples
    }

    fn ages(&self) -> Ages {
        let ages = self.ages.lock().unwrap_or_else(PoisonError::into_inner);
        ages.clone()
    }

    /// What is known about the queues now, after looking at some of them.
    async fn look(&self, queues: &[QueueInfo]) -> Ages {
        let now = Instant::now();
        let known = self.ages();
        let (largest, others) = queues.split_at(queues.len().min(SAMPLED_LARGEST));
        let mut others: Vec<_> = others.iter().collect();
        others.sort_by_key(|q| known.get(&q.name).map(|(at, _)| *at));
        let names: Vec<String> = largest
            .iter()
            .chain(others.into_iter().take(SAMPLED_OTHERS))
            .map(|q| q.name.clone())
            .collect();
        let fresh = self.samples(&names).await;
        let present: HashSet<&str> = queues.iter().map(|q| q.name.as_str()).collect();
        let still_valid = known.into_iter().filter_map(|(name, (at, sample))| {
            let keep = present.contains(name.as_str()) && now - at < SAMPLE_VALID;
            // The next attempt was made in the meantime, perhaps.
            let sample = QueueSample {
                next_attempt_at: None,
                ..sample
            };
            keep.then_some((name, (at, sample)))
        });
        let ages: Ages = still_valid
            .chain(fresh.into_iter().map(|(name, s)| (name, (now, s))))
            .collect();
        *self.ages.lock().unwrap_or_else(PoisonError::into_inner) = ages.clone();
        ages
    }

    async fn queues(&self) -> DomainResult<(Vec<NodeQueue>, Option<i64>)> {
        // Largest first.
        let queues = self.mta.list_queues().await?;
        let queues: Vec<_> = queues.into_iter().filter(|q| q.messages > 0).collect();
        let active = self.mta.suspensions().await?;
        let ages = self.look(&queues).await;
        // The queues are of use without it.
        let count = self.mta.message_count().await.ok();
        let count = count.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        let queues = queues
            .into_iter()
            .map(|q| {
                let sample = ages.get(&q.name).map(|(_, s)| *s).unwrap_or_default();
                NodeQueue {
                    suspended: active.iter().any(|s| s.covers(&q.name)),
                    messages: i64::try_from(q.messages).unwrap_or(i64::MAX),
                    queue: q.name,
                    oldest_at: sample.oldest_at,
                    next_attempt_at: sample.next_attempt_at,
                }
            })
            .collect();
        Ok((queues, count))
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
        if self.run_commands().await? {
            self.report
                .at_the_latest(Instant::now() + REPORT_AFTER_COMMAND);
        }
        if self.suspensions.take(SUSPENSIONS_EVERY) {
            if let Err(e) = self.sync_suspensions().await {
                tracing::debug!("suspensions not compared: {e}");
            }
        }
        Ok(())
    }
}

#[async_trait]
impl Job for QueueReportJob {
    fn name(&self) -> String {
        "queue_report".into()
    }

    fn interval(&self) -> Duration {
        EVERY
    }

    /// Fails only if the database does, as for [`QueueJob`].
    async fn tick(&self) -> DomainResult<()> {
        if !self.due.take(REPORT_EVERY) {
            return Ok(());
        }
        match self.queues().await {
            Ok((queues, count)) => self.repo.report(&self.node_id, &queues, count).await,
            Err(e) => self.repo.report_error(&self.node_id, &e.message).await,
        }
    }
}
