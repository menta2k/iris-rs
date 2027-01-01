//! Spec 014: the queue worker of a node.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{Duration, Utc};
use iris_core::queue::{
    NodeQueue, NodeQueueRepository, QueueCommand, QueueCommandKind, WantedSuspension,
};
use iris_core::{DomainError, DomainResult, RenderedPolicy};
use iris_mta::{ActiveSuspension, ApplyOutcome, MtaAdapter, MtaCommand, QueueInfo, QueueSample};
use iris_workers::{queue_jobs, Job, QueueJob, QueueReportJob};
use uuid::Uuid;

#[derive(Default)]
struct Repo {
    wanted: Mutex<Vec<WantedSuspension>>,
    commands: Mutex<Vec<QueueCommand>>,
    finished: Mutex<Vec<(bool, String)>>,
    reports: Mutex<Vec<Result<Vec<NodeQueue>, String>>>,
}

#[async_trait]
impl NodeQueueRepository for Repo {
    async fn report(&self, _: &str, queues: &[NodeQueue], _: Option<i64>) -> DomainResult<()> {
        self.reports.lock().unwrap().push(Ok(queues.to_vec()));
        Ok(())
    }
    async fn report_error(&self, _: &str, error: &str) -> DomainResult<()> {
        self.reports.lock().unwrap().push(Err(error.into()));
        Ok(())
    }
    async fn wanted(&self, _: &str) -> DomainResult<Vec<WantedSuspension>> {
        Ok(self.wanted.lock().unwrap().clone())
    }
    async fn claim(&self, _: &str) -> DomainResult<Option<QueueCommand>> {
        Ok(self.commands.lock().unwrap().pop())
    }
    async fn finish(&self, _: Uuid, done: bool, result: &str) -> DomainResult<()> {
        self.finished.lock().unwrap().push((done, result.into()));
        Ok(())
    }
}

/// Behaves like KumoMTA: one suspension per queue, lost at a restart.
#[derive(Default)]
struct Mta {
    active: Mutex<Vec<ActiveSuspension>>,
    calls: Mutex<Vec<String>>,
    down: Mutex<bool>,
    /// It does not answer for this queue.
    stuck: Mutex<Option<String>>,
    many: Mutex<usize>,
    /// Queues as KumoMTA lists them, if given.
    queues: Mutex<Option<Vec<(String, u64)>>>,
}

#[async_trait]
impl MtaAdapter for Mta {
    async fn apply_config(&self, _: &RenderedPolicy, _: bool) -> DomainResult<ApplyOutcome> {
        Err(DomainError::internal("unused"))
    }
    async fn list_queues(&self) -> DomainResult<Vec<QueueInfo>> {
        if *self.down.lock().unwrap() {
            return Err(DomainError::dependency("refused"));
        }
        let queue = |name: &str, messages| QueueInfo {
            name: name.into(),
            messages,
            status: "active".into(),
        };
        if let Some(queues) = &*self.queues.lock().unwrap() {
            return Ok(queues.iter().map(|(n, m)| queue(n, *m)).collect());
        }
        let many = *self.many.lock().unwrap();
        if many > 0 {
            return Ok((0..many).map(|i| queue(&format!("q{i}"), 1)).collect());
        }
        Ok(vec![queue("a", 9), queue("b", 1), queue("empty", 0)])
    }
    async fn inspect_queue(&self, queue: &str, _: u32) -> DomainResult<Option<QueueSample>> {
        if self.is_stuck(queue) {
            std::future::pending::<()>().await;
        }
        Ok(Some(QueueSample {
            oldest_at: Some(Utc::now()),
            next_attempt_at: None,
        }))
    }
    async fn suspensions(&self) -> DomainResult<Vec<ActiveSuspension>> {
        Ok(self.active.lock().unwrap().clone())
    }
    async fn execute(&self, command: MtaCommand) -> DomainResult<String> {
        let mut active = self.active.lock().unwrap();
        let call = match command {
            MtaCommand::SuspendQueue { queue, .. } if self.is_stuck(&queue) => {
                return Err(DomainError::dependency("no answer"));
            }
            MtaCommand::SuspendQueue { queue, id, secs } => {
                active.retain(|s| !s.is_for(&queue));
                active.push(ActiveSuspension::of_iris(id.to_string(), id, &queue));
                format!("suspend {queue} {secs:?}")
            }
            MtaCommand::CancelSuspension(id) => {
                active.retain(|s| s.id != id);
                "cancel".into()
            }
            MtaCommand::ResumeQueue(q) => {
                active.retain(|s| !s.is_for(&q));
                format!("resume {q}")
            }
            MtaCommand::MoveQueue(order) if self.is_stuck(&order.queue) => {
                return Err(DomainError::dependency("no answer"));
            }
            MtaCommand::MoveQueue(order) => {
                format!("move {} to {}", order.queue, order.target)
            }
            MtaCommand::RetryQueue(q) => format!("retry {q}"),
            MtaCommand::BounceQueue(q) => format!("bounce {q}"),
            other => format!("{other:?}"),
        };
        self.calls.lock().unwrap().push(call.clone());
        Ok(call)
    }
}

