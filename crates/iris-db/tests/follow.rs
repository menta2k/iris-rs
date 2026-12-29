//! Spec 032 — the pool works only with a confirmed primary. The switch between two real
//! servers is described in specs/032-standby-database/tasks.md (T010).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use iris_cluster::database::{DatabasePeers, Known, PeerAnswer, Timelines};
use iris_cluster::switch::{Change, DatabaseDecisions, Decisions};
use iris_core::database_state::ServerRole;
use iris_core::DomainError;
use iris_db::follow::{probe, servers, Follower, Limits};
use iris_db::switch::{One, Servers};

/// Two other nodes that give the same answer.
struct Others(Mutex<Option<i32>>);

#[async_trait]
impl DatabasePeers for Others {
    async fn tell(&self, _: &str, _: i32) -> Vec<(String, Option<PeerAnswer>)> {
        let answer = self.0.lock().unwrap().map(|timeline| PeerAnswer {
            timeline,
            reaches: None,
            switches: true,
            helper: true,
        });
        vec![("b".into(), answer.clone()), ("c".into(), answer)]
    }
}

#[tokio::test]
async fn the_pool_needs_a_confirmed_primary() {
    let Ok(dsn) = std::env::var("IRIS_TEST_DATABASE_URL") else {
        eprintln!("skipped: IRIS_TEST_DATABASE_URL is not set");
        return;
    };
    let real = servers(&dsn, &[]).unwrap().remove(0).options;
    let hosts = [
        (real.get_host().to_string(), real.get_port()),
        // Nothing listens there.
        ("127.0.0.1".to_string(), 9),
    ];
    let hosts = servers(&dsn, &hosts).unwrap();
    let Some(server) = probe(&hosts[0].options).await else {
        eprintln!("skipped: no database");
        return;
    };
    let timeline = server.timeline.expect("the test database is a primary");
    let dir = std::env::temp_dir().join(format!("iris-follow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let timelines = Arc::new(Timelines::open(&dir).unwrap());
    let others = Arc::new(Others(Mutex::new(None)));
    let limits = Limits {
        max: 2,
        min: 0,
        lifetime: Duration::from_secs(60),
    };
    let mut follower = Follower::new(
        hosts.clone(),
        timelines.clone(),
        Some(others.clone()),
        limits,
    );
    let (pool, state) = (follower.pool(), follower.state());
    let works = || async { sqlx::query("SELECT 1").execute(&pool).await.is_ok() };

    // No other node answers.
    assert!(follower.step().await.unwrap().contains("fewer than half"));
    assert_eq!(state.borrow().servers[0].role, ServerRole::Unconfirmed);
    assert!(!works().await);

    *others.0.lock().unwrap() = Some(timeline);
    assert_eq!(follower.step().await, None);
    let roles: Vec<_> = state.borrow().servers.iter().map(|s| s.role).collect();
    assert_eq!(roles, [ServerRole::Primary, ServerRole::Unreachable]);
    assert!(works().await);

    // The others know of a later promotion: also open connections are not used again.
    *others.0.lock().unwrap() = Some(timeline + 1);
    assert!(follower.step().await.unwrap().contains("outdated"));
    assert_eq!(state.borrow().servers[0].role, ServerRole::Unconfirmed);
    assert!(!works().await);
    let known = timelines.learn(&server.system, Known::default()).unwrap();
    assert_eq!(known.timeline, timeline + 1, "stored");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[derive(Default)]
struct Log(Mutex<Decisions>);

#[async_trait]
impl DatabaseDecisions for Log {
    fn now(&self) -> Result<Decisions, DomainError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn add(&self, change: Change) -> Result<bool, DomainError> {
        Ok(self.0.lock().unwrap().apply(&change))
    }
}

/// Spec 033. The switch itself between three servers is in specs/033-automatic-switch/tasks.md.
#[tokio::test]
async fn no_server_is_used_while_the_database_moves() {
    let Ok(dsn) = std::env::var("IRIS_TEST_DATABASE_URL") else {
        eprintln!("skipped: IRIS_TEST_DATABASE_URL is not set");
        return;
    };
    let real = servers(&dsn, &[]).unwrap().remove(0).options;
    let nothing = |port| ("127.0.0.1".to_string(), port);
    let hosts = [
        (real.get_host().to_string(), real.get_port()),
        nothing(9),
        nothing(10),
    ];
    let hosts = servers(&dsn, &hosts).unwrap();
    let Some(server) = probe(&hosts[0].options).await else {
        eprintln!("skipped: no database");
        return;
    };
    let dir = std::env::temp_dir().join(format!("iris-moves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let limits = Limits {
        max: 2,
        min: 0,
        lifetime: Duration::from_secs(60),
    };
    let log = Arc::new(Log::default());
    let mut follower = Follower::new(
        hosts.clone(),
        Arc::new(Timelines::open(&dir).unwrap()),
        Some(Arc::new(Others(Mutex::new(server.timeline)))),
        limits,
    )
    .with_decisions(Some(log.clone()));
    let (pool, state) = (follower.pool(), follower.state());
    let works = || async { sqlx::query("SELECT 1").execute(&pool).await.is_ok() };

    assert_eq!(follower.step().await, None);
    assert!(works().await);
    let auto = state.borrow().auto.clone().unwrap();
    assert!(!auto.on && auto.pending.is_none());

    assert!(log.add(Change::Auto(true)).await.unwrap());
    assert_eq!(
        follower.step().await,
        None,
        "the server in use stays in use"
    );
    let promote = Change::Promote {
        number: 1,
        server: "127.0.0.1:9".into(),
        base: 1,
    };
    assert!(log.add(promote).await.unwrap());
    assert!(follower.step().await.is_some());
    assert!(!works().await, "also open connections");
    let auto = state.borrow().auto.clone().unwrap();
    assert_eq!((auto.on, auto.switches), (true, 1));
    assert_eq!(auto.pending.as_deref(), Some("127.0.0.1:9"));

    // A person ends it.
    assert!(log.add(Change::Off).await.unwrap());
    assert_eq!(follower.step().await, None);
    assert!(works().await);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn a_server_without_the_role_tells_why() {
    let Ok(dsn) = std::env::var("IRIS_TEST_DATABASE_URL") else {
        eprintln!("skipped: IRIS_TEST_DATABASE_URL is not set");
        return;
    };
    let host = servers(&dsn, &[]).unwrap().remove(0);
    let address = host.address.clone();
    let one = One::new(&host, "127.0.0.1".parse().unwrap(), "no such password");
    let all = Servers(vec![one]);
    for problem in [
        all.look(0).await.unwrap_err(),
        all.mark(0, true).await.unwrap_err(),
        all.promote(0, 1, std::future::ready(Ok(())))
            .await
            .unwrap_err(),
    ] {
        assert!(problem.starts_with(&address), "{problem}");
        assert!(!problem.contains("no such password"), "{problem}");
    }
}
