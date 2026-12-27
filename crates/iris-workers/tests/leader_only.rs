//! Jobs that must run once per cluster (spec 010 FR-016, D9).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_cluster::{Leadership, LeadershipState, NodeId, Role, Term};
use iris_core::{DomainError, DomainResult};
use iris_workers::{Job, LeaderOnly, Supervisor, TracingSink};

struct FakeLeadership(AtomicBool);

impl Leadership for FakeLeadership {
    fn state(&self) -> LeadershipState {
        LeadershipState {
            node_id: NodeId::new("n1"),
            role: if self.0.load(SeqCst) {
                Role::Leader
            } else {
                Role::Follower
            },
            term: Term::new(1),
            leader_id: None,
            has_quorum: true,
        }
    }
}

#[derive(Default)]
struct FakeJob {
    started: AtomicUsize,
    finished: AtomicUsize,
    takes: Mutex<Duration>,
    fails: AtomicBool,
}

#[async_trait]
impl Job for FakeJob {
    fn name(&self) -> String {
        "fake".into()
    }
    fn interval(&self) -> Duration {
        Duration::from_secs(10)
    }
    async fn tick(&self) -> DomainResult<()> {
        self.started.fetch_add(1, SeqCst);
        let takes = *self.takes.lock().unwrap();
        tokio::time::sleep(takes).await;
        if self.fails.load(SeqCst) {
            return Err(DomainError::dependency("no database"));
        }
        self.finished.fetch_add(1, SeqCst);
        Ok(())
    }
}

struct Setup {
    job: Arc<FakeJob>,
    leadership: Arc<FakeLeadership>,
    supervisor: Supervisor,
}

fn start(leader: bool, takes: Duration) -> Setup {
    let job = Arc::new(FakeJob {
        takes: Mutex::new(takes),
        ..FakeJob::default()
    });
    let leadership = Arc::new(FakeLeadership(AtomicBool::new(leader)));
    let supervisor = Supervisor::new(Arc::new(TracingSink), Duration::from_secs(1));
    supervisor.spawn(Arc::new(LeaderOnly::new(job.clone(), leadership.clone())));
    Setup {
        job,
        leadership,
        supervisor,
    }
}

async fn pass(secs: u64) {
    tokio::time::sleep(Duration::from_secs(secs)).await;
}

#[tokio::test(start_paused = true)]
async fn only_the_leader_runs_the_job() {
    let s = start(false, Duration::ZERO);
    pass(60).await;
    assert_eq!(s.job.started.load(SeqCst), 0);
    let worker = &s.supervisor.registry().snapshot()[0];
    assert_eq!(worker.state.as_str(), "running", "waiting is healthy");
    assert!(worker.last_success_at.is_none());

    s.leadership.0.store(true, SeqCst);
    pass(35).await;
    let runs = s.job.finished.load(SeqCst);
    assert!((3..=4).contains(&runs), "every 10 seconds, got {runs}");
    assert!(s.supervisor.registry().snapshot()[0]
        .last_success_at
        .is_some());
}

#[tokio::test(start_paused = true)]
async fn a_job_stops_when_leadership_is_lost() {
    let s = start(true, Duration::from_secs(300));
    pass(20).await;
    assert_eq!(s.job.started.load(SeqCst), 1);
    s.leadership.0.store(false, SeqCst);
    pass(600).await;
    assert_eq!(s.job.finished.load(SeqCst), 0, "stopped midway");
    assert_eq!(s.job.started.load(SeqCst), 1, "and not started again");
}

#[tokio::test(start_paused = true)]
async fn a_failing_job_is_reported_and_retried() {
    let s = start(true, Duration::ZERO);
    s.job.fails.store(true, SeqCst);
    pass(20).await;
    let worker = &s.supervisor.registry().snapshot()[0];
    assert!(worker
        .last_error
        .as_deref()
        .unwrap()
        .contains("no database"));
    s.job.fails.store(false, SeqCst);
    pass(60).await;
    assert!(s.job.finished.load(SeqCst) > 0);
}