impl Mta {
    fn is_stuck(&self, queue: &str) -> bool {
        self.stuck.lock().unwrap().as_deref() == Some(queue)
    }
}

struct Jobs(QueueJob, QueueReportJob);

impl Jobs {
    async fn tick(&self) -> DomainResult<()> {
        self.0.tick().await?;
        self.1.tick().await
    }
}

fn setup() -> (Arc<Repo>, Arc<Mta>, Jobs) {
    let (repo, mta) = (Arc::new(Repo::default()), Arc::new(Mta::default()));
    let (job, report) = queue_jobs(repo.clone(), mta.clone(), "n1");
    (repo, mta, Jobs(job, report))
}

fn want(queue: &str, minutes: Option<i64>) -> WantedSuspension {
    WantedSuspension {
        id: Uuid::new_v4(),
        queue: queue.into(),
        until: minutes.map(|m| Utc::now() + Duration::minutes(m)),
    }
}

/// Long enough for everything that is due from time to time.
async fn later(job: &Jobs) {
    tokio::time::advance(std::time::Duration::from_secs(21)).await;
    job.tick().await.unwrap();
}

fn calls(mta: &Mta) -> Vec<String> {
    std::mem::take(&mut mta.calls.lock().unwrap())
}

#[tokio::test(start_paused = true)]
async fn wanted_suspensions_are_kept_in_force() {
    let (repo, mta, job) = setup();
    *repo.wanted.lock().unwrap() = vec![want("a", None)];
    job.tick().await.unwrap();
    assert_eq!(calls(&mta), ["suspend a None"]);
    later(&job).await;
    assert!(calls(&mta).is_empty(), "nothing to do");
    mta.active.lock().unwrap().clear(); // KumoMTA was restarted
    later(&job).await;
    assert_eq!(calls(&mta), ["suspend a None"]);
    // A new end has a new id.
    *repo.wanted.lock().unwrap() = vec![want("a", Some(10))];
    later(&job).await;
    let done = calls(&mta);
    assert!(
        done.len() == 1 && done[0].starts_with("suspend a Some(6"),
        "{done:?}"
    );
    repo.wanted.lock().unwrap().clear();
    later(&job).await;
    assert_eq!(
        calls(&mta),
        ["cancel", "retry a"],
        "held mail is sent at once"
    );
}

#[tokio::test(start_paused = true)]
async fn suspensions_of_others_are_left_alone() {
    let (_, mta, job) = setup();
    let mut other = ActiveSuspension::of_iris("x", Uuid::nil(), "a");
    other.own = None;
    mta.active.lock().unwrap().push(other);
    job.tick().await.unwrap();
    assert!(calls(&mta).is_empty());
}

#[tokio::test(start_paused = true)]
async fn queues_with_mail_are_reported_and_a_failure_too() {
    let (repo, mta, job) = setup();
    *repo.wanted.lock().unwrap() = vec![want("b", None)];
    job.tick().await.unwrap();
    let report = repo.reports.lock().unwrap().pop().unwrap().unwrap();
    let seen: Vec<_> = report
        .iter()
        .map(|q| (q.queue.as_str(), q.messages, q.suspended))
        .collect();
    assert_eq!(seen, [("a", 9, false), ("b", 1, true)]);
    assert!(report[0].oldest_at.is_some());
    job.tick().await.unwrap();
    assert!(repo.reports.lock().unwrap().is_empty(), "not every time");
    *mta.down.lock().unwrap() = true;
    later(&job).await;
    let report = repo.reports.lock().unwrap().pop().unwrap();
    assert!(report.unwrap_err().contains("refused"));
}

#[tokio::test(start_paused = true)]
async fn commands_are_carried_out() {
    let (repo, mta, job) = setup();
    let command = |kind| QueueCommand {
        id: Uuid::new_v4(),
        kind,
        queue: "a".into(),
        order: None,
    };
    *repo.wanted.lock().unwrap() = vec![want("a", None)];
    // The last is taken first.
    *repo.commands.lock().unwrap() = vec![
        command(QueueCommandKind::Bounce),
        command(QueueCommandKind::Retry),
        command(QueueCommandKind::Suspend),
    ];
    job.tick().await.unwrap();
    assert_eq!(calls(&mta), ["suspend a None", "bounce a"]);
    let finished = std::mem::take(&mut *repo.finished.lock().unwrap());
    assert_eq!(
        finished.iter().map(|f| f.0).collect::<Vec<_>>(),
        [true, false, true]
    );
    assert!(finished[1].1.contains("suspended"), "{}", finished[1].1);
    repo.wanted.lock().unwrap().clear();
    repo.commands
        .lock()
        .unwrap()
        .push(command(QueueCommandKind::Resume));
    job.tick().await.unwrap();
    assert_eq!(calls(&mta), ["cancel", "retry a", "resume a", "retry a"]);
}

