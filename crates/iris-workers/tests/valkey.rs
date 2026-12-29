//! Spec 034 — the leader balances the Valkey cluster.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use iris_cluster::{Leadership, LeadershipState, PermanentLeader};
use iris_core::valkey_state::{ValkeyMember, ValkeyState};
use iris_core::{DomainError, DomainResult};
use iris_workers::{Job, ValkeyCluster, ValkeyJob};

#[derive(Default)]
struct Fake {
    /// `None`: nothing answers.
    state: Mutex<Option<ValkeyState>>,
    moved: Mutex<Vec<String>>,
}

#[async_trait]
impl ValkeyCluster for Fake {
    async fn state(&self) -> DomainResult<ValkeyState> {
        let state = self.state.lock().unwrap().clone();
        state.ok_or_else(|| DomainError::dependency("valkey: no answer"))
    }
    async fn make_main(&self, address: &str) -> DomainResult<()> {
        self.moved.lock().unwrap().push(address.into());
        Ok(())
    }
}

/// Follows until told to lead.
#[derive(Default)]
struct Follower(std::sync::atomic::AtomicBool);

impl Leadership for Follower {
    fn state(&self) -> LeadershipState {
        let leads = self.0.load(std::sync::atomic::Ordering::Relaxed);
        LeadershipState {
            role: if leads {
                iris_cluster::Role::Leader
            } else {
                iris_cluster::Role::Follower
            },
            ..PermanentLeader::new("n1".to_string()).state()
        }
    }
}

fn member(address: &str, copy_of: Option<&str>) -> ValkeyMember {
    ValkeyMember {
        address: address.into(),
        copy_of: copy_of.map(Into::into),
        slots: if copy_of.is_none() { 5461 } else { 0 },
        up: true,
        follows: true,
    }
}

/// Server b was away, so server c has two main instances.
fn crowded() -> ValkeyState {
    ValkeyState {
        members: vec![
            member("a:1", None),
            member("b:1", Some("c:2")),
            member("c:1", None),
            member("c:2", None),
        ],
        problem: None,
    }
}

fn leader() -> Arc<dyn Leadership> {
    Arc::new(PermanentLeader::new("n1".to_string()))
}

async fn run(job: &ValkeyJob, times: u32) {
    for _ in 0..times {
        let _ = job.tick().await;
        tokio::time::advance(job.interval()).await;
    }
}

fn job(state: Option<ValkeyState>, leadership: Arc<dyn Leadership>) -> (Arc<Fake>, ValkeyJob) {
    let fake = Arc::new(Fake {
        state: Mutex::new(state),
        ..Fake::default()
    });
    let (job, _) = ValkeyJob::with(fake.clone(), leadership);
    (fake, job)
}

#[tokio::test(start_paused = true)]
async fn moves_after_a_minute_and_tries_again_after_five() {
    let (fake, job) = job(Some(crowded()), leader());
    run(&job, 6).await;
    assert!(fake.moved.lock().unwrap().is_empty(), "too early");
    run(&job, 1).await;
    assert_eq!(*fake.moved.lock().unwrap(), ["b:1"]);
    run(&job, 29).await;
    assert_eq!(fake.moved.lock().unwrap().len(), 1);
    run(&job, 1).await;
    assert_eq!(fake.moved.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_minute_starts_again_after_a_problem() {
    let (fake, job) = job(Some(crowded()), leader());
    run(&job, 5).await;
    *fake.state.lock().unwrap() = None;
    run(&job, 1).await;
    *fake.state.lock().unwrap() = Some(crowded());
    run(&job, 6).await;
    assert!(fake.moved.lock().unwrap().is_empty());
    run(&job, 1).await;
    assert_eq!(fake.moved.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_the_leader_moves() {
    let node = Arc::new(Follower::default());
    let (fake, job) = job(Some(crowded()), node.clone());
    run(&job, 30).await;
    assert!(fake.moved.lock().unwrap().is_empty());
    // The leader before has just tried, so this one waits as well.
    node.0.store(true, std::sync::atomic::Ordering::Relaxed);
    run(&job, 6).await;
    assert!(fake.moved.lock().unwrap().is_empty());
    run(&job, 1).await;
    assert_eq!(fake.moved.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn publishes_what_it_finds() {
    let fake = Arc::new(Fake::default());
    *fake.state.lock().unwrap() = Some(crowded());
    let (job, state) = ValkeyJob::with(fake.clone(), leader());
    assert!(state.borrow().members.is_empty());
    job.tick().await.unwrap();
    assert_eq!(*state.borrow(), crowded());
    *fake.state.lock().unwrap() = None;
    assert!(job.tick().await.is_err(), "Workers shows it");
    let last = state.borrow();
    assert!(last.problem.is_some());
    assert!(last.members.len() == 4 && last.members.iter().all(|m| !m.up));
}