#[tokio::test(start_paused = true)]
async fn one_queue_does_not_keep_the_others_waiting() {
    let (repo, mta, job) = setup();
    *mta.stuck.lock().unwrap() = Some("a".into());
    *repo.wanted.lock().unwrap() = vec![want("a", None), want("b", None)];
    let suspend = |queue: &str| QueueCommand {
        id: Uuid::new_v4(),
        kind: QueueCommandKind::Suspend,
        queue: queue.into(),
        order: None,
    };
    *repo.commands.lock().unwrap() = vec![suspend("a"), suspend("b")];
    job.tick().await.unwrap();
    assert_eq!(calls(&mta), ["suspend b None"]);
    let finished = std::mem::take(&mut *repo.finished.lock().unwrap());
    assert_eq!(finished[0], (true, "suspended".into()));
    assert_eq!(finished[1], (false, "no answer; Iris keeps trying".into()));
    let report = repo.reports.lock().unwrap().pop().unwrap().unwrap();
    assert_eq!(report.len(), 2, "without age, but with numbers");
    assert!(report.iter().all(|q| q.oldest_at.is_none()));
}

#[tokio::test(start_paused = true)]
async fn small_queues_get_an_age_in_turn() {
    let (repo, mta, job) = setup();
    *mta.many.lock().unwrap() = 90;
    let mut known = vec![];
    for _ in 0..4 {
        later(&job).await;
        let report = repo.reports.lock().unwrap().pop().unwrap().unwrap();
        known.push(report.iter().filter(|q| q.oldest_at.is_some()).count());
    }
    assert_eq!(known, [50, 70, 90, 90]);
}

fn moving(queue: &str) -> QueueCommand {
    QueueCommand {
        id: Uuid::new_v4(),
        kind: QueueCommandKind::Move,
        queue: queue.into(),
        order: Some(iris_core::queue_move::MoveOrder {
            id: Uuid::new_v4(),
            queue: queue.into(),
            target: "warm".into(),
            reason: String::new(),
        }),
    }
}

fn listed(mta: &Mta, queues: &[(&str, u64)]) {
    let queues = queues.iter().map(|(n, m)| ((*n).to_string(), *m)).collect();
    *mta.queues.lock().unwrap() = Some(queues);
}

/// Spec 052: the node says how many it found.
#[tokio::test(start_paused = true)]
async fn a_move_reports_what_was_waiting() {
    let (repo, mta, job) = setup();
    listed(&mta, &[("cold@x.test", 7), ("cold@y.test", 2)]);
    *repo.commands.lock().unwrap() = vec![moving("cold@x.test")];
    job.tick().await.unwrap();
    assert_eq!(calls(&mta), ["move cold@x.test to warm"]);
    assert_eq!(
        *repo.finished.lock().unwrap(),
        [(true, "found=7".to_string())]
    );
}

#[tokio::test(start_paused = true)]
async fn a_request_that_fails_still_says_what_was_waiting() {
    let (repo, mta, job) = setup();
    listed(&mta, &[("cold@x.test", 7)]);
    *mta.stuck.lock().unwrap() = Some("cold@x.test".into());
    *repo.commands.lock().unwrap() = vec![moving("cold@x.test")];
    job.tick().await.unwrap();
    let finished = repo.finished.lock().unwrap().clone();
    assert!(!finished[0].0, "{finished:?}");
    assert!(
        finished[0]
            .1
            .starts_with("found=7; the request to KumoMTA failed"),
        "{finished:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn nothing_is_asked_of_kumomta_without_mail_or_for_an_ambiguous_queue() {
    let (repo, mta, job) = setup();
    listed(
        &mta,
        &[
            ("x.test", 3),
            ("warm@x.test", 1),
            ("iris_route_0", 4),
            ("cold@y.test", 0),
        ],
    );
    *repo.commands.lock().unwrap() = vec![
        moving("iris_route_0"),
        moving("x.test"),
        moving("cold@gone.test"),
        moving("cold@y.test"),
    ];
    job.tick().await.unwrap();
    assert!(calls(&mta).is_empty());
    let finished = repo.finished.lock().unwrap().clone();
    assert_eq!(finished[0], (true, "found=0".to_string()), "an empty queue");
    assert_eq!(finished[1], (true, "found=0".to_string()), "no such queue");
    assert!(
        !finished[2].0 && finished[2].1.contains("warm@x.test"),
        "{finished:?}"
    );
    assert!(
        !finished[3].0 && finished[3].1.contains("inbound route"),
        "{finished:?}"
    );
}
